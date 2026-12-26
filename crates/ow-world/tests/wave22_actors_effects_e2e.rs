//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Wave 22 #2 E2E tests for `ow-world` (`actors.rs`):
//! - Strict `ParityMode::Reference` preservation: all 11 Off-only actor walk iterators remain unbound,
//!   `enable_effects_coordinator` / `enable_gfx_manager_notifications` / `enable_headless_destroy_presentation`
//!   refuse with `VmError::Registration`, and Reference destroy invariants stay unchanged.
//! - First-hour `ParityMode::Off` actor walks: `ComponentList`, cycle-safe `AllOwnedComponents`, and front-to-back
//!   `TraceActors` (finite/negative guards, cylinder + extent inflation, `bCollideActors`, class filter, tie-break
//!   ordering, and native iterator registration).
//! - Deterministic per-walk iteration cap enforcement across all 11 Off-only walk helpers (plus clamping).
//! - Bounded `ParityMode::Off` `EffectsCoordinatorState` and `GfxManagerNotificationStub` dispatch/recording,
//!   cap enforcement (`dropped_records`), UTF-8 label truncation, commit-time `Destroyed()` re-check, preservation
//!   of default `EFFECTS_COORDINATOR_NOT_PORTED` / `GFX_MANAGER_NOT_PORTED`, gameplay-manager `NotRead` guards,
//!   and network `PlayerController` destroy refusal.
//!
//! Synthetic fixtures only (AGENTS.md rule 9). All Off-mode rules exercised here are **UNVERIFIED** in game.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::notyet::Missing;
use ow_core::ParityMode;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_vm::api::{IteratorResult, StubPolicy, Vm};
use ow_vm::error::VmError;
use ow_vm::natives_core;
use ow_world::actors::{
    ALL_OWNED_COMPONENTS_KEY, BASED_ACTORS_KEY, CHILD_ACTORS_KEY, COLLIDING_ACTORS_KEY,
    COMPONENT_LIST_KEY, EFFECTS_COORDINATOR_ENABLED_LINE, EFFECTS_COORDINATOR_HEADLESS_LINE,
    EFFECTS_COORDINATOR_NOT_PORTED, EFFECTS_COORDINATOR_RECORDED_LINE, EffectEventKind,
    EffectsCoordinatorState, GFX_MANAGER_HEADLESS_LINE, GFX_MANAGER_NOT_PORTED,
    GFX_MANAGER_NOTIFICATIONS_ENABLED_LINE, GFX_MANAGER_RECORDED_LINE,
    HARD_MAX_EFFECT_RECORDS, HARD_MAX_WALK_ITERATIONS, OVERLAPPING_ACTORS_KEY,
    POPULATION_MASTER_NOT_READ, RADIUS_ACTORS_KEY, ROLE_AUTHORITY, SpawnRequest,
    TOUCHING_ACTORS_KEY, TRACE_ACTORS_KEY, VISIBLE_ACTORS_KEY, VISIBLE_COLLIDING_ACTORS_KEY,
    destroy, effects_coordinator, enable_effects_coordinator, enable_gfx_manager_notifications,
    enable_headless_destroy_presentation, gfx_manager_notifications, spawn,
};
use ow_world::world::{BalanceState, World};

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

fn build_synthetic_packages() -> (Vec<u8>, Vec<u8>) {
    let mut core = ScriptToy::with_imports(&[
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
    let object = core.class("Object", 0);
    let vector = toy_struct(&mut core, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        core.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut core, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        core.prop("Int", rotator, f, 0, 0);
    }
    let component = core.class("Component", object);
    core.prop("Object", component, "Owner", 0, object);
    core.prop("Object", component, "Scene", 0, object);
    toy_array_of(&mut core, component, "Components", "Object", component);
    toy_array_of(&mut core, component, "AllOwnedComponents", "Object", component);
    let special_comp = core.class("SpecialComponent", component);
    core.prop("Int", special_comp, "TagNum", 0, 0);

    let mut eng = ScriptToy::with_imports(&[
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
    let core_pkg = eng.p.add_import("Core", "Package", 0, "Core");
    let imp_object = eng.p.add_import("Core", "Class", core_pkg, "Object");
    let imp_vector = eng.p.add_import("Core", "ScriptStruct", imp_object, "Vector");
    let imp_rotator = eng.p.add_import("Core", "ScriptStruct", imp_object, "Rotator");
    let imp_component = eng.p.add_import("Core", "Class", core_pkg, "Component");

    let cyl = eng.class("CylinderComponent", imp_component);
    eng.prop("Float", cyl, "CollisionRadius", 0, 0);
    eng.prop("Float", cyl, "CollisionHeight", 0, 0);

    let actor = eng.class("Actor", imp_object);
    for b in [
        "bStatic",
        "bNoDelete",
        "bDeleteMe",
        "bPendingDelete",
        "bNetTemporary",
        "bHidden",
        "bCollideActors",
        "bBlockActors",
        "bCollideWorld",
        "bCollideWhenPlacing",
        "bShouldBaseAtStartup",
        "bTickIsDisabled",
        "bIsPlayer",
    ] {
        eng.prop("Bool", actor, b, 0, 0);
    }
    for b in ["Role", "RemoteRole", "TickGroup"] {
        eng.prop("Byte", actor, b, 0, 0);
    }
    for f in ["LifeSpan", "CreationTime"] {
        eng.prop("Float", actor, f, 0, 0);
    }
    for o in ["Owner", "Base", "Instigator", "WorldInfo"] {
        eng.prop("Object", actor, o, 0, actor);
    }
    eng.prop("Object", actor, "CollisionComponent", 0, imp_object);
    eng.prop("Struct", actor, "Location", 0, imp_vector);
    eng.prop("Struct", actor, "Rotation", 0, imp_rotator);
    for a in [
        "Attached",
        "Touching",
        "GeneratedEvents",
        "Components",
        "AllComponents",
        "AllOwnedComponents",
    ] {
        toy_array_of(&mut eng, actor, a, "Object", imp_object);
    }

    let wi = eng.class("WorldInfo", actor);
    eng.prop("Byte", wi, "NetMode", 0, 0);
    for f in ["TimeSeconds", "RealTimeSeconds", "TimeDilation", "DeltaSeconds"] {
        eng.prop("Float", wi, f, 0, 0);
    }
    eng.prop("Bool", wi, "bBegunPlay", 0, 0);
    eng.prop("Object", wi, "ControllerList", 0, actor);
    eng.prop("Object", wi, "PawnList", 0, actor);

    let ctrl = eng.class("Controller", actor);
    eng.prop("Object", ctrl, "NextController", 0, ctrl);
    eng.prop("Object", ctrl, "ResourcePoolManager", 0, actor);
    eng.prop("Object", ctrl, "Pawn", 0, actor);

    let pc = eng.class("PlayerController", ctrl);
    eng.prop("Object", pc, "Player", 0, imp_object);
    eng.prop("Object", pc, "CheatManager", 0, imp_object);
    eng.prop("Object", pc, "PlayerInput", 0, imp_object);
    eng.prop("Object", pc, "NavigationHandle", 0, imp_object);

    let probe = eng.class("Probe", actor);
    let _target = eng.class("Target", probe);
    let cb_actor = eng.class("EffectsCbActor", actor);
    let spec = FunctionSpec::new(0x400 | 0x20000, "Destroyed");
    let _cb_destroyed = eng.function(cb_actor, "Destroyed", &[], None, &[], &spec, |_| None);

    let ec_c = eng.class("WillowEffectCoordinator", imp_object);
    toy_array_of(&mut eng, ec_c, "Processes", "Object", imp_object);

    let pm_c = eng.class("PopulationMaster", imp_object);
    toy_array_of(&mut eng, pm_c, "OpportunityList", "Object", imp_object);

    let gfx_c = eng.class("GFxMovieManager", imp_object);
    toy_array_of(&mut eng, gfx_c, "MoviePools", "Object", imp_object);

    let wg_c = eng.class("WillowGlobals", imp_object);
    eng.prop("Object", wg_c, "TheEffectsCoordinator", 0, ec_c);
    eng.prop("Object", wg_c, "ThePopulationMaster", 0, pm_c);
    eng.prop("Object", wg_c, "TheGFxManager", 0, gfx_c);

    let _dummy_c = eng.class("EntryItem", imp_object);

    (core.p.build(), eng.p.build())
}

static NEXT_TMP_DIR: AtomicU32 = AtomicU32::new(1);

struct Fixture {
    w: World,
    dir: PathBuf,
    wi: ObjRef,
    probe: ClassId,
    target: ClassId,
    cb_actor: ClassId,
    cyl: ClassId,
    comp: ClassId,
    special_comp: ClassId,
    ctrl: ClassId,
    pc: ClassId,
    ec_c: ClassId,
    pm_c: ClassId,
    gfx_c: ClassId,
    wg_c: ClassId,
    entry_c: ClassId,
    object_c: ClassId,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn new_fixture(parity: ParityMode) -> Fixture {
    let dir = std::env::temp_dir().join(format!(
        "ow_wave22_actors_effects_{}_{}",
        std::process::id(),
        NEXT_TMP_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let (core_bytes, eng_bytes) = build_synthetic_packages();
    std::fs::write(dir.join("Core.upk"), core_bytes).expect("write Core.upk");
    std::fs::write(dir.join("Engine.upk"), eng_bytes).expect("write Engine.upk");

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, parity)
        .expect("open synthetic DefStore");
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        parity,
    )
    .with_stub_policy(StubPolicy::refuse_all());
    natives_core::register(&mut vm).expect("register core natives");
    let mut w = World::new(vm, BalanceState::new(default_balance()), &[]).expect("World::new");

    let wi_class = w.vm.find_class("Engine.WorldInfo").expect("WorldInfo");
    let wi = w.vm.instantiate(wi_class, "WorldInfo_0").expect("wi");
    set_prop(&mut w.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut w.vm, wi, "TimeSeconds", Value::Float(5.0));
    set_prop(&mut w.vm, wi, "Role", Value::Byte(ROLE_AUTHORITY));
    w.actors().borrow_mut().place_world_info(wi).expect("place wi");
    w.actors().borrow_mut().begin_play();

    let probe = w.vm.find_class("Engine.Probe").expect("Probe");
    let target = w.vm.find_class("Engine.Target").expect("Target");
    let cb_actor = w.vm.find_class("Engine.EffectsCbActor").expect("EffectsCbActor");
    let cyl = w.vm.find_class("Engine.CylinderComponent").expect("CylinderComponent");
    let comp = w.vm.find_class("Core.Component").expect("Component");
    let special_comp = w.vm.find_class("Core.SpecialComponent").expect("SpecialComponent");
    let ctrl = w.vm.find_class("Engine.Controller").expect("Controller");
    let pc = w.vm.find_class("Engine.PlayerController").expect("PlayerController");
    let ec_c = w.vm.find_class("Engine.WillowEffectCoordinator").expect("EC");
    let pm_c = w.vm.find_class("Engine.PopulationMaster").expect("PM");
    let gfx_c = w.vm.find_class("Engine.GFxMovieManager").expect("GFx");
    let wg_c = w.vm.find_class("Engine.WillowGlobals").expect("WG");
    let entry_c = w.vm.find_class("Engine.EntryItem").expect("EntryItem");
    let object_c = w.vm.find_class("Core.Object").expect("Object");

    Fixture {
        w,
        dir,
        wi,
        probe,
        target,
        cb_actor,
        cyl,
        comp,
        special_comp,
        ctrl,
        pc,
        ec_c,
        pm_c,
        gfx_c,
        wg_c,
        entry_c,
        object_c,
    }
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).expect("get").class;
    let p = vm.space.prop(class, name).expect(name);
    vm.space.write(o, PropAddr::scalar(p), v).expect("write");
}

fn get_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).expect("get").class;
    let p = vm.space.prop(class, name).expect(name);
    vm.space.read(o, PropAddr::scalar(p)).expect("read").clone()
}

fn make_vec(vm: &Vm, xyz: [f32; 3]) -> Value {
    let vec_ty = vm.space.classes.struct_by_path("Core.Object.Vector").expect("Vector");
    let layout = vm.space.classes.struct_layout(vec_ty).expect("layout");
    let mut fields = vec![Value::Float(0.0); layout.fields().count()];
    for (name, val) in [("X", xyz[0]), ("Y", xyz[1]), ("Z", xyz[2])] {
        let nid = vm.space.names.find(name).expect(name);
        let (idx, _) = layout.field(nid).expect(name);
        fields[idx as usize] = Value::Float(val);
    }
    Value::Struct(Rc::new(StructValue { ty: vec_ty, fields }))
}

fn make_actor(fx: &mut Fixture, class: ClassId, name: &str, loc: [f32; 3], collide: bool) -> ObjRef {
    let o = fx.w.vm.instantiate(class, name).expect("instantiate");
    set_prop(&mut fx.w.vm, o, "Role", Value::Byte(ROLE_AUTHORITY));
    set_prop(&mut fx.w.vm, o, "bCollideActors", Value::Bool(collide));
    let v = make_vec(&fx.w.vm, loc);
    set_prop(&mut fx.w.vm, o, "Location", v);
    let wi = fx.wi;
    set_prop(&mut fx.w.vm, o, "WorldInfo", Value::Object(Some(wi)));
    o
}

fn spawn_actor(fx: &mut Fixture, class: ClassId, loc: [f32; 3], collide: bool) -> ObjRef {
    let wi = fx.wi;
    let req = SpawnRequest::new(Some(class))
        .with_location(make_vec(&fx.w.vm, loc))
        .with_no_collision_fail(true);
    let o = spawn(&mut fx.w.vm, wi, &req)
        .expect("spawn")
        .expect("spawned");
    set_prop(&mut fx.w.vm, o, "Role", Value::Byte(ROLE_AUTHORITY));
    set_prop(&mut fx.w.vm, o, "bCollideActors", Value::Bool(collide));
    o
}

fn attach_cylinder(fx: &mut Fixture, actor: ObjRef, name: &str, radius: f32, half_height: f32) {
    let cyl_c = fx.cyl;
    let c = fx.w.vm.instantiate(cyl_c, name).expect("cyl");
    set_prop(&mut fx.w.vm, c, "CollisionRadius", Value::Float(radius));
    set_prop(&mut fx.w.vm, c, "CollisionHeight", Value::Float(half_height));
    set_prop(&mut fx.w.vm, actor, "CollisionComponent", Value::Object(Some(c)));
}

fn install_globals(fx: &mut Fixture) -> (ObjRef, ObjRef, ObjRef, ObjRef) {
    let (wg_c, ec_c, pm_c, gfx_c) = (fx.wg_c, fx.ec_c, fx.pm_c, fx.gfx_c);
    let wg = fx.w.vm.instantiate(wg_c, "WillowGlobals_0").expect("wg");
    let ec = fx.w.vm.instantiate(ec_c, "EffectsCoordinator_0").expect("ec");
    let pm = fx.w.vm.instantiate(pm_c, "PopulationMaster_0").expect("pm");
    let gfx = fx.w.vm.instantiate(gfx_c, "GFxManager_0").expect("gfx");
    set_prop(&mut fx.w.vm, wg, "TheEffectsCoordinator", Value::Object(Some(ec)));
    set_prop(&mut fx.w.vm, wg, "ThePopulationMaster", Value::Object(Some(pm)));
    set_prop(&mut fx.w.vm, wg, "TheGFxManager", Value::Object(Some(gfx)));
    fx.w.query().borrow_mut().set_globals(wg);
    (wg, ec, pm, gfx)
}

#[test]
fn parity_mode_reference_preserves_all_refusals_and_blocks_off_services() {
    let mut fx = new_fixture(ParityMode::Reference);

    // All Off-only opt-ins strictly refuse in Reference mode.
    assert!(matches!(
        enable_effects_coordinator(&mut fx.w.vm, 16),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_gfx_manager_notifications(&mut fx.w.vm, 16),
        Err(VmError::Registration { .. })
    ));
    assert!(matches!(
        enable_headless_destroy_presentation(&mut fx.w.vm),
        Err(VmError::Registration { .. })
    ));
    assert!(effects_coordinator(&fx.w.vm).is_none());
    assert!(gfx_manager_notifications(&fx.w.vm).is_none());

    // All 11 Off-only actor walk iterators remain unbound in ParityMode::Reference.
    let all_keys = [
        CHILD_ACTORS_KEY,
        BASED_ACTORS_KEY,
        TOUCHING_ACTORS_KEY,
        RADIUS_ACTORS_KEY,
        COLLIDING_ACTORS_KEY,
        OVERLAPPING_ACTORS_KEY,
        VISIBLE_ACTORS_KEY,
        VISIBLE_COLLIDING_ACTORS_KEY,
        COMPONENT_LIST_KEY,
        ALL_OWNED_COMPONENTS_KEY,
        TRACE_ACTORS_KEY,
    ];
    for key in all_keys {
        fx.w.vm
            .register_iterator(key, Rc::new(|_| Ok(IteratorResult::new(1, Vec::new()))))
            .unwrap_or_else(|e| panic!("{key} must stay unbound in Reference mode: {e}"));
    }

    // Reference Actor.Destroy on a generic actor with Base != None still refuses NotRead.
    let probe_c = fx.probe;
    let base_a = make_actor(&mut fx, probe_c, "Base_Ref", [0.0, 0.0, 0.0], true);
    let child_a = make_actor(&mut fx, probe_c, "Child_Ref", [0.0, 0.0, 0.0], true);
    set_prop(&mut fx.w.vm, child_a, "Base", Value::Object(Some(base_a)));
    assert!(matches!(
        destroy(&mut fx.w.vm, child_a),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // Reference Actor.Destroy on a Controller still runs the Reference stand-in (marks bDeleteMe).
    let ctrl_c = fx.ctrl;
    let ctrl = make_actor(&mut fx, ctrl_c, "Ctrl_Ref", [0.0, 0.0, 0.0], false);
    assert!(destroy(&mut fx.w.vm, ctrl).expect("ref ctrl destroy"));
    assert_eq!(get_prop(&fx.w.vm, ctrl, "bDeleteMe"), Value::Bool(true));
    assert_eq!(get_prop(&fx.w.vm, ctrl, "bPendingDelete"), Value::Bool(false));
}

#[test]
fn off_mode_new_actor_walks_component_list_all_owned_and_trace_actors() {
    let mut fx = new_fixture(ParityMode::Off);
    let (probe_c, target_c, comp_c, spec_c) = (fx.probe, fx.target, fx.comp, fx.special_comp);
    let owner = spawn_actor(&mut fx, probe_c, [0.0, 0.0, 0.0], false);

    // Build component graph with a cycle (c1 -> c2 -> c1), a SpecialComponent, and a destroyed entry.
    let c1 = fx.w.vm.instantiate(comp_c, "Comp_1").expect("c1");
    let c2 = fx.w.vm.instantiate(spec_c, "Comp_2").expect("c2");
    let c3 = fx.w.vm.instantiate(spec_c, "Comp_3").expect("c3");
    let c_dead = fx.w.vm.instantiate(comp_c, "Comp_Dead").expect("c_dead");
    fx.w.vm.space.heap.get_mut(c_dead).expect("mut").destroyed = true;

    set_prop(&mut fx.w.vm, c1, "Components", Value::array(vec![Value::Object(Some(c2))]));
    set_prop(
        &mut fx.w.vm,
        c2,
        "AllOwnedComponents",
        Value::array(vec![Value::Object(Some(c1)), Value::Object(Some(c3))]),
    );
    set_prop(
        &mut fx.w.vm,
        owner,
        "Components",
        Value::array(vec![
            Value::Object(None),
            Value::Object(Some(c_dead)),
            Value::Object(Some(c1)),
        ]),
    );

    {
        let a = fx.w.actors();
        let a = a.borrow();
        assert_eq!(
            a.walk_components(&fx.w.vm.space, owner, None)
                .expect("walk_components"),
            vec![c1]
        );
        assert_eq!(
            a.walk_components(&fx.w.vm.space, owner, Some(spec_c))
                .expect("walk_components filtered"),
            Vec::<ObjRef>::new()
        );
        // Cycle-safe BFS: c1, c2, c3 with zero duplicates and c_dead skipped.
        assert_eq!(
            a.walk_all_owned_components(&fx.w.vm.space, owner, None)
                .expect("walk_all_owned"),
            vec![c1, c2, c3]
        );
        assert_eq!(
            a.walk_all_owned_components(&fx.w.vm.space, owner, Some(spec_c))
                .expect("walk_all_owned filtered"),
            vec![c2, c3]
        );
    }

    // TraceActors: place actors along +X axis, one offset vertically, one non-colliding, one destroyed.
    let far = spawn_actor(&mut fx, target_c, [300.0, 0.0, 0.0], true);
    attach_cylinder(&mut fx, far, "FarCyl", 20.0, 40.0);
    let mid = spawn_actor(&mut fx, probe_c, [150.0, 10.0, 10.0], true);
    attach_cylinder(&mut fx, mid, "MidCyl", 25.0, 30.0);
    let near = spawn_actor(&mut fx, target_c, [60.0, 0.0, 0.0], true);
    attach_cylinder(&mut fx, near, "NearCyl", 15.0, 20.0);
    let _no_col = spawn_actor(&mut fx, target_c, [80.0, 0.0, 0.0], false);
    let _high = spawn_actor(&mut fx, target_c, [100.0, 0.0, 200.0], true);
    let dead = spawn_actor(&mut fx, target_c, [40.0, 0.0, 0.0], true);
    fx.w.vm.space.heap.get_mut(dead).expect("mut").destroyed = true;

    // Tie-break test: two overlapping actors at the exact same location preserve level list order.
    let tie_a = spawn_actor(&mut fx, target_c, [200.0, 0.0, 0.0], true);
    attach_cylinder(&mut fx, tie_a, "TieACyl", 10.0, 20.0);
    let tie_b = spawn_actor(&mut fx, target_c, [200.0, 0.0, 0.0], true);
    attach_cylinder(&mut fx, tie_b, "TieBCyl", 10.0, 20.0);

    // Lateral actor caught only when extent inflates the trace.
    let side = spawn_actor(&mut fx, target_c, [120.0, 50.0, 0.0], true);
    attach_cylinder(&mut fx, side, "SideCyl", 10.0, 20.0);

    {
        let a = fx.w.actors();
        let a = a.borrow();
        let all_hits = a
            .walk_trace(&fx.w.vm, [0.0, 0.0, 0.0], [400.0, 0.0, 0.0], [0.0, 0.0, 0.0], None)
            .expect("trace all");
        assert_eq!(all_hits, vec![near, mid, tie_a, tie_b, far]);

        let target_hits = a
            .walk_trace(
                &fx.w.vm,
                [0.0, 0.0, 0.0],
                [400.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                Some(target_c),
            )
            .expect("trace targets");
        assert_eq!(target_hits, vec![near, tie_a, tie_b, far]);

        assert!(
            a.walk_trace(&fx.w.vm, [0.0, 0.0, 0.0], [400.0, 0.0, 0.0], [0.0, 45.0, 0.0], None)
                .expect("trace wide")
                .contains(&side)
        );

        // Non-finite / negative guards yield empty results cleanly.
        assert!(
            a.walk_trace(&fx.w.vm, [f32::NAN, 0.0, 0.0], [100.0, 0.0, 0.0], [0.0, 0.0, 0.0], None)
                .expect("nan start")
                .is_empty()
        );
        assert!(
            a.walk_trace(&fx.w.vm, [0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], [0.0, 0.0, 0.0], None)
                .expect("inf end")
                .is_empty()
        );
        assert!(
            a.walk_trace(&fx.w.vm, [0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [-1.0, 0.0, 0.0], None)
                .expect("neg extent")
                .is_empty()
        );
    }

    // All 3 new iterators must already be registered in ParityMode::Off.
    for key in [COMPONENT_LIST_KEY, ALL_OWNED_COMPONENTS_KEY, TRACE_ACTORS_KEY] {
        let dup = fx
            .w
            .vm
            .register_iterator(key, Rc::new(|_| Ok(IteratorResult::new(1, Vec::new()))));
        assert!(
            matches!(dup, Err(VmError::Registration { .. })),
            "{key} must be registered in ParityMode::Off"
        );
    }
}

#[test]
fn off_mode_walk_iteration_cap_enforced_across_all_variants() {
    let mut fx = new_fixture(ParityMode::Off);
    let (probe_c, target_c, comp_c) = (fx.probe, fx.target, fx.comp);

    // Clamping bounds check.
    fx.w.actors().borrow_mut().set_max_walk_iterations(0);
    assert_eq!(fx.w.actors().borrow().max_walk_iterations(), 1);
    fx.w.actors().borrow_mut().set_max_walk_iterations(usize::MAX);
    assert_eq!(
        fx.w.actors().borrow().max_walk_iterations(),
        HARD_MAX_WALK_ITERATIONS
    );

    let owner = spawn_actor(&mut fx, probe_c, [0.0, 0.0, 0.0], true);
    let mut children = Vec::new();
    let mut comps = Vec::new();
    for i in 0..8 {
        let c = spawn_actor(&mut fx, target_c, [0.0, 0.0, 0.0], true);
        set_prop(&mut fx.w.vm, c, "Owner", Value::Object(Some(owner)));
        children.push(c);
        let cmp = fx.w.vm.instantiate(comp_c, &format!("Cmp{i}")).expect("cmp");
        comps.push(cmp);
    }
    set_prop(
        &mut fx.w.vm,
        owner,
        "Attached",
        Value::array(children.iter().map(|&o| Value::Object(Some(o))).collect()),
    );
    set_prop(
        &mut fx.w.vm,
        owner,
        "Touching",
        Value::array(children.iter().map(|&o| Value::Object(Some(o))).collect()),
    );
    set_prop(
        &mut fx.w.vm,
        owner,
        "Components",
        Value::array(comps.iter().map(|&o| Value::Object(Some(o))).collect()),
    );

    // Cap to 3 visited entries: world_info is index 0, owner is index 1, children[0] is index 2.
    fx.w.actors().borrow_mut().set_max_walk_iterations(3);
    let a = fx.w.actors();
    let a = a.borrow();
    assert_eq!(
        a.walk_children(&fx.w.vm.space, owner, None).expect("ch"),
        vec![children[0]]
    );
    assert_eq!(
        a.walk_based(&fx.w.vm.space, owner, None).expect("bs"),
        children[..3].to_vec()
    );
    assert_eq!(
        a.walk_touching(&fx.w.vm.space, owner, None).expect("tc"),
        children[..3].to_vec()
    );
    assert_eq!(
        a.walk_components(&fx.w.vm.space, owner, None).expect("cm"),
        comps[..3].to_vec()
    );
    assert_eq!(
        a.walk_all_owned_components(&fx.w.vm.space, owner, None)
            .expect("aoc"),
        comps[..3].to_vec()
    );
    assert_eq!(
        a.walk_radius(&fx.w.vm.space, [0.0, 0.0, 0.0], 50.0, Some(target_c))
            .expect("rad"),
        vec![children[0]]
    );
    assert_eq!(
        a.walk_colliding(&fx.w.vm, [0.0, 0.0, 0.0], 50.0, false, Some(target_c), None)
            .expect("col"),
        vec![children[0]]
    );
    assert_eq!(
        a.walk_overlapping(&fx.w.vm.space, [0.0, 0.0, 0.0], 50.0, false, Some(target_c))
            .expect("ovl"),
        vec![children[0]]
    );
    assert_eq!(
        a.walk_visible(&fx.w.vm, [0.0, 0.0, 0.0], 50.0, Some(target_c))
            .expect("vis"),
        vec![children[0]]
    );
    assert_eq!(
        a.walk_visible_colliding(
            &fx.w.vm,
            [0.0, 0.0, 0.0],
            50.0,
            false,
            [0.0, 0.0, 0.0],
            true,
            Some(target_c),
            None,
        )
        .expect("vis_col"),
        vec![children[0]]
    );
    assert_eq!(
        a.walk_trace(
            &fx.w.vm,
            [-10.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [5.0, 5.0, 5.0],
            Some(target_c),
        )
        .expect("tr"),
        vec![children[0]]
    );
}

#[test]
fn off_mode_bounded_effects_coordinator_dispatch_pop_and_destroy_notification() {
    let mut fx = new_fixture(ParityMode::Off);
    let (probe_c, entry_c, cb_c) = (fx.probe, fx.entry_c, fx.cb_actor);
    let (_wg, ec, _pm, _gfx) = install_globals(&mut fx);
    let proc0 = fx.w.vm.instantiate(entry_c, "Proc_0").expect("proc0");
    let proc1 = fx.w.vm.instantiate(entry_c, "Proc_1").expect("proc1");
    set_prop(
        &mut fx.w.vm,
        ec,
        "Processes",
        Value::array(vec![Value::Object(Some(proc0)), Value::Object(Some(proc1))]),
    );

    // 1. Default Off behavior (no opt-in): still strictly refuses NotPorted with 0 writes.
    let a0 = spawn_actor(&mut fx, probe_c, [0.0, 0.0, 0.0], false);
    let w0 = fx.w.vm.space.heap.committed_writes();
    assert!(matches!(
        destroy(&mut fx.w.vm, a0),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted && n.what == EFFECTS_COORDINATOR_NOT_PORTED
    ));
    assert_eq!(fx.w.vm.space.heap.committed_writes(), w0);

    // 2. Unit checks on clamping and zero capacity.
    let huge = EffectsCoordinatorState::new(usize::MAX);
    assert_eq!(huge.max_records(), HARD_MAX_EFFECT_RECORDS);
    let mut zero = EffectsCoordinatorState::new(0);
    assert!(!zero.dispatch_effect(a0, None, "dropped"));
    assert_eq!(zero.len(), 0);
    assert_eq!(zero.dropped_records(), 1);

    // 3. Opt in with cap = 2, verify duplicate refusal and log line.
    let coord = enable_effects_coordinator(&mut fx.w.vm, 2).expect("enable ec");
    assert!(matches!(
        enable_effects_coordinator(&mut fx.w.vm, 4),
        Err(VmError::Registration { .. })
    ));
    assert!(
        fx.w
            .vm
            .log
            .iter()
            .any(|l| l == EFFECTS_COORDINATOR_ENABLED_LINE)
    );

    // Direct dispatch + UTF-8 multi-byte label truncation + pop + drain.
    let long_utf8 = "é".repeat(100); // 200 bytes
    assert!(coord.borrow_mut().dispatch_effect(a0, Some(proc0), &long_utf8));
    assert!(coord.borrow_mut().pop_effect(a0, Some(proc0), "StopBeam"));
    assert!(!coord.borrow_mut().dispatch_effect(a0, Some(proc1), "Overflow"));
    assert_eq!(coord.borrow().len(), 2);
    assert_eq!(coord.borrow().dropped_records(), 1);
    let drained = coord.borrow_mut().drain();
    assert_eq!(drained.len(), 2);
    assert_eq!(drained[0].seq, 0);
    assert_eq!(drained[0].kind, EffectEventKind::Dispatched);
    assert!(drained[0].label.len() <= 128);
    assert_eq!(drained[1].seq, 1);
    assert_eq!(drained[1].kind, EffectEventKind::Popped);
    assert!(coord.borrow().is_empty());

    // 4. Actor.Destroy with non-empty Processes records PoppedOnDestroy cleanly (without mutating Processes).
    let a1 = spawn_actor(&mut fx, probe_c, [0.0, 0.0, 0.0], false);
    let a2 = spawn_actor(&mut fx, probe_c, [0.0, 0.0, 0.0], false);
    assert!(destroy(&mut fx.w.vm, a0).expect("d0"));
    assert!(destroy(&mut fx.w.vm, a1).expect("d1"));
    assert!(destroy(&mut fx.w.vm, a2).expect("d2 capped"));

    assert_eq!(coord.borrow().len(), 2);
    assert_eq!(coord.borrow().dropped_records(), 2);
    let snap = coord.borrow().snapshot();
    assert_eq!(snap[0].actor, a0);
    assert_eq!(snap[0].process, Some(ec));
    assert_eq!(snap[0].kind, EffectEventKind::PoppedOnDestroy);
    assert_eq!(snap[0].process_count, 2);
    assert_eq!(snap[1].actor, a1);
    assert!(
        fx.w
            .vm
            .log
            .iter()
            .any(|l| l == EFFECTS_COORDINATOR_RECORDED_LINE)
    );
    match get_prop(&fx.w.vm, ec, "Processes") {
        Value::Array(items) => assert_eq!(items.len(), 2),
        other => panic!("expected Processes array, got {other:?}"),
    }

    // 5. Destroyed() callback populating Processes mid-destroy records at commit time only.
    coord.borrow_mut().clear();
    fx.w.vm
        .register_native(
            "EffectsCbActor.Destroyed()",
            Rc::new(move |c| {
                let cls = c.vm.space.heap.get(ec)?.class;
                let p = c.vm.space.prop(cls, "Processes").expect("Processes");
                c.vm.space.write(
                    ec,
                    PropAddr::scalar(p),
                    Value::array(vec![Value::Object(Some(proc0))]),
                )?;
                Ok(Value::None)
            }),
        )
        .expect("register");
    set_prop(&mut fx.w.vm, ec, "Processes", Value::array(vec![]));
    let cb_a = spawn_actor(&mut fx, cb_c, [0.0, 0.0, 0.0], false);
    assert!(destroy(&mut fx.w.vm, cb_a).expect("cb destroy"));
    let cb_snap = coord.borrow().snapshot();
    assert_eq!(cb_snap.len(), 1);
    assert_eq!(cb_snap[0].actor, cb_a);
    assert_eq!(cb_snap[0].process_count, 1);
}

#[test]
fn off_mode_bounded_gfx_manager_notifications_and_gameplay_guards_preserved() {
    use ow_object::layout::{PropKind, PropertyDecl};

    // 1. Hand-built ObjectSpace (no package code layer) so `GearboxFramework.IGFxActorMovie`
    //    resolves directly via `ClassTable::is_child_of` (matching destroy_notification_tests.rs).
    let mut space = ObjectSpace::new();
    let reg = |space: &mut ObjectSpace,
               path: &str,
               super_class: Option<ClassId>,
               props: Vec<(&str, PropKind, i32)>| {
        let decls = props
            .into_iter()
            .map(|(name, kind, dim)| {
                let mut d = PropertyDecl::new(space.names.intern(name), kind);
                d.array_dim = dim;
                d
            })
            .collect();
        space
            .classes
            .define(path, super_class, decls)
            .expect("define class")
    };

    let object_c = reg(&mut space, "Core.Object", None, vec![]);
    let obj_k = PropKind::Object { class: object_c };
    let objs_k = PropKind::Array(Box::new(obj_k.clone()));
    let actor_c = reg(
        &mut space,
        "Engine.Actor",
        Some(object_c),
        vec![
            ("bStatic", PropKind::Bool, 1),
            ("bNoDelete", PropKind::Bool, 1),
            ("bDeleteMe", PropKind::Bool, 1),
            ("bPendingDelete", PropKind::Bool, 1),
            ("bNetTemporary", PropKind::Bool, 1),
            ("Role", PropKind::Byte { enum_: None }, 1),
            ("Owner", obj_k.clone(), 1),
            ("Base", obj_k.clone(), 1),
            ("Attached", objs_k.clone(), 1),
            ("Touching", objs_k.clone(), 1),
            ("GeneratedEvents", objs_k.clone(), 1),
        ],
    );
    let plain_c = reg(&mut space, "Engine.PlainActor", Some(actor_c), vec![]);
    let igfx_c = reg(&mut space, "GearboxFramework.IGFxActorMovie", Some(actor_c), vec![]);
    let movie_c = reg(&mut space, "WillowGame.MovieActor", Some(igfx_c), vec![]);
    let ec_c = reg(
        &mut space,
        "WillowGame.WillowEffectCoordinator",
        Some(object_c),
        vec![("Processes", objs_k.clone(), 1)],
    );
    let gfx_c = reg(
        &mut space,
        "GearboxFramework.GFxMovieManager",
        Some(object_c),
        vec![("MoviePools", objs_k, 1)],
    );
    let wg_c = reg(
        &mut space,
        "WillowGame.WillowGlobals",
        Some(object_c),
        vec![
            ("TheEffectsCoordinator", obj_k.clone(), 1),
            ("TheGFxManager", obj_k, 1),
        ],
    );
    let entry_c = reg(&mut space, "Test.Entry", Some(object_c), vec![]);

    let defs = DefStore::new_empty();
    let mut vm = Vm::new(
        space,
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let actors = vm
        .add_service(ow_world::actors::Actors::new(actor_c))
        .expect("actors service");
    let wi = vm.instantiate(actor_c, "WI_0").expect("wi");
    actors.borrow_mut().place_world_info(wi).expect("place wi");
    actors.borrow_mut().begin_play();
    ow_world::query::install(&mut vm).expect("install query");

    let wg = vm.instantiate(wg_c, "WG_0").expect("wg");
    let ec = vm.instantiate(ec_c, "EC_0").expect("ec");
    let gfx = vm.instantiate(gfx_c, "GFx_0").expect("gfx");
    let entry = vm.instantiate(entry_c, "Pool_0").expect("entry");
    set_prop(&mut vm, wg, "TheEffectsCoordinator", Value::Object(Some(ec)));
    set_prop(&mut vm, wg, "TheGFxManager", Value::Object(Some(gfx)));
    set_prop(&mut vm, gfx, "MoviePools", Value::array(vec![Value::Object(Some(entry))]));
    vm.service::<ow_world::query::WorldQuery>()
        .expect("wq")
        .borrow_mut()
        .set_globals(wg);

    // Default Off without opt-in still refuses GFX_MANAGER_NOT_PORTED on IGFxActorMovie.
    let mv0 = vm.instantiate(movie_c, "MV0").expect("mv0");
    set_prop(&mut vm, mv0, "Role", Value::Byte(ROLE_AUTHORITY));
    match destroy(&mut vm, mv0) {
        Err(VmError::NotYet(n))
            if n.missing == Missing::NotPorted && n.what == GFX_MANAGER_NOT_PORTED => {}
        other => panic!("expected GFX_MANAGER_NOT_PORTED, got {other:?}"),
    }

    // Enable both bounded recorders AND HeadlessDestroyPresentation; bounded recorders take precedence.
    let ec_state = enable_effects_coordinator(&mut vm, 4).expect("ec");
    let gfx_stub = enable_gfx_manager_notifications(&mut vm, 1).expect("gfx");
    enable_headless_destroy_presentation(&mut vm).expect("headless");
    assert!(vm.log.iter().any(|l| l == GFX_MANAGER_NOTIFICATIONS_ENABLED_LINE));
    assert!(matches!(
        enable_gfx_manager_notifications(&mut vm, 2),
        Err(VmError::Registration { .. })
    ));

    set_prop(&mut vm, ec, "Processes", Value::array(vec![Value::Object(Some(entry))]));

    // Non-IGFxActorMovie actor records EffectsCoordinator but NOT GFxManager.
    let plain = vm.instantiate(plain_c, "Plain").expect("plain");
    set_prop(&mut vm, plain, "Role", Value::Byte(ROLE_AUTHORITY));
    assert!(destroy(&mut vm, plain).expect("plain"));
    assert_eq!(ec_state.borrow().len(), 1);
    assert_eq!(gfx_stub.borrow().len(), 0);

    // First IGFxActorMovie records unregister; second hits cap cleanly.
    let mv1 = vm.instantiate(movie_c, "MV1").expect("mv1");
    set_prop(&mut vm, mv1, "Role", Value::Byte(ROLE_AUTHORITY));
    assert!(destroy(&mut vm, mv0).expect("mv0"));
    assert!(destroy(&mut vm, mv1).expect("mv1"));
    assert_eq!(gfx_stub.borrow().len(), 1);
    assert_eq!(gfx_stub.borrow().dropped_records(), 1);
    let rec = &gfx_stub.borrow().snapshot()[0];
    assert_eq!(rec.seq, 0);
    assert_eq!(rec.actor, mv0);
    assert_eq!(rec.manager, gfx);
    assert_eq!(rec.pool_count, 1);
    assert!(vm.log.iter().any(|l| l == GFX_MANAGER_RECORDED_LINE));
    assert!(!vm.log.iter().any(|l| l == EFFECTS_COORDINATOR_HEADLESS_LINE));
    assert!(!vm.log.iter().any(|l| l == GFX_MANAGER_HEADLESS_LINE));

    // 2. Package-backed World checks: gameplay manager (PopulationMaster) & network PlayerController refusals.
    let mut fx = new_fixture(ParityMode::Off);
    let (probe_c, pc_c, entry_c, obj_c) = (fx.probe, fx.pc, fx.entry_c, fx.object_c);
    let (_wg, _ec, pm, _gfx) = install_globals(&mut fx);
    let pkg_entry = fx.w.vm.instantiate(entry_c, "Entry_0").expect("entry");
    enable_effects_coordinator(&mut fx.w.vm, 4).expect("ec");
    enable_gfx_manager_notifications(&mut fx.w.vm, 1).expect("gfx");
    enable_headless_destroy_presentation(&mut fx.w.vm).expect("headless");

    set_prop(
        &mut fx.w.vm,
        pm,
        "OpportunityList",
        Value::array(vec![Value::Object(Some(pkg_entry))]),
    );
    let blocked = spawn_actor(&mut fx, probe_c, [0.0, 0.0, 0.0], false);
    assert!(matches!(
        destroy(&mut fx.w.vm, blocked),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what == POPULATION_MASTER_NOT_READ
    ));

    set_prop(&mut fx.w.vm, pm, "OpportunityList", Value::array(vec![]));
    let net_pc = spawn_actor(&mut fx, pc_c, [0.0, 0.0, 0.0], false);
    let conn = fx.w.vm.instantiate(obj_c, "NetConn_0").expect("conn");
    set_prop(&mut fx.w.vm, net_pc, "Player", Value::Object(Some(conn)));
    assert!(matches!(
        destroy(&mut fx.w.vm, net_pc),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted && n.what.contains("network player's controller")
    ));
}
