//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Wave 6 audit & hardening E2E tests for `ow-vm` + `ow-world`:
//! - Synthetic VM & World tests (invented packages/values only, AGENTS.md rule 9):
//!   1. Actor spawn/destroy lifecycle, re-entrant/idempotent destroy, timer cleanup, and `LifeSpan` expiration.
//!   2. Timer NaN/Inf/negative clamping (`Actor.SetTimer`, `Actor.ModifyTimerTimeDilation`, `timers::update_pass`,
//!      `World::tick`, `WillowPauseTicker.SetTimer`, and `WillowPlayerController.ToVFOV`).
//!   3. Latent `Actor.Sleep` NaN/Inf/negative delta clamping (preventing infinite state hangs).
//!   4. Strict `ParityMode::Reference` vs `ParityMode::Off` separation across VM states/latents, timers, map bring-up,
//!      live-play tick policy, and `player_login` bindings.
//!   5. Bounded bytecode step execution (`VmError::StepLimit`), call-depth limits, typed `AttrError::WorldTyped`
//!      conversion, and crafted malformed `read_level_list` tail guards.
//! - Real-install `#[ignore = "requires local BL2 install"]` test verifying cooked package class/function/actor
//!   bring-up and stepping across `Startup.upk` + all 4 first-hour maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
//!   `Sanctuary_P`), plus `ParityMode::Reference` boundary checks.
//!
//! Every Off-mode host VM/world rule exercised here remains **UNVERIFIED** in the running `Borderlands2.exe`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrError, WorldError as AttrWorldError};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::{Asm, CPF_OPT, FunctionIds, FunctionSpec, Param, ScriptToy};
use ow_package::testkit::{Export, PackageBuilder, ints};
use ow_vm::api::{FunctionDecl, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_vm::latent::{LatentStatus, register_host_latent};
use ow_vm::natives_core;
use ow_world::actors::{
    ROLE_SIMULATED_PROXY, SpawnRequest, destroy, enable_headless_destroy_presentation,
    is_destroyed, spawn,
};
use ow_world::timers::{off_firings, update_pass};
use ow_world::world::mapload::bringup::{
    BringUpOptions, RouteMode, bring_up_map_for_play_with,
};
use ow_world::world::mapload::game_info::{
    GameInfoOptions, installed_default_game, installed_default_server_game,
};
use ow_world::world::mapload::player::{
    NetIdAnswer, PlayActorInput, make_local_player, spawn_play_actor,
};
use ow_world::world::mapload::{load_map, read_level_list};
use ow_world::world::player_login;
use ow_world::world::{
    BalanceState, SequenceBringupEvent, World, WorldError, add_tick_hook,
    enable_live_play_tick_policy, live_play_tick_diagnostics, notify_level_sequence_bringup,
    set_level_sequence_bringup,
};

const SCRIPT: u32 = 0x1 | 0x2 | 0x20000;
const NATIVE: u32 = 0x400 | 0x20000;
const STATIC: u32 = 0x2000;

fn default_balance() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .expect("valid balance snapshot")
}

// ---------------------------------------------------------------------------------------------------------------
// Synthetic invented package fixture (AGENTS.md rule 9)
// ---------------------------------------------------------------------------------------------------------------

fn opt_param(kind: &str, name: &str, type_ref: i32) -> Param {
    Param {
        flags: CPF_OPT,
        type_ref,
        ..Param::new(kind, name)
    }
}

fn add_void(
    t: &mut ScriptToy,
    owner: i32,
    name: &str,
    params: &[Param],
    body: impl FnOnce(&FunctionIds, &mut Asm),
) -> FunctionIds {
    let spec = FunctionSpec::new(SCRIPT, name);
    t.function(owner, name, params, None, &[], &spec, |ids| {
        let mut a = Asm::new();
        body(ids, &mut a);
        a.stmt().return_nothing();
        a.end();
        Some(a)
    })
}

fn add_native(
    t: &mut ScriptToy,
    owner: i32,
    name: &str,
    params: &[Param],
    result: Option<(&str, i32)>,
    flags: u32,
) -> i32 {
    let spec = FunctionSpec::new(flags, name);
    t.function(owner, name, params, result, &[], &spec, |_| None)
        .function
}

/// Builds a synthetic `Engine.upk` holding `Object`, `Actor`, `WorldInfo`, `Probe`, `StaticProbe`,
/// `Sleeper`, `Runaway`, and `Recursor` using only invented values.
fn build_synthetic_engine_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "State",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "StrProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "ClassProperty",
    ]);

    let object = t.class("Object", 0);
    let mut goto = FunctionSpec::new(NATIVE, "GotoState");
    goto.native = 113;
    let goto_params = [
        opt_param("Name", "NewState", 0),
        opt_param("Name", "Label", 0),
        opt_param("Bool", "bForceEvents", 0),
        opt_param("Bool", "bKeepStack", 0),
    ];
    t.function(object, "GotoState", &goto_params, None, &[], &goto, |_| None);

    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }

    let actor = t.class("Actor", object);
    let mut phys_payload = ints(&[0]);
    phys_payload.extend_from_slice(&t.none);
    let phys_values = ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating"];
    phys_payload.extend(ints(&[0, phys_values.len() as i32]));
    for v in phys_values {
        let b = t.p.fname(v, 0);
        phys_payload.extend_from_slice(&b);
    }
    let mut phys_exp = Export::new(t.import("Enum"), "EPhysics", phys_payload);
    phys_exp.outer = actor;
    let physics_enum = t.p.add_export_with(phys_exp);

    let mut role_payload = ints(&[0]);
    role_payload.extend_from_slice(&t.none);
    let role_values = [
        "ROLE_None",
        "ROLE_SimulatedProxy",
        "ROLE_AutonomousProxy",
        "ROLE_Authority",
        "ROLE_MAX",
    ];
    role_payload.extend(ints(&[0, role_values.len() as i32]));
    for v in role_values {
        let b = t.p.fname(v, 0);
        role_payload.extend_from_slice(&b);
    }
    let mut role_exp = Export::new(t.import("Enum"), "ENetRole", role_payload);
    role_exp.outer = actor;
    let role_enum = t.p.add_export_with(role_exp);

    for b in [
        "bStatic",
        "bNoDelete",
        "bDeleteMe",
        "bPendingDelete",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bCollideActors",
        "bNetTemporary",
        "bShouldBaseAtStartup",
        "bScriptInitialized",
        "bRouteBeginPlayEvenIfStatic",
        "bLoadIfPhysXLevel0",
        "bLoadIfPhysXLevel1",
        "bLoadIfPhysXLevel2",
        "bCollideComplex",
        "bWorldGeometry",
        "bTickIsDisabled",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    t.prop("Object", actor, "CollisionComponent", 0, object);
    t.prop("Byte", actor, "Role", 0, role_enum);
    for b in ["RemoteRole", "TickGroup"] {
        t.prop("Byte", actor, b, 0, 0);
    }
    t.prop("Byte", actor, "Physics", 0, physics_enum);
    for f in ["LifeSpan", "CreationTime", "LastRenderTime", "LatentFloat"] {
        t.prop("Float", actor, f, 0, 0);
    }
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] {
        t.prop("Object", actor, o, 0, actor);
    }
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);
    for a in ["Attached", "Touching", "GeneratedEvents", "Components", "AllComponents"] {
        ow_package::testkit::reflect::toy_array_of(&mut t, actor, a, "Object", object);
    }

    let note_fn = add_native(&mut t, actor, "Note", &[Param::new("Int", "N")], None, NATIVE);
    let name_obj = [opt_param("Name", "inTimerFunc", 0), opt_param("Object", "inObj", object)];
    add_native(
        &mut t,
        actor,
        "SetTimer",
        &[
            Param::new("Float", "InRate"),
            opt_param("Bool", "inbLoop", 0),
            opt_param("Name", "inTimerFunc", 0),
            opt_param("Object", "inObj", object),
        ],
        None,
        NATIVE,
    );
    add_native(&mut t, actor, "ClearTimer", &name_obj, None, NATIVE);
    add_native(&mut t, actor, "IsTimerActive", &name_obj, Some(("Bool", 0)), NATIVE);
    add_native(&mut t, actor, "GetTimerCount", &name_obj, Some(("Float", 0)), NATIVE);
    add_native(&mut t, actor, "GetTimerRate", &name_obj, Some(("Float", 0)), NATIVE);
    add_native(
        &mut t,
        actor,
        "ModifyTimerTimeDilation",
        &[
            Param::new("Name", "TimerName"),
            Param::new("Float", "InTimerTimeDilation"),
            opt_param("Object", "inObj", object),
        ],
        None,
        NATIVE,
    );
    let sleep_fn = add_native(&mut t, actor, "Sleep", &[Param::new("Float", "Seconds")], None, NATIVE);
    add_native(&mut t, actor, "Destroy", &[], Some(("Bool", 0)), NATIVE);

    let world_info = t.class("WorldInfo", actor);
    for f in [
        "TimeSeconds",
        "RealTimeSeconds",
        "TimeDilation",
        "DeltaSeconds",
        "AudioTimeSeconds",
    ] {
        t.prop("Float", world_info, f, 0, 0);
    }
    for b in ["bBegunPlay", "bStartup", "bStatusMenuOnly"] {
        t.prop("Bool", world_info, b, 0, 0);
    }
    t.prop("Byte", world_info, "NetMode", 0, 0);
    t.prop("Object", world_info, "ControllerList", 0, actor);
    t.prop("Object", world_info, "PawnList", 0, actor);
    t.prop("Object", world_info, "Game", 0, actor);
    let class_ref = t.import("Class");
    t.prop_tail("Class", world_info, "DefaultGameType", 0, &ints(&[class_ref, actor]));
    add_native(&mut t, world_info, "GetWorldInfo", &[], Some(("Object", world_info)), NATIVE | STATIC);

    // Probe actor: records lifecycle events and timer callbacks via Actor.Note(int).
    let probe = t.class("Probe", actor);
    add_void(&mut t, probe, "PreBeginPlay", &[], |_, a| {
        a.stmt().final_function(note_fn, |a| {
            a.int_const(10);
        });
    });
    add_void(&mut t, probe, "PostBeginPlay", &[], |_, a| {
        a.stmt().final_function(note_fn, |a| {
            a.int_const(20);
        });
    });
    add_void(&mut t, probe, "Destroyed", &[], |_, a| {
        a.stmt().final_function(note_fn, |a| {
            a.int_const(30);
        });
    });
    add_void(&mut t, probe, "Ping", &[], |_, a| {
        a.stmt().final_function(note_fn, |a| {
            a.int_const(100);
        });
    });
    add_void(&mut t, probe, "Pong", &[], |_, a| {
        a.stmt().final_function(note_fn, |a| {
            a.int_const(200);
        });
    });

    // Sleeper actor: state code executes Note(1), Sleep(SleepDur), Note(2), Stop.
    let sleeper = t.class("Sleeper", actor);
    let sleep_dur_prop = t.prop("Float", sleeper, "SleepDur", 0, 0);
    let mut state_asm = Asm::new();
    let begin_offset = i32::try_from(state_asm.memory_size()).expect("begin offset fits i32");
    state_asm.stmt().final_function(note_fn, |a| {
        a.int_const(1);
    });
    state_asm.stmt().final_function(sleep_fn, |a| {
        a.instance(sleep_dur_prop);
    });
    state_asm.stmt().final_function(note_fn, |a| {
        a.int_const(2);
    });
    state_asm.stmt().raw(&[0x08]); // EX_Stop
    let label_table_offset = u16::try_from(state_asm.here() + 1).expect("label offset fits u16");
    let begin_name = t.p.fname("Begin", 0);
    state_asm
        .stmt()
        .raw(&[0x0C])
        .raw(&begin_name)
        .i32(begin_offset)
        .raw(&t.none)
        .i32(0);
    state_asm.end();

    let mut state_payload = ints(&[0]);
    state_payload.extend_from_slice(&t.none);
    // Next, Super, ScriptText, Children, CppText, Line, TextPos
    state_payload.extend_from_slice(&ints(&[0, 0, 0, 0, 0, 0, 0]));
    state_payload.extend_from_slice(&ints(&[
        i32::try_from(state_asm.memory_size()).expect("mem size"),
        i32::try_from(state_asm.bytes.len()).expect("byte len"),
    ]));
    state_payload.extend_from_slice(&state_asm.bytes);
    // ProbeMask (u32), LabelTableOffset (u16), StateFlags (u16), FuncMap count (i32 = 0)
    state_payload.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    state_payload.extend_from_slice(&label_table_offset.to_le_bytes());
    state_payload.extend_from_slice(&0u16.to_le_bytes());
    state_payload.extend_from_slice(&ints(&[0]));
    let mut state_exp = Export::new(t.import("State"), "Sleeping", state_payload);
    state_exp.outer = sleeper;
    t.p.add_export_with(state_exp);

    // Runaway actor: infinite loop `Jump(0)` to test VmError::StepLimit.
    let runaway = t.class("Runaway", actor);
    let spin_spec = FunctionSpec::new(SCRIPT, "Spin");
    t.function(runaway, "Spin", &[], None, &[], &spin_spec, |_| {
        let mut a = Asm::new();
        let target = u16::try_from(a.here()).expect("start offset");
        let patch_at = a.stmt().jump();
        a.bytes[patch_at..patch_at + 2].copy_from_slice(&target.to_le_bytes());
        a.end();
        Some(a)
    });

    // Recursor actor: self-recursive script function to test max_call_depth.
    let recursor = t.class("Recursor", actor);
    let rec_spec = FunctionSpec::new(SCRIPT, "Dive");
    let dive_name = t.p.fname("Dive", 0);
    t.function(recursor, "Dive", &[], None, &[], &rec_spec, |_| {
        let mut a = Asm::new();
        // VirtualFunction("Dive", ())
        a.stmt().raw(&[0x1B]).raw(&dive_name).raw(&[0x16]);
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });

    t.p.build()
}

static NEXT_TMP_DIR: AtomicU32 = AtomicU32::new(0);

struct SyntheticHarness {
    world: World,
    notes: Rc<RefCell<Vec<(ObjRef, i32)>>>,
    world_info: ObjRef,
    tmp_dir: PathBuf,
}

impl Drop for SyntheticHarness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

impl SyntheticHarness {
    fn new(mode: ParityMode) -> Self {
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow-world-w6-e2e-{}-{}",
            std::process::id(),
            NEXT_TMP_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&tmp_dir).expect("create synthetic temp dir");
        std::fs::write(tmp_dir.join("Engine.upk"), build_synthetic_engine_package())
            .expect("write synthetic Engine.upk");
        let defs = DefStore::open(tmp_dir.clone(), IdentityPolicy::FirstInScanOrder, mode)
            .expect("open synthetic DefStore");
        let attrs = AttributeSystem::new_empty();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), mode)
            .with_stub_policy(StubPolicy::refuse_all());
        natives_core::register(&mut vm).expect("register natives_core");

        let notes: Rc<RefCell<Vec<(ObjRef, i32)>>> = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&notes);
        vm.register_native(
            "Actor.Note(int)",
            Rc::new(move |c| {
                let Some(this) = c.this else {
                    return Ok(Value::None);
                };
                let n = match c.arg(0)? {
                    Value::Int(v) => *v,
                    _ => 0,
                };
                sink.borrow_mut().push((this, n));
                Ok(Value::None)
            }),
        )
        .expect("register Actor.Note");

        let mut world = World::new(vm, BalanceState::new(default_balance()), &[]).expect("World::new");
        if mode == ParityMode::Off {
            world
                .set_state_step(Rc::new(ow_vm::states::process_state))
                .expect("set_state_step");
        }

        let wi_cls = world.vm.find_class("Engine.WorldInfo").expect("WorldInfo class");
        let wi = world.vm.instantiate(wi_cls, "WorldInfo_0").expect("instantiate WorldInfo");
        let set_wi = |w: &mut World, name: &str, v: Value| {
            let p = w.vm.space.prop(wi_cls, name).expect("WorldInfo prop");
            w.vm.space.write(wi, PropAddr::scalar(p), v).expect("write WorldInfo prop");
        };
        set_wi(&mut world, "TimeDilation", Value::Float(1.0));
        set_wi(&mut world, "Role", Value::Byte(3));
        set_wi(&mut world, "bLoadIfPhysXLevel0", Value::Bool(true));
        world
            .actors()
            .borrow_mut()
            .place_world_info(wi)
            .expect("place_world_info");

        SyntheticHarness {
            world,
            notes,
            world_info: wi,
            tmp_dir,
        }
    }

    fn spawn_class(&mut self, class_path: &str) -> ObjRef {
        let cls = self.world.vm.find_class(class_path).expect("find_class");
        let cdo = self
            .world
            .vm
            .defs
            .class_default(&mut self.world.vm.space, class_path)
            .expect("class_default");
        if let Some(role_p) = self.world.vm.space.prop(cls, "Role") {
            self.world
                .vm
                .space
                .write(cdo, PropAddr::scalar(role_p), Value::Byte(3))
                .expect("set CDO Role = ROLE_Authority");
        }
        spawn(&mut self.world.vm, self.world_info, &SpawnRequest::new(Some(cls)))
            .expect("spawn")
            .expect("spawned actor")
    }

    fn set_prop(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.world.vm.space.heap.get(o).expect("obj").class;
        let p = self.world.vm.space.prop(c, name).expect("prop");
        self.world
            .vm
            .space
            .write(o, PropAddr::scalar(p), v)
            .expect("write prop");
    }

    fn get_prop(&self, o: ObjRef, name: &str) -> Value {
        let c = self.world.vm.space.heap.get(o).expect("obj").class;
        let p = self.world.vm.space.prop(c, name).expect("prop");
        self.world
            .vm
            .space
            .read(o, PropAddr::scalar(p))
            .expect("read prop")
            .clone()
    }

    fn call_method(&mut self, o: ObjRef, name: &str, args: Vec<Value>) -> Result<Value, VmError> {
        let (cls, state) = {
            let x = self.world.vm.space.heap.get(o)?;
            (x.class, x.state)
        };
        let f = self
            .world
            .vm
            .find_method(cls, name, state)?
            .expect("method exists");
        Ok(self.world.vm.call(f, Some(o), args)?.ret)
    }

    fn notes_of(&self, o: ObjRef) -> Vec<i32> {
        self.notes
            .borrow()
            .iter()
            .filter_map(|&(who, n)| (who == o).then_some(n))
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// 1. Synthetic VM & World tests
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn synthetic_actor_spawn_destroy_lifecycle_and_timer_cleanup() {
    ow_vm::interp::on_vm_stack(|| {
        let mut h = SyntheticHarness::new(ParityMode::Off);

        // Before begin_play: spawn places the actor without running PreBeginPlay/PostBeginPlay.
        let pre = h.spawn_class("Engine.Probe");
        assert!(h.notes_of(pre).is_empty(), "no begin-play events before Actors::begin_play");
        assert!(h.world.actors().borrow().list().contains(&pre));

        // After begin_play: spawn runs PreBeginPlay (10) then PostBeginPlay (20).
        h.world.actors().borrow_mut().begin_play();
        let live = h.spawn_class("Engine.Probe");
        assert_eq!(h.notes_of(live), vec![10, 20]);

        // Set a timer on `live` AND a cross-actor timer on `pre` targeting `live`.
        let ping = h.world.vm.space.names.intern("Ping");
        h.call_method(
            live,
            "SetTimer",
            vec![Value::Float(0.2), Value::Bool(true), Value::Name(ping), Value::Object(None)],
        )
        .expect("SetTimer on live");
        h.call_method(
            pre,
            "SetTimer",
            vec![
                Value::Float(0.2),
                Value::Bool(false),
                Value::Name(ping),
                Value::Object(Some(live)),
            ],
        )
        .expect("SetTimer on pre targeting live");
        assert_eq!(h.world.timers().borrow().of(live).len(), 1);
        assert_eq!(h.world.timers().borrow().of(pre).len(), 1);

        // Destroy `live`: fires Destroyed (30), removes from Actors, forgets timers, sets bDeleteMe.
        assert_eq!(destroy(&mut h.world.vm, live).expect("destroy live"), true);
        assert_eq!(h.notes_of(live), vec![10, 20, 30]);
        assert!(is_destroyed(&h.world.vm.space, live).expect("is_destroyed"));
        assert!(!h.world.actors().borrow().list().contains(&live));
        assert!(h.world.timers().borrow().of(live).is_empty());

        // Second Destroy on an already-destroyed actor is idempotent (returns Ok(true) without re-firing Destroyed).
        assert_eq!(destroy(&mut h.world.vm, live).expect("second destroy"), true);
        assert_eq!(h.notes_of(live), vec![10, 20, 30]);

        // Stepping the world cleans up `pre`'s timer targeting destroyed `live` without firing or panicking.
        h.world.tick(0.3).expect("tick after target destroyed");
        assert!(h.world.timers().borrow().of(pre).is_empty());
        assert_eq!(h.notes_of(live), vec![10, 20, 30]);

        // LifeSpan expiration destroys actor and clears its timers cleanly.
        let ephemeral = h.spawn_class("Engine.Probe");
        h.set_prop(ephemeral, "LifeSpan", Value::Float(0.15));
        h.call_method(
            ephemeral,
            "SetTimer",
            vec![Value::Float(1.0), Value::Bool(true), Value::Name(ping), Value::Object(None)],
        )
        .expect("SetTimer on ephemeral");
        h.world.tick(0.1).expect("tick 1 (alive)");
        assert!(!is_destroyed(&h.world.vm.space, ephemeral).expect("still alive"));
        h.world.tick(0.1).expect("tick 2 (expires)");
        assert!(is_destroyed(&h.world.vm.space, ephemeral).expect("expired"));
        assert_eq!(h.notes_of(ephemeral), vec![10, 20, 30]);
        assert!(h.world.timers().borrow().of(ephemeral).is_empty());

        // Null-class spawn returns Ok(None) cleanly.
        assert_eq!(
            spawn(&mut h.world.vm, h.world_info, &SpawnRequest::new(None)).expect("null spawn"),
            None
        );
    })
    .expect("VM stack thread");
}

#[test]
fn synthetic_timer_nan_inf_negative_clamping_and_pause_ticker_hardening() {
    ow_vm::interp::on_vm_stack(|| {
        let mut h = SyntheticHarness::new(ParityMode::Off);
        h.world.actors().borrow_mut().begin_play();
        let probe = h.spawn_class("Engine.Probe");
        let ping = h.world.vm.space.names.intern("Ping");
        let pong = h.world.vm.space.names.intern("Pong");

        // 1. World::tick refuses NaN, +Inf, -Inf, and negative deltas write-free.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.05] {
            let err = h.world.tick(bad_dt).unwrap_err();
            assert!(
                matches!(err, WorldError::BadDelta(_)),
                "expected BadDelta for {bad_dt:?}, got {err:?}"
            );
        }
        assert_eq!(h.get_prop(h.world_info, "TimeSeconds"), Value::Float(0.0));

        // 2. Actor.SetTimer with NaN / +Inf / -Inf in Off disarms to rate 0.0 and is culled on tick.
        for bad_rate in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            h.call_method(
                probe,
                "SetTimer",
                vec![Value::Float(bad_rate), Value::Bool(true), Value::Name(ping), Value::Object(None)],
            )
            .expect("SetTimer non-finite");
            assert_eq!(
                h.call_method(probe, "GetTimerRate", vec![Value::Name(ping), Value::Object(None)])
                    .expect("GetTimerRate"),
                Value::Float(0.0),
                "non-finite rate {bad_rate:?} must sanitize to 0.0 in Off"
            );
            assert_eq!(
                h.call_method(probe, "IsTimerActive", vec![Value::Name(ping), Value::Object(None)])
                    .expect("IsTimerActive"),
                Value::Bool(false)
            );
            h.world.tick(0.05).expect("tick culls sanitized rate-0 entry");
            assert!(h.world.timers().borrow().of(probe).is_empty());
        }

        // 3. Direct Timers::set with NaN / +Inf / -Inf (including looping -Inf which previously
        //    computed `0.0 * -Inf = NaN`) is safely culled by update_pass with zero callbacks and no NaN.
        assert_eq!(off_firings(1.0, f32::NAN, true), 0);
        assert_eq!(off_firings(1.0, f32::INFINITY, true), 0);
        assert_eq!(off_firings(1.0, f32::NEG_INFINITY, true), 0);
        assert_eq!(off_firings(f32::NAN, 1.0, false), 0);
        {
            let timers = h.world.timers();
            let mut t = timers.borrow_mut();
            t.set(probe, f32::NAN, false, ping, probe);
            t.set(probe, f32::NEG_INFINITY, true, pong, probe);
        }
        update_pass(&mut h.world.vm, probe, 0.1).expect("update_pass culls non-finite entries");
        assert!(h.world.timers().borrow().of(probe).is_empty());
        assert_eq!(h.notes_of(probe), vec![10, 20]);

        // 4. ModifyTimerTimeDilation with NaN / +Inf / -Inf / negative clamps dilation to 0.0 in Off,
        //    and direct update_pass with NaN / Inf / negative delta clamps delta to 0.0 in Off.
        h.call_method(
            probe,
            "SetTimer",
            vec![Value::Float(0.5), Value::Bool(false), Value::Name(ping), Value::Object(None)],
        )
        .expect("SetTimer valid");
        for bad_dil in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.5] {
            h.call_method(
                probe,
                "ModifyTimerTimeDilation",
                vec![Value::Name(ping), Value::Float(bad_dil), Value::Object(None)],
            )
            .expect("ModifyTimerTimeDilation");
            assert_eq!(h.world.timers().borrow().of(probe)[0].dilation, 0.0);
        }
        h.world.tick(1.0).expect("tick with clamped 0.0 dilation");
        assert_eq!(h.world.timers().borrow().of(probe)[0].count, 0.0);
        assert_eq!(h.notes_of(probe), vec![10, 20], "0.0 dilation must not advance or poison Count");

        // Restore dilation to 1.0, then pass NaN/Inf/negative deltas directly to update_pass.
        h.call_method(
            probe,
            "ModifyTimerTimeDilation",
            vec![Value::Name(ping), Value::Float(1.0), Value::Object(None)],
        )
        .expect("restore dilation");
        for bad_delta in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            update_pass(&mut h.world.vm, probe, bad_delta).expect("update_pass clamps bad delta");
            assert_eq!(h.world.timers().borrow().of(probe)[0].count, 0.0);
        }
        // Valid delta fires normally afterwards.
        update_pass(&mut h.world.vm, probe, 0.6).expect("valid delta fires");
        assert_eq!(h.notes_of(probe), vec![10, 20, 100]);

        // 5. WillowPauseTicker.SetTimer & WillowPlayerController.ToVFOV hardening in Off.
        player_login::register(&mut h.world.vm).expect("register player_login");
        let obj_cls = h.world.vm.find_class("Engine.Object").expect("Object");
        let actor_cls = h.world.vm.find_class("Engine.Actor").expect("Actor");
        let ticker_cls = h
            .world
            .vm
            .space
            .classes
            .define("WillowGame.WillowPauseTicker", Some(obj_cls), vec![])
            .expect("WillowPauseTicker");
        let pc_cls = h
            .world
            .vm
            .space
            .classes
            .define("Engine.PlayerController", Some(actor_cls), vec![])
            .expect("PlayerController");
        let gpc_cls = h
            .world
            .vm
            .space
            .classes
            .define("GearboxFramework.GearboxPlayerController", Some(pc_cls), vec![])
            .expect("GearboxPlayerController");
        let wpc_cls = h
            .world
            .vm
            .space
            .classes
            .define("WillowGame.WillowPlayerController", Some(gpc_cls), vec![])
            .expect("WillowPlayerController");

        let decl_native = |vm: &mut Vm, owner: ClassId, path: &str, key: &str, params: Vec<(&str, PropKind)>| -> FuncId {
            let pdecls: Vec<PropertyDecl> = params
                .into_iter()
                .map(|(n, k)| PropertyDecl::new(vm.space.names.intern(n), k))
                .collect();
            vm.declare_function(
                FunctionDecl::native(ObjectPath::parse(path).expect("path"), key)
                    .with_owner(owner)
                    .with_params(pdecls),
            )
            .expect("declare_function")
        };
        let f_set = decl_native(
            &mut h.world.vm,
            ticker_cls,
            "WillowGame.WillowPauseTicker.SetTimer",
            player_login::PAUSE_TICKER_SET_TIMER_KEY,
            vec![
                ("Rate", PropKind::Float),
                ("Loop", PropKind::Bool),
                ("Func", PropKind::Name),
                ("Obj", PropKind::Object { class: obj_cls }),
            ],
        );
        let f_act = decl_native(
            &mut h.world.vm,
            ticker_cls,
            "WillowGame.WillowPauseTicker.IsTimerActive",
            player_login::PAUSE_TICKER_IS_TIMER_ACTIVE_KEY,
            vec![("Func", PropKind::Name), ("Obj", PropKind::Object { class: obj_cls })],
        );
        let f_vfov = decl_native(
            &mut h.world.vm,
            wpc_cls,
            "WillowGame.WillowPlayerController.ToVFOV",
            player_login::TO_VFOV_KEY,
            vec![("HFOV", PropKind::Float)],
        );

        let ticker = h.world.vm.instantiate(ticker_cls, "PauseTicker_0").expect("ticker");
        h.world
            .vm
            .call(f_set, Some(ticker), vec![Value::Float(0.5), Value::Bool(true), Value::Name(ping)])
            .expect("valid pause ticker");
        assert_eq!(
            h.world.vm.call(f_act, Some(ticker), vec![Value::Name(ping)]).expect("active").ret,
            Value::Bool(true)
        );
        for bad_rate in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
            h.world
                .vm
                .call(f_set, Some(ticker), vec![Value::Float(0.5), Value::Bool(true), Value::Name(ping)])
                .expect("re-arm");
            h.world
                .vm
                .call(f_set, Some(ticker), vec![Value::Float(bad_rate), Value::Bool(true), Value::Name(ping)])
                .expect("clear on bad rate");
            assert_eq!(
                h.world.vm.call(f_act, Some(ticker), vec![Value::Name(ping)]).expect("inactive").ret,
                Value::Bool(false),
                "PauseTicker rate {bad_rate:?} must clear entry"
            );
        }

        let wpc = h.world.vm.instantiate(wpc_cls, "WPC_0").expect("wpc");
        for hfov in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -10.0, 0.0, 90.0, 180.0, 360.0] {
            let Value::Float(v) = h.world.vm.call(f_vfov, Some(wpc), vec![Value::Float(hfov)]).expect("ToVFOV").ret else {
                panic!("ToVFOV must return float");
            };
            assert!(v.is_finite() && v >= 0.0, "ToVFOV({hfov:?}) must be finite >= 0, got {v:?}");
        }
    })
    .expect("VM stack thread");
}

#[test]
fn synthetic_latent_sleep_nan_inf_negative_clamping() {
    ow_vm::interp::on_vm_stack(|| {
        // 1. Sleep(NaN) and Sleep(+Inf) clamp LatentFloat to 0.0 and never wedge the state frame.
        for bad_dur in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut h = SyntheticHarness::new(ParityMode::Off);
            let s = h.spawn_class("Engine.Sleeper");
            h.set_prop(s, "SleepDur", Value::Float(bad_dur));
            let state_name = h.world.vm.space.names.intern("Sleeping");
            h.call_method(s, "GotoState", vec![Value::Name(state_name)])
                .expect("GotoState Sleeping");

            // Tick 1: executes Note(1), enters Sleep(clamped 0.0), yields.
            h.world.tick(0.05).expect("tick 1");
            assert_eq!(h.notes_of(s), vec![1]);
            assert_eq!(h.get_prop(s, "LatentFloat"), Value::Float(0.0));

            // Tick 2: polls clamped 0.0 sleep, resumes and runs Note(2).
            h.world.tick(0.05).expect("tick 2");
            assert_eq!(h.notes_of(s), vec![1, 2], "Sleep({bad_dur:?}) must complete instead of hanging");
        }

        // 2. Direct non-finite/negative delta to process_state clamps to 0.0, and corrupted LatentFloat=NaN recovers.
        let mut h = SyntheticHarness::new(ParityMode::Off);
        let s = h.spawn_class("Engine.Sleeper");
        h.set_prop(s, "SleepDur", Value::Float(0.5));
        let state_name = h.world.vm.space.names.intern("Sleeping");
        h.call_method(s, "GotoState", vec![Value::Name(state_name)])
            .expect("GotoState Sleeping");
        h.world.tick(0.05).expect("enter sleep");
        assert_eq!(h.get_prop(s, "LatentFloat"), Value::Float(0.5));

        for bad_delta in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.25] {
            ow_vm::states::process_state(&mut h.world.vm, s, bad_delta).expect("process_state clamps bad delta");
            assert_eq!(
                h.get_prop(s, "LatentFloat"),
                Value::Float(0.5),
                "bad delta {bad_delta:?} must not corrupt LatentFloat"
            );
        }

        // Corrupt LatentFloat directly to NaN and verify next valid tick recovers and resumes Note(2).
        h.set_prop(s, "LatentFloat", Value::Float(f32::NAN));
        h.world.tick(0.05).expect("recover from NaN LatentFloat");
        assert_eq!(h.notes_of(s), vec![1, 2]);
        assert_eq!(h.get_prop(s, "LatentFloat"), Value::Float(0.0));
    })
    .expect("VM stack thread");
}

#[test]
fn synthetic_parity_mode_reference_vs_off_separation() {
    ow_vm::interp::on_vm_stack(|| {
        let mut ref_h = SyntheticHarness::new(ParityMode::Reference);
        let mut off_h = SyntheticHarness::new(ParityMode::Off);

        // 1. Actor.Sleep and register_host_latent stay absent/refused in Reference, active in Off.
        assert!(!ref_h.world.vm.has_native("Actor.Sleep(float)"));
        assert!(off_h.world.vm.has_native("Actor.Sleep(float)"));
        assert!(matches!(
            register_host_latent(
                &mut ref_h.world.vm,
                "SyntheticLatent",
                Rc::new(|_, _, _, _| Ok(LatentStatus::Done)),
            ),
            Err(VmError::Registration { .. })
        ));
        register_host_latent(
            &mut off_h.world.vm,
            "SyntheticLatent",
            Rc::new(|_, _, _, _| Ok(LatentStatus::Done)),
        )
        .expect("Off registers host latent");

        // 2. player_login::register binds nothing in Reference, binds in Off.
        player_login::register(&mut ref_h.world.vm).expect("no-op in Reference");
        assert!(!ref_h.world.vm.is_bound_in(player_login::ENGINE_PACKAGE, player_login::GET_NEXT_PLAYER_ID_KEY));
        assert!(!ref_h.world.vm.is_bound_in(player_login::WILLOW_PACKAGE, player_login::PAUSE_TICKER_SET_TIMER_KEY));
        player_login::register(&mut off_h.world.vm).expect("binds in Off");
        assert!(off_h.world.vm.is_bound_in(player_login::ENGINE_PACKAGE, player_login::GET_NEXT_PLAYER_ID_KEY));
        assert!(off_h.world.vm.is_bound_in(player_login::WILLOW_PACKAGE, player_login::PAUSE_TICKER_SET_TIMER_KEY));

        // 3. Off-only services & map-route bring-up strictly refuse in Reference.
        assert!(matches!(
            enable_live_play_tick_policy(&mut ref_h.world.vm),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        assert!(matches!(
            enable_headless_destroy_presentation(&mut ref_h.world.vm),
            Err(VmError::Registration { .. })
        ));
        assert!(matches!(
            bring_up_map_for_play_with(
                &mut ref_h.world,
                &GameInfoOptions::default(),
                BringUpOptions { reset_time: true, mode: RouteMode::EveryActor },
            ),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));
        let ref_probe = ref_h.spawn_class("Engine.Probe");
        let ref_players = [ref_probe];
        assert!(matches!(
            spawn_play_actor(
                &mut ref_h.world,
                ref_probe,
                &PlayActorInput {
                    url: "SyntheticMap",
                    game_players: &ref_players,
                    net_id: NetIdAnswer::Empty,
                    remote_role: Some(ROLE_SIMULATED_PROXY),
                },
            ),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
        ));

        // 4. Reference preserves write-free NotRead refusal on negative timer rates, while Off executes Gaps §3.1.
        let ping_ref = ref_h.world.vm.space.names.intern("Ping");
        ref_h
            .call_method(
                ref_probe,
                "SetTimer",
                vec![Value::Float(-1.0), Value::Bool(false), Value::Name(ping_ref), Value::Object(None)],
            )
            .expect("SetTimer -1 in Reference");
        assert!(matches!(
            update_pass(&mut ref_h.world.vm, ref_probe, 0.1),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
        ));
        assert!(ref_h.notes_of(ref_probe).is_empty());
        // Clear the negative-rate timer in Reference so the tick-hook check below ticks cleanly.
        ref_h
            .call_method(ref_probe, "ClearTimer", vec![Value::Name(ping_ref), Value::Object(None)])
            .expect("ClearTimer in Reference");

        let off_probe = off_h.spawn_class("Engine.Probe");
        let ping_off = off_h.world.vm.space.names.intern("Ping");
        off_h
            .call_method(
                off_probe,
                "SetTimer",
                vec![Value::Float(-1.0), Value::Bool(false), Value::Name(ping_off), Value::Object(None)],
            )
            .expect("SetTimer -1 in Off");
        update_pass(&mut off_h.world.vm, off_probe, 0.1).expect("Off executes negative non-loop timer");
        assert_eq!(off_h.notes_of(off_probe), vec![100]);

        // 5. Tick hooks and sequence bring-up hooks are strict no-ops in Reference, active in Off.
        let ref_hook_hits = Rc::new(RefCell::new(0usize));
        let off_hook_hits = Rc::new(RefCell::new(0usize));
        {
            let c = Rc::clone(&ref_hook_hits);
            add_tick_hook(&mut ref_h.world.vm, "audit_hook", Rc::new(move |_, _| { *c.borrow_mut() += 1; Ok(()) }))
                .expect("add_tick_hook Reference");
            let c2 = Rc::clone(&ref_hook_hits);
            set_level_sequence_bringup(
                &mut ref_h.world.vm,
                Rc::new(move |_, _, _| { *c2.borrow_mut() += 1; Ok(()) }),
            )
            .expect("set_level_sequence_bringup Reference");
        }
        {
            let c = Rc::clone(&off_hook_hits);
            add_tick_hook(&mut off_h.world.vm, "audit_hook", Rc::new(move |_, _| { *c.borrow_mut() += 1; Ok(()) }))
                .expect("add_tick_hook Off");
            let c2 = Rc::clone(&off_hook_hits);
            set_level_sequence_bringup(
                &mut off_h.world.vm,
                Rc::new(move |_, _, _| { *c2.borrow_mut() += 1; Ok(()) }),
            )
            .expect("set_level_sequence_bringup Off");
        }
        assert!(!notify_level_sequence_bringup(&mut ref_h.world.vm, SequenceBringupEvent::BeginPlay).expect("ref notify"));
        assert!(notify_level_sequence_bringup(&mut off_h.world.vm, SequenceBringupEvent::BeginPlay).expect("off notify"));
        ref_h.world.tick(0.05).expect("ref tick");
        off_h.world.tick(0.05).expect("off tick");
        assert_eq!(*ref_hook_hits.borrow(), 0, "Reference must never invoke Off hooks");
        assert_eq!(*off_hook_hits.borrow(), 2, "Off must invoke both bring-up and tick hooks");
    })
    .expect("VM stack thread");
}

#[test]
fn synthetic_bounded_bytecode_step_execution_and_malformed_guards() {
    ow_vm::interp::on_vm_stack(|| {
        // 1. Bounded step execution stops runaway bytecode in both Off and Reference.
        for mode in [ParityMode::Off, ParityMode::Reference] {
            let mut h = SyntheticHarness::new(mode);
            h.world.vm.limits.step_limit = 64;
            let runner = h.spawn_class("Engine.Runaway");
            let err = h.call_method(runner, "Spin", vec![]).unwrap_err();
            assert_eq!(err, VmError::StepLimit, "runaway Spin must hit StepLimit in {mode:?}");
            assert!(h.world.vm.steps() > 64);

            // Recursive script hits call-depth bound cleanly without stack overflow.
            h.world.vm.limits.step_limit = 10_000;
            h.world.vm.limits.max_call_depth = 12;
            let rec = h.spawn_class("Engine.Recursor");
            let err = h.call_method(rec, "Dive", vec![]).unwrap_err();
            assert!(
                matches!(&err, VmError::Script { message, .. } if message.contains("call depth limit")),
                "expected call depth limit error in {mode:?}, got {err:?}"
            );

            // check_call honors step_limit == 0 write-free.
            h.world.vm.limits.step_limit = 0;
            let spin_fn = h
                .world
                .vm
                .find_function("Engine.Runaway.Spin")
                .expect("Spin function");
            assert_eq!(h.world.vm.check_call(spin_fn, vec![]), Err(VmError::StepLimit));
        }

        // 2. AttrError::WorldTyped conversion handles both VmError and foreign payloads without panic.
        let carried: AttrError = VmError::StepLimit.into_attr_typed();
        assert_eq!(VmError::from(carried), VmError::StepLimit);
        let foreign = AttrError::WorldTyped(AttrWorldError::new(42u32));
        assert!(matches!(VmError::from(foreign), VmError::Attr(AttrError::WorldTyped(_))));

        // 3. Crafted malformed level export with overflowing URL length returns Err without panicking.
        let mut p = PackageBuilder::new_empty();
        p.names(["None"]);
        let engine = p.add_import("Core", "Package", 0, "Engine");
        let level_cls = p.add_import("Core", "Class", engine, "Level");
        let wi_cls = p.add_import("Core", "Class", engine, "WorldInfo");
        let mut level_payload = Vec::new();
        // PropertyPrefix::Ordinary (4 zero bytes) + "None" FName (8 bytes)
        level_payload.extend_from_slice(&0i32.to_le_bytes());
        let none_fname = p.fname("None", 0);
        level_payload.extend_from_slice(&none_fname);
        // Tail: owner = 1 (this level export), count = 1, actor[0] = 2 (WorldInfo), URL protocol length = i32::MAX
        level_payload.extend_from_slice(&1i32.to_le_bytes());
        level_payload.extend_from_slice(&1i32.to_le_bytes());
        level_payload.extend_from_slice(&2i32.to_le_bytes());
        level_payload.extend_from_slice(&i32::MAX.to_le_bytes());
        let level_export = p.add_export(level_cls, "PersistentLevel", level_payload);
        let mut wi_exp = Export::new(wi_cls, "WorldInfo_0", Vec::new());
        wi_exp.outer = level_export;
        p.add_export_with(wi_exp);
        let raw = p.build();
        let pkg = ow_package::package::Package::from_bytes(
            PathBuf::from("BadLevel.upk"),
            "BadLevel".to_string(),
            &raw,
        )
        .expect("parse synthetic pkg");
        assert!(
            read_level_list(&pkg, level_export).is_err(),
            "malformed level tail with huge URL protocol length must return Err cleanly"
        );
    })
    .expect("VM stack thread");
}

// ---------------------------------------------------------------------------------------------------------------
// 2. Real-install 4-map cooked bring-up & stepping verification (`#[ignore = "requires local BL2 install"]`)
// ---------------------------------------------------------------------------------------------------------------

fn discover_cooked_dir() -> PathBuf {
    let env_vars = [
        "BL2_COOKED",
        "OW_COOKED",
        "OW_COOKED_DIR",
        "OW_GAME_DIR",
        "OW_GAME",
        "OPENWILLOW_BL2",
        "OW_BL2_ROOT",
        "BL2_ROOT",
    ];
    let mut candidates: Vec<PathBuf> = env_vars
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    // Windows default Steam locations
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    // Linux default Steam locations
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
    }

    for root in candidates {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else if let Ok(c) = ow_core::install::cooked_or_join(&root) {
            c
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Startup.upk").is_file() && cooked.join("Glacial_P.upk").is_file() {
            return cooked;
        }
    }
    panic!(
        "local BL2 CookedPCConsole install required (set BL2_COOKED / OW_COOKED / OW_BL2_ROOT / OW_GAME_DIR / OPENWILLOW_BL2)"
    );
}

struct ClearSpawnCollision;

impl ow_world::placement::SpawnCollision for ClearSpawnCollision {
    fn box_test(
        &self,
        _extent: [f32; 3],
        _at: [f32; 3],
        _mode: ow_world::placement::Mode,
    ) -> Result<ow_world::placement::Test, VmError> {
        Ok(ow_world::placement::Test::Clear)
    }

    fn box_sweep(
        &self,
        _extent: [f32; 3],
        _start: [f32; 3],
        _end: [f32; 3],
    ) -> Result<ow_world::placement::Sweep, VmError> {
        Ok(ow_world::placement::Sweep::Clear)
    }

    fn point_sweep(
        &self,
        _start: [f32; 3],
        _end: [f32; 3],
    ) -> Result<ow_world::placement::Sweep, VmError> {
        Ok(ow_world::placement::Sweep::Clear)
    }

    fn actor_bounds(
        &self,
        _space: &ObjectSpace,
        _primitive: ObjRef,
    ) -> Result<Option<ow_world::placement::Bounds>, VmError> {
        Ok(None)
    }

    fn holds_no_geometry(&self) -> bool {
        true
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_startup_and_four_first_hour_maps_vm_world_bringup() {
    let cooked = discover_cooked_dir();
    let root = cooked
        .parent()
        .and_then(Path::parent)
        .expect("CookedPCConsole has <install>/WillowGame/CookedPCConsole layout")
        .to_path_buf();

    ow_vm::interp::on_vm_stack(move || {
        let default_game = installed_default_game(&root).expect("installed_default_game");
        let default_server_game =
            installed_default_server_game(&root).expect("installed_default_server_game");
        println!(
            "[4-MAP-AUDIT] cooked={} default_game={default_game:?} default_server_game={default_server_game:?}",
            cooked.display()
        );

        // 1. Startup.upk core class / CDO / function bring-up & bytecode preparation check
        {
            let defs = DefStore::open(
                cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore::open");
            let attrs = AttributeSystem::standard().expect("AttributeSystem::standard");
            let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off);
            natives_core::register(&mut vm).expect("natives_core");
            for cls_path in [
                "Core.Object",
                "Engine.Actor",
                "Engine.WorldInfo",
                "Engine.GameInfo",
                "Engine.PlayerController",
                "Engine.Pawn",
                "WillowGame.WillowGameInfo",
                "WillowGame.WillowCoopGameInfo",
                "WillowGame.WillowPlayerController",
                "WillowGame.WillowPlayerPawn",
                "WillowGame.MissionDefinition",
            ] {
                let cid = vm
                    .find_class(cls_path)
                    .unwrap_or_else(|e| panic!("find_class({cls_path}): {e}"));
                let cdo = vm
                    .defs
                    .class_default(&mut vm.space, cls_path)
                    .unwrap_or_else(|e| panic!("class_default({cls_path}): {e}"));
                let obj = vm.space.heap.get(cdo).expect("CDO resident");
                assert_eq!(obj.class, cid);
            }
            for fn_path in [
                "Engine.Actor.PreBeginPlay",
                "Engine.Actor.PostBeginPlay",
                "Engine.Actor.SetInitialState",
                "Engine.GameInfo.InitGame",
                "Engine.GameInfo.Login",
                "WillowGame.WillowGameInfo.PostLogin",
            ] {
                let fid = vm
                    .find_function(fn_path)
                    .unwrap_or_else(|e| panic!("find_function({fn_path}): {e}"));
                assert!(vm.function(fid).is_some(), "{fn_path} must be declared");
                vm.check_call(fid, vec![])
                    .unwrap_or_else(|e| panic!("check_call({fn_path}) failed: {e}"));
            }
            println!("[4-MAP-AUDIT] Startup.upk 11 classes/CDOs + 6 core functions verified OK");
        }

        // 2. All 4 first-hour maps in ParityMode::Off
        for map_name in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
            let defs = DefStore::open(
                cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore::open");
            let attrs = AttributeSystem::standard().expect("AttributeSystem::standard");
            let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Off)
                .with_stub_policy(StubPolicy::refuse_all());
            natives_core::register(&mut vm).expect("natives_core");
            let pawn_data = ow_world::world::pawn_data::Pack;
            let mut world = World::new(vm, BalanceState::new(default_balance()), &[&pawn_data])
                .expect("World::new");
            ow_world::world::online::register_offline_engine(&mut world.vm)
                .expect("register_offline_engine");
            ow_world::world::physx_level::set_physx_level(
                &mut world.vm,
                ow_world::world::physx_level::HARNESS_PHYSX_LEVEL,
            )
            .expect("set_physx_level");
            player_login::register(&mut world.vm).expect("player_login::register");
            ow_world::placement::install_collision(&mut world.vm, Rc::new(ClearSpawnCollision))
                .expect("install_collision");
            ow_world::world::set_physics::enable_no_level_base_search(&mut world.vm)
                .expect("enable_no_level_base_search");
            ow_world::world::set_base::enable_coincident_turned_hard_attach(&mut world.vm)
                .expect("enable_coincident_turned_hard_attach");
            ow_world::world::proxy_natives::enable_nothing_touched(&mut world.vm)
                .expect("enable_nothing_touched");
            ow_world::world::actor_trace::enable_no_level_world_geometry_trace_miss(&mut world.vm)
                .expect("enable_no_level_world_geometry_trace_miss");
            enable_live_play_tick_policy(&mut world.vm).expect("enable_live_play_tick_policy");
            world
                .set_state_step(Rc::new(ow_vm::states::process_state))
                .expect("set_state_step");
            world
                .set_physics_step(Rc::new(|_vm, _actor, _dt| Ok(())))
                .expect("set_physics_step");

            let pkg_name = PackageName::parse(map_name).expect("valid map name");
            let _player = make_local_player(&mut world, "Engine.LocalPlayer")
                .expect("make_local_player");
            let report = load_map(&mut world, &pkg_name)
                .unwrap_or_else(|e| panic!("{map_name} load_map failed: {e}"));
            let placed_total: usize = report.levels.iter().map(|l| l.placed_total).sum();
            let refused_total: usize = report
                .levels
                .iter()
                .map(|l| l.refused.values().map(|r| r.count).sum::<usize>())
                .sum();
            assert!(
                report.levels.len() >= 2,
                "{map_name} must load persistent + streaming levels, got {}",
                report.levels.len()
            );
            assert!(placed_total > 0, "{map_name} must place actors");
            assert_eq!(refused_total, 0, "{map_name} must have 0 refused actors");
            assert!(
                !report.game_sequences.is_empty(),
                "{map_name} must decode at least one root GameSequence"
            );
            assert!(!is_destroyed(&world.vm.space, report.world_info).expect("wi live"));

            let gi_opts = GameInfoOptions {
                map_name,
                options: "",
                portal: "",
                default_game: default_game.as_deref(),
                default_server_game: default_server_game
                    .as_deref()
                    .or(default_game.as_deref()),
            };
            let bringup_opts = BringUpOptions {
                reset_time: true,
                mode: RouteMode::EveryActor,
            };
            let up = bring_up_map_for_play_with(&mut world, &gi_opts, bringup_opts)
                .unwrap_or_else(|e| panic!("{map_name} bring_up_map_for_play_with failed: {e}"));
            assert_eq!(up.game_info.class, "WillowGame.WillowCoopGameInfo");
            assert!(up.bring_up.routed.init_game, "{map_name} must run InitGame");
            assert!(up.bring_up.routed.init_pass > 0);
            assert!(up.bring_up.routed.pre_begin_play > 0);
            assert!(up.bring_up.routed.post_begin_play > 0);
            assert!(up.bring_up.routed.set_initial_state > 0);
            assert!(world.actors().borrow().begun_play());

            // Verify WorldInfo.GetGameSequence() returns the loaded primary sequence cleanly.
            let wi_cls = world.vm.space.heap.get(report.world_info).expect("wi").class;
            let get_seq = world
                .vm
                .find_method(wi_cls, "GetGameSequence", None)
                .expect("lookup GetGameSequence")
                .expect("GetGameSequence declared");
            let seq_ret = world
                .vm
                .call(get_seq, Some(report.world_info), vec![])
                .expect("WorldInfo.GetGameSequence")
                .ret;
            assert_eq!(
                seq_ret,
                Value::Object(world.primary_game_sequence()),
                "{map_name} GetGameSequence must return primary root sequence"
            );

            // Step 10 ticks (0.5 s total) and verify BadDelta guard on live cooked world.
            assert!(matches!(world.tick(f32::NAN), Err(WorldError::BadDelta(_))));
            assert!(matches!(world.tick(-0.05), Err(WorldError::BadDelta(_))));
            for t in 0..10 {
                world
                    .tick(0.05)
                    .unwrap_or_else(|e| panic!("{map_name} tick {t} failed: {e}"));
            }
            let ts_prop = world.vm.space.prop(wi_cls, "TimeSeconds").expect("TimeSeconds");
            let Value::Float(ts) = world
                .vm
                .space
                .read(report.world_info, PropAddr::scalar(ts_prop))
                .expect("read TimeSeconds")
            else {
                panic!("TimeSeconds must be float");
            };
            assert!(
                ts.is_finite() && *ts >= 0.45 && *ts <= 0.55,
                "{map_name} TimeSeconds after 10x0.05s ticks expected ~0.5, got {ts}"
            );

            let mut fail_kinds: BTreeMap<&'static str, usize> = BTreeMap::new();
            for f in &up.bring_up.failures {
                *fail_kinds.entry(f.step).or_default() += 1;
            }
            let diag = live_play_tick_diagnostics(&world.vm);
            println!(
                "[4-MAP-AUDIT {map_name}] levels={} placed={} refused={} seqs={} game={} \
                 routed=(init_pass={}, pre={}, post={}, state={}, static={}, destroyed={}) \
                 bringup_failures={:?} ticks=10/10 time_seconds={} diag_keys={}",
                report.levels.len(),
                placed_total,
                refused_total,
                report.game_sequences.len(),
                up.game_info.class,
                up.bring_up.routed.init_pass,
                up.bring_up.routed.pre_begin_play,
                up.bring_up.routed.post_begin_play,
                up.bring_up.routed.set_initial_state,
                up.bring_up.routed.marked_static,
                up.bring_up.routed.destroyed,
                fail_kinds,
                ts,
                diag.len()
            );
        }

        // 3. ParityMode::Reference verification on cooked Glacial_P and Sanctuary_P
        for map_name in ["Glacial_P", "Sanctuary_P"] {
            let defs = DefStore::open(
                cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Reference,
            )
            .expect("DefStore::open Reference");
            let attrs = AttributeSystem::standard().expect("AttributeSystem::standard");
            let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(attrs), ParityMode::Reference)
                .with_stub_policy(StubPolicy::refuse_all());
            natives_core::register(&mut vm).expect("natives_core Reference");
            let mut world = World::new(vm, BalanceState::new(default_balance()), &[]).expect("World::new Reference");
            let pkg_name = PackageName::parse(map_name).expect("valid map name");
            let report = load_map(&mut world, &pkg_name)
                .unwrap_or_else(|e| panic!("{map_name} Reference load_map failed: {e}"));
            let placed_total: usize = report.levels.iter().map(|l| l.placed_total).sum();
            assert!(placed_total > 0, "{map_name} Reference must place actors");
            assert!(matches!(
                bring_up_map_for_play_with(
                    &mut world,
                    &GameInfoOptions {
                        map_name,
                        options: "",
                        portal: "",
                        default_game: default_game.as_deref(),
                        default_server_game: default_server_game.as_deref(),
                    },
                    BringUpOptions { reset_time: true, mode: RouteMode::EveryActor },
                ),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
            ));
            assert!(matches!(
                enable_live_play_tick_policy(&mut world.vm),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
            ));
            println!(
                "[4-MAP-AUDIT {map_name} Reference] levels={} placed={} bringup/live_play_policy refused write-free OK",
                report.levels.len(),
                placed_total
            );
        }
    })
    .expect("VM stack thread");
}
