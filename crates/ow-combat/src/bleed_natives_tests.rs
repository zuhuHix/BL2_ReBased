//! Synthetic fixture tests for `bleed_natives` (`docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` §7,
//! "Link 13-14 natives" items 1 and 3-13). Invented classes and values only (AGENTS.md rule 9).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;
use ow_world::placement::{Mode, NoLevel, SpawnCollision, Sweep, Test, install_collision};

use super::*;
use crate::hit::CombatState;
use crate::hit::access::{get, set};

static NEXT: AtomicU32 = AtomicU32::new(0);
const NATIVE: u32 = 0x400 | 0x20000;

struct WithGeometry;
impl SpawnCollision for WithGeometry {
    fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
        Ok(Test::Clear)
    }
    fn box_sweep(&self, _extent: [f32; 3], _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }
    fn point_sweep(&self, _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }
    fn holds_no_geometry(&self) -> bool {
        false
    }
}

struct BlockedGeometry;
impl SpawnCollision for BlockedGeometry {
    fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
        Ok(Test::Blocked)
    }
    fn box_sweep(&self, _extent: [f32; 3], start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Hit {
            location: start,
            normal: [0.0, 0.0, 1.0],
            fraction: 0.0,
        })
    }
    fn point_sweep(&self, start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Hit {
            location: start,
            normal: [0.0, 0.0, 1.0],
            fraction: 0.0,
        })
    }
    fn holds_no_geometry(&self) -> bool {
        false
    }
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    object: ClassId,
    actor: ClassId,
    world_info: ClassId,
    game_info: ClassId,
    skill_mgr: ClassId,
    controller: ClassId,
    willow_player_controller: ClassId,
    willow_mind: ClassId,
    willow_player_pawn: ClassId,
    willow_ai_pawn: ClassId,
    vehicle: ClassId,
    status_comp: ClassId,
    status_effect_def: ClassId,
    behavior_cls: ClassId,
    react_target: ClassId,
    react_stop_target: ClassId,
    pop_den: ClassId,
    ak_event_cls: ClassId,
    ak_component: ClassId,
    dle_component: ClassId,
    cylinder_component: ClassId,
    other_component: ClassId,
    vector_sid: StructId,
    rotator_sid: StructId,
    ongoing_sid: StructId,
    active_effect_sid: StructId,
    overlay_sid: StructId,
    holster_sid: StructId,
    // Functions
    f_clear_status: FuncId,
    f_clear_overlay: FuncId,
    f_play_cam: FuncId,
    f_stop_cam: FuncId,
    f_ctrl_local: FuncId,
    f_pc_local: FuncId,
    f_stop_sounds: FuncId,
    f_set_collision: FuncId,
    f_is_using_veh: FuncId,
    f_term_ragdoll: FuncId,
    f_set_loc: FuncId,
    f_no_fail_loc: FuncId,
    f_set_rot: FuncId,
    f_mark_dles: FuncId,
    f_refresh_gear: FuncId,
    f_set_hidden: FuncId,
    f_play_ui_pc: FuncId,
    f_play_ui_pawn: FuncId,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn decl_arr(vm: &mut Vm, name: &str, kind: PropKind, dim: i32) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind).with_array_dim(dim)
}

fn def_class(vm: &mut Vm, path: &str, base: ClassId, props: Vec<PropertyDecl>) -> ClassId {
    vm.space.classes.define(path, Some(base), props).unwrap()
}

fn def_native(
    vm: &mut Vm,
    path: &str,
    owner: ClassId,
    params: &[(&str, PropKind, u64)],
    ret: Option<PropKind>,
) -> FuncId {
    let params = params
        .iter()
        .map(|(n, k, flags)| PropertyDecl::new(vm.space.names.intern(n), k.clone()).with_flags(*flags))
        .collect();
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), path)
        .with_owner(owner)
        .with_params(params);
    let d = match ret {
        Some(k) => d.with_result(PropertyDecl::new(vm.space.names.intern("ReturnValue"), k)),
        None => d,
    };
    vm.declare_function(d).unwrap()
}

fn make(vm: &mut Vm, class: ClassId, name: &str) -> ObjRef {
    vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
}

fn vec_val(sid: StructId, x: f32, y: f32, z: f32) -> Value {
    Value::structure(sid, vec![Value::Float(x), Value::Float(y), Value::Float(z)])
}

fn rot_val(sid: StructId, p: i32, y: i32, r: i32) -> Value {
    Value::structure(sid, vec![Value::Int(p), Value::Int(y), Value::Int(r)])
}

fn counters(vm: &Vm) -> (u64, u64, u64, u64) {
    (
        vm.space.heap.committed_writes(),
        vm.rng.draws(),
        vm.defs.load_transitions(),
        vm.class_code_loads(),
    )
}

fn fx(mode: ParityMode) -> Fx {
    fx_with(mode, register)
}

fn fx_with(mode: ParityMode, reg: fn(&mut Vm) -> Result<(), VmError>) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-bleed-natives-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    // Minimal Engine.upk declaring Actor (with CollisionChanged), Controller, PlayerController (with
    // IsLocalPlayerController), and Pawn so find_method / find_loaded_event resolve them through the package loader.
    let engine = {
        let mut t = ScriptToy::new(&["Bool"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let a = t.class("Actor", obj);
        t.function(a, "CollisionChanged", &[], None, &[], &FunctionSpec::new(NATIVE, "CollisionChanged"), |_| None);
        let ctrl = t.class("Controller", a);
        let pc = t.class("PlayerController", ctrl);
        t.function(
            pc,
            "IsLocalPlayerController",
            &[],
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "IsLocalPlayerController"),
            |_| None,
        );
        t.class("Pawn", a);
        t.build()
    };
    // Minimal WillowGame.upk declaring WillowGameInfo.GetSkillManager, SkillEffectManager.NotifySkillEvent,
    // WillowPawn, WillowPlayerPawn, WillowAIPawn, WillowPlayerController, Behavior_StatusEnd.ApplyBehavior,
    // and ReactToPrimaryStatusEffect test targets.
    let willow = {
        let mut t = ScriptToy::new(&["Object", "Byte", "Bool", "Float", "Struct", "ScriptStruct"]);
        let c = t.p.add_import("Core", "Package", 0, "Core");
        let obj = t.p.add_import("Core", "Class", c, "Object");
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let eng_pc = t.p.add_import("Core", "Class", eng, "PlayerController");
        let eng_pawn = t.p.add_import("Core", "Class", eng, "Pawn");
        let gi = t.class("WillowGameInfo", obj);
        t.function(
            gi,
            "GetSkillManager",
            &[],
            Some(("Object", obj)),
            &[],
            &FunctionSpec::new(NATIVE, "GetSkillManager"),
            |_| None,
        );
        let sm = t.class("SkillEffectManager", obj);
        let nse_params = [
            Param::new("Byte", "EventType"),
            Param { kind: "Object".into(), name: "EventInstigator".into(), flags: 0, type_ref: obj },
            Param { kind: "Object".into(), name: "EventRecipient".into(), flags: 0, type_ref: obj },
            Param { kind: "Object".into(), name: "DamageSource".into(), flags: 0, type_ref: obj },
            Param { kind: "Object".into(), name: "Pipeline".into(), flags: 0, type_ref: obj },
            Param { kind: "Object".into(), name: "ContextObject".into(), flags: 0, type_ref: obj },
        ];
        t.function(
            sm,
            "NotifySkillEvent",
            &nse_params,
            None,
            &[],
            &FunctionSpec::new(NATIVE, "NotifySkillEvent"),
            |_| None,
        );
        let wpc = t.class("WillowPlayerController", eng_pc);
        let cold_pc = t.class("ColdPlayerController", wpc);
        t.function(
            cold_pc,
            "IsLocalPlayerController",
            &[],
            Some(("Bool", 0)),
            &[],
            &FunctionSpec::new(NATIVE, "IsLocalPlayerController"),
            |_| None,
        );
        let wp = t.class("WillowPawn", eng_pawn);
        t.class("WillowPlayerPawn", wp);
        t.class("WillowAIPawn", wp);
        let beh = t.class("Behavior_StatusEnd", obj);
        let kinfo = ow_package::testkit::reflect::toy_struct(&mut t, beh, "BehaviorKernelInfo", None);
        t.prop("Bool", kinfo, "bIsInitialRunOfThisBehavior", 0, 0);
        t.prop("Float", kinfo, "NextExecutionDelayTime", 0, 0);
        let evdata = ow_package::testkit::reflect::toy_struct(&mut t, beh, "BehaviorEventData", None);
        let ab_params = [
            Param { kind: "Object".into(), name: "SelfObject".into(), flags: 0, type_ref: obj },
            Param {
                kind: "Struct".into(),
                name: "KernelInfo".into(),
                flags: PropertyDecl::OUT,
                type_ref: kinfo,
            },
            Param { kind: "Object".into(), name: "Instigator".into(), flags: 0, type_ref: obj },
            Param { kind: "Object".into(), name: "Other".into(), flags: 0, type_ref: obj },
            Param { kind: "Struct".into(), name: "EventData".into(), flags: 0, type_ref: evdata },
        ];
        t.function(
            beh,
            "ApplyBehavior",
            &ab_params,
            None,
            &[],
            &FunctionSpec::new(NATIVE, "ApplyBehavior"),
            |_| None,
        );
        let react_param = [Param {
            kind: "Object".into(),
            name: "PrimaryEffect".into(),
            flags: 0,
            type_ref: obj,
        }];
        let rt = t.class("TestReactTarget", obj);
        t.function(
            rt,
            "ReactToPrimaryStatusEffect",
            &react_param,
            None,
            &[],
            &FunctionSpec::new(NATIVE, "ReactToPrimaryStatusEffect"),
            |_| None,
        );
        let rst = t.class("TestReactStopTarget", obj);
        t.function(
            rst,
            "ReactToPrimaryStatusEffect",
            &react_param,
            None,
            &[],
            &FunctionSpec::new(NATIVE, "ReactToPrimaryStatusEffect"),
            |_| None,
        );
        t.build()
    };
    let files = [
        ("Core.upk", core.as_slice()),
        ("Engine.upk", engine.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    vm.add_service(CombatState::default()).unwrap();

    let object = vm.find_class("Core.Object").unwrap();
    let o = PropKind::Object { class: object };
    let o_arr = PropKind::Array(Box::new(o.clone()));

    let net_mode_names = ["NM_Standalone", "NM_DedicatedServer", "NM_ListenServer", "NM_Client"]
        .map(|n| vm.space.names.intern(n))
        .to_vec();
    let net_mode = vm
        .space
        .classes
        .define_enum("Engine.WorldInfo.ENetMode", net_mode_names)
        .unwrap();
    let phys_names = ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Interpolating", "PHYS_RigidBody"]
        .map(|n| vm.space.names.intern(n))
        .to_vec();
    let phys_enum = vm.space.classes.define_enum("Engine.Actor.EPhysics", phys_names).unwrap();

    let vec_fields = vec![
        decl(&mut vm, "X", PropKind::Float),
        decl(&mut vm, "Y", PropKind::Float),
        decl(&mut vm, "Z", PropKind::Float),
    ];
    let vector_sid = vm.space.classes.define_struct("Core.Object.Vector", None, vec_fields).unwrap();
    let rot_fields = vec![
        decl(&mut vm, "Pitch", PropKind::Int),
        decl(&mut vm, "Yaw", PropKind::Int),
        decl(&mut vm, "Roll", PropKind::Int),
    ];
    let rotator_sid = vm.space.classes.define_struct("Core.Object.Rotator", None, rot_fields).unwrap();
    let ongoing_fields = vec![
        decl(&mut vm, "Severity", PropKind::Float),
        decl(&mut vm, "Active", PropKind::Bool),
    ];
    let ongoing_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.OngoingEffectInfo", None, ongoing_fields)
        .unwrap();
    let active_effect_fields = vec![decl(&mut vm, "StatusEffectDefinition", o.clone())];
    let active_effect_sid = vm
        .space
        .classes
        .define_struct("WillowGame.StatusEffectsComponent.ActiveStatusEffectData", None, active_effect_fields)
        .unwrap();
    let overlay_fields = vec![decl(&mut vm, "Tag", PropKind::Int)];
    let overlay_sid = vm
        .space
        .classes
        .define_struct("WillowGame.WillowPlayerController.PostProcessOverlayInfo", None, overlay_fields)
        .unwrap();
    let holster_fields = vec![
        decl(&mut vm, "Mesh", o.clone()),
        decl(&mut vm, "State", PropKind::Byte { enum_: None }),
    ];
    let holster_sid = vm
        .space
        .classes
        .define_struct("WillowGame.WillowPawn.HolsterSlot", None, holster_fields)
        .unwrap();

    let actor_props = |vm: &mut Vm| -> Vec<PropertyDecl> {
        vec![
            decl(vm, "WorldInfo", o.clone()),
            decl(vm, "Owner", o.clone()),
            decl(vm, "Base", o.clone()),
            decl(vm, "Attached", o_arr.clone()),
            decl(vm, "Touching", o_arr.clone()),
            decl(vm, "Components", o_arr.clone()),
            decl(vm, "Location", PropKind::Struct(vector_sid)),
            decl(vm, "Rotation", PropKind::Struct(rotator_sid)),
            decl(vm, "Physics", PropKind::Byte { enum_: Some(phys_enum) }),
            decl(vm, "bStatic", PropKind::Bool),
            decl(vm, "bMovable", PropKind::Bool),
            decl(vm, "bDeleteMe", PropKind::Bool),
            decl(vm, "bHidden", PropKind::Bool),
            decl(vm, "bNetDirty", PropKind::Bool),
            decl(vm, "bCollideActors", PropKind::Bool),
            decl(vm, "bBlockActors", PropKind::Bool),
            decl(vm, "bIgnoreEncroachers", PropKind::Bool),
            decl(vm, "bCollideWorld", PropKind::Bool),
            decl(vm, "bCollideWhenPlacing", PropKind::Bool),
            decl(vm, "bCollideComplex", PropKind::Bool),
            decl(vm, "bNoEncroachCheck", PropKind::Bool),
            decl(vm, "bCollideAsEncroacher", PropKind::Bool),
            decl(vm, "bJustTeleported", PropKind::Bool),
            decl(vm, "bAlwaysEncroachCheck", PropKind::Bool),
            decl(vm, "CollisionComponent", o.clone()),
        ]
    };

    let base_actor = vm.find_class("Engine.Actor").unwrap();
    let base_ctrl = vm.find_class("Engine.Controller").unwrap();
    let base_pc = vm.find_class("Engine.PlayerController").unwrap();
    let base_pawn = vm.find_class("Engine.Pawn").unwrap();
    let base_gi = vm.find_class("WillowGame.WillowGameInfo").unwrap();
    let skill_mgr = vm.find_class("WillowGame.SkillEffectManager").unwrap();
    let base_wpc = vm.find_class("WillowGame.WillowPlayerController").unwrap();
    let base_wp = vm.find_class("WillowGame.WillowPawn").unwrap();
    let base_wpp = vm.find_class("WillowGame.WillowPlayerPawn").unwrap();
    let base_wai = vm.find_class("WillowGame.WillowAIPawn").unwrap();
    let react_target = vm.find_class("WillowGame.TestReactTarget").unwrap();
    let react_stop_target = vm.find_class("WillowGame.TestReactStopTarget").unwrap();

    let wi_props = vec![
        decl(&mut vm, "NetMode", PropKind::Byte { enum_: Some(net_mode) }),
        decl(&mut vm, "Game", o.clone()),
    ];
    let world_info = def_class(&mut vm, "Engine.WorldInfo", base_actor, wi_props);

    let gi_props = vec![decl(&mut vm, "GlobalSkillManager", o.clone())];
    let game_info = def_class(&mut vm, "WillowGame.TestWillowGameInfo", base_gi, gi_props);

    let mut ctrl_props = actor_props(&mut vm);
    ctrl_props.push(decl(&mut vm, "Pawn", o.clone()));
    let controller = def_class(&mut vm, "Test.Controller", base_ctrl, ctrl_props);
    let mind_props = vec![decl(&mut vm, "PopulationOpportunityIndex", PropKind::Int)];
    let willow_mind = def_class(&mut vm, "WillowGame.WillowMind", controller, mind_props);

    let mut wpc_props = actor_props(&mut vm);
    wpc_props.push(decl(&mut vm, "Pawn", o.clone()));
    wpc_props.push(decl(&mut vm, "Player", o.clone()));
    wpc_props.push(decl(&mut vm, "CameraAnimPlayer", o.clone()));
    wpc_props.push(decl(
        &mut vm,
        "PostProcessOverlayList",
        PropKind::Array(Box::new(PropKind::Struct(overlay_sid))),
    ));
    let willow_player_controller = def_class(&mut vm, "Test.WillowPlayerController", base_wpc, wpc_props);

    let vehicle = def_class(&mut vm, "Engine.Vehicle", base_pawn, vec![]);

    let mut wpp_props = actor_props(&mut vm);
    wpp_props.push(decl(&mut vm, "Controller", o.clone()));
    wpp_props.push(decl(&mut vm, "DrivenVehicle", o.clone()));
    wpp_props.push(decl(&mut vm, "Mesh", o.clone()));
    wpp_props.push(decl(&mut vm, "InvManager", o.clone()));
    wpp_props.push(decl(&mut vm, "HolsteredWeaponSlotUsed", PropKind::Byte { enum_: None }));
    wpp_props.push(decl(&mut vm, "CurrentNumOfHolsteredWeaponSlots", PropKind::Byte { enum_: None }));
    wpp_props.push(decl_arr(&mut vm, "HolsteredWeaponSlots", PropKind::Struct(holster_sid), 3));
    wpp_props.push(decl_arr(
        &mut vm,
        "HolsteredWeaponDisplaySlots",
        PropKind::Struct(holster_sid),
        3,
    ));
    let willow_player_pawn = def_class(&mut vm, "Test.WillowPlayerPawn", base_wpp, wpp_props);

    let mut wai_props = actor_props(&mut vm);
    wai_props.push(decl(&mut vm, "Controller", o.clone()));
    wai_props.push(decl(&mut vm, "MyWillowMind", o.clone()));
    let willow_ai_pawn = def_class(&mut vm, "Test.WillowAIPawn", base_wai, wai_props);

    let sc_props = vec![
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "ActiveEmitters", o_arr.clone()),
        decl(&mut vm, "ActiveEffectSounds", o_arr.clone()),
        decl(
            &mut vm,
            "ActiveStatusEffects",
            PropKind::Array(Box::new(PropKind::Struct(active_effect_sid))),
        ),
        decl(
            &mut vm,
            "OngoingEffects",
            PropKind::Array(Box::new(PropKind::Struct(ongoing_sid))),
        ),
        decl(&mut vm, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut vm, "LastPrimaryStatusEffect", o.clone()),
        decl(&mut vm, "OwnerTarget", o.clone()),
    ];
    let status_comp = def_class(&mut vm, "WillowGame.StatusEffectsComponent", object, sc_props);

    let sed_props = vec![
        decl(&mut vm, "StatusEffectType", PropKind::Byte { enum_: None }),
        decl(&mut vm, "OnDurationEnd", o_arr.clone()),
    ];
    let status_effect_def = def_class(&mut vm, "WillowGame.StatusEffectDefinition", object, sed_props);

    let behavior_cls = vm.find_class("WillowGame.Behavior_StatusEnd").unwrap();

    let den_props = vec![
        decl(&mut vm, "SharedThreatDens", o_arr.clone()),
        decl(&mut vm, "TrackedStat", PropKind::Byte { enum_: None }),
        decl(&mut vm, "StatValue", PropKind::Int),
        decl(&mut vm, "Aspect", o.clone()),
        decl(&mut vm, "Aspects", o_arr.clone()),
    ];
    let pop_den = def_class(&mut vm, "WillowGame.PopulationOpportunityDen", object, den_props);

    let ak_event_props = vec![decl(&mut vm, "Tag", PropKind::Int)];
    let ak_event_cls = def_class(&mut vm, "Engine.AkEvent", object, ak_event_props);

    let ak_props = vec![decl(&mut vm, "Tag", PropKind::Int)];
    let ak_component = def_class(&mut vm, "Engine.AkComponent", object, ak_props);
    let dle_props = vec![decl(&mut vm, "Tag", PropKind::Int)];
    let dle_component = def_class(&mut vm, "Engine.DynamicLightEnvironmentComponent", object, dle_props);
    let cyl_props = vec![
        decl(&mut vm, "CollisionRadius", PropKind::Float),
        decl(&mut vm, "CollisionHeight", PropKind::Float),
    ];
    let cylinder_component = def_class(&mut vm, "Engine.CylinderComponent", object, cyl_props);
    let other_component = def_class(&mut vm, "Engine.OtherComponent", object, vec![]);

    let f_clear_status = def_native(
        &mut vm,
        CLEAR_ALL_STATUS_EFFECTS,
        status_comp,
        &[("bInstant", PropKind::Bool, PropertyDecl::OPTIONAL)],
        None,
    );
    let f_clear_overlay = def_native(
        &mut vm,
        CLEAR_POST_PROCESS_OVERLAY_QUEUE,
        base_wpc,
        &[("IndexToKeep", PropKind::Int, 0)],
        None,
    );
    let f_play_cam = def_native(&mut vm, PLAY_CAMERA_ANIM, base_wpc, &[], None);
    let f_stop_cam = def_native(
        &mut vm,
        STOP_CAMERA_ANIM,
        base_wpc,
        &[("bImmediate", PropKind::Bool, PropertyDecl::OPTIONAL)],
        None,
    );
    let f_ctrl_local = def_native(&mut vm, CONTROLLER_IS_LOCAL, base_ctrl, &[], Some(PropKind::Bool));
    let f_pc_local = def_native(
        &mut vm,
        PLAYER_CONTROLLER_IS_LOCAL,
        base_pc,
        &[],
        Some(PropKind::Bool),
    );
    let f_stop_sounds = def_native(&mut vm, STOP_SOUNDS, base_wp, &[], None);
    let f_set_collision = def_native(
        &mut vm,
        SET_COLLISION,
        base_actor,
        &[
            ("bNewColActors", PropKind::Bool, PropertyDecl::OPTIONAL),
            ("bNewBlockActors", PropKind::Bool, PropertyDecl::OPTIONAL),
            ("bNewIgnoreEncroachers", PropKind::Bool, PropertyDecl::OPTIONAL),
        ],
        None,
    );
    let f_is_using_veh = def_native(
        &mut vm,
        IS_USING_VEHICLE_EX,
        base_ctrl,
        &[
            ("bCheckDrivenVehicle", PropKind::Bool, PropertyDecl::OPTIONAL),
            ("Vehicle", o.clone(), PropertyDecl::OUT),
        ],
        Some(PropKind::Bool),
    );
    let f_term_ragdoll = def_native(&mut vm, TERM_RAGDOLL, base_pawn, &[], Some(PropKind::Bool));
    let f_set_loc = def_native(
        &mut vm,
        SET_LOCATION,
        base_actor,
        &[("NewLocation", PropKind::Struct(vector_sid), 0)],
        Some(PropKind::Bool),
    );
    let f_no_fail_loc = def_native(
        &mut vm,
        NO_FAIL_SET_PAWN_LOCATION,
        base_wpc,
        &[("P", o.clone(), 0), ("Loc", PropKind::Struct(vector_sid), 0)],
        Some(PropKind::Bool),
    );
    let f_set_rot = def_native(
        &mut vm,
        SET_ROTATION,
        base_actor,
        &[("NewRotation", PropKind::Struct(rotator_sid), 0)],
        Some(PropKind::Bool),
    );
    let f_mark_dles = def_native(&mut vm, MARK_DLES_FOR_UPDATE, base_wpp, &[], None);
    let f_refresh_gear = def_native(&mut vm, REFRESH_GEAR_LIKENESS, base_wp, &[], None);
    let f_set_hidden = def_native(
        &mut vm,
        SET_HIDDEN,
        base_actor,
        &[("bNewHidden", PropKind::Bool, 0)],
        None,
    );
    let f_play_ui_pc = def_native(&mut vm, PLAY_UI_AK_EVENT_PC, base_wpc, &[("Event", o.clone(), 0)], None);
    let f_play_ui_pawn = def_native(&mut vm, PLAY_UI_AK_EVENT_PAWN, base_wpp, &[("Event", o, 0)], None);

    reg(&mut vm).unwrap();

    Fx {
        vm,
        dir,
        object,
        actor: base_actor,
        world_info,
        game_info,
        skill_mgr,
        controller,
        willow_player_controller,
        willow_mind,
        willow_player_pawn,
        willow_ai_pawn,
        vehicle,
        status_comp,
        status_effect_def,
        behavior_cls,
        react_target,
        react_stop_target,
        pop_den,
        ak_event_cls,
        ak_component,
        dle_component,
        cylinder_component,
        other_component,
        vector_sid,
        rotator_sid,
        ongoing_sid,
        active_effect_sid,
        overlay_sid,
        holster_sid,
        f_clear_status,
        f_clear_overlay,
        f_play_cam,
        f_stop_cam,
        f_ctrl_local,
        f_pc_local,
        f_stop_sounds,
        f_set_collision,
        f_is_using_veh,
        f_term_ragdoll,
        f_set_loc,
        f_no_fail_loc,
        f_set_rot,
        f_mark_dles,
        f_refresh_gear,
        f_set_hidden,
        f_play_ui_pc,
        f_play_ui_pawn,
    }
}

/// §7 item 1: `StatusEffectsComponent.ClearAllStatusEffects`
#[test]
fn clear_all_status_effects_empty_path_refusals_and_no_preflight_dispatch() {
    let mut x = fx(ParityMode::Off);
    // Spy on WillowGameInfo.GetSkillManager to prove preflight NEVER dispatches it.
    let dispatched = Rc::new(Cell::new(false));
    let flag = Rc::clone(&dispatched);
    let gsm = x.vm.find_function("WillowGame.WillowGameInfo.GetSkillManager").unwrap();
    x.vm.register_native_for(
        gsm,
        Rc::new(move |_| {
            flag.set(true);
            Ok(Value::Object(None))
        }),
    )
    .unwrap();

    let wi = make(&mut x.vm, x.world_info, "WI");
    let gi = make(&mut x.vm, x.game_info, "GI");
    let mgr = make(&mut x.vm, x.object, "SkillMgr");
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    let comp = make(&mut x.vm, x.status_comp, "Comp");
    set(&mut x.vm, wi, "Game", Value::Object(Some(gi))).unwrap();
    set(&mut x.vm, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    set(&mut x.vm, comp, "Owner", Value::Object(Some(pawn))).unwrap();

    // 1a. GlobalSkillManager None -> lazy creation refused write-free, GetSkillManager NOT dispatched.
    let before = counters(&x.vm);
    match x.vm.call(x.f_clear_status, Some(comp), vec![Value::Bool(true)]) {
        Err(VmError::NotYet(n)) => assert_eq!(n.missing, Missing::NotRead),
        other => panic!("expected NotRead for lazy GlobalSkillManager, got {other:?}"),
    }
    assert!(!dispatched.get(), "GetSkillManager must not be dispatched during preflight");
    assert_eq!(counters(&x.vm), before, "no writes");

    // 1b. Resident GlobalSkillManager -> commits 7 zeroed OngoingEffectInfo structs and bStatusEffectsCleared=true.
    set(&mut x.vm, gi, "GlobalSkillManager", Value::Object(Some(mgr))).unwrap();
    x.vm.call(x.f_clear_status, Some(comp), vec![Value::Bool(true)]).unwrap();
    assert!(!dispatched.get());
    assert_eq!(get(&mut x.vm, comp, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));
    match get(&mut x.vm, comp, "OngoingEffects").unwrap() {
        Some(Value::Array(items)) => {
            assert_eq!(items.len(), 7);
            for item in items.iter() {
                assert_eq!(item, &x.vm.space.classes.zero_value(&PropKind::Struct(x.ongoing_sid)));
            }
        }
        other => panic!("expected 7 zeroed structs, got {other:?}"),
    }

    // 1c. No WillowPlayerController (Owner None) -> also succeeds.
    let comp2 = make(&mut x.vm, x.status_comp, "Comp2");
    x.vm.call(x.f_clear_status, Some(comp2), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, comp2, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));

    // 1d. Non-empty ActiveEmitters -> NotRead (hub ruling 2026-12-04-13), nothing written.
    let comp3 = make(&mut x.vm, x.status_comp, "Comp3");
    let emitter = make(&mut x.vm, x.object, "EmitterActor");
    set(&mut x.vm, comp3, "ActiveEmitters", Value::array(vec![Value::Object(Some(emitter))])).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp3), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    set(&mut x.vm, comp3, "ActiveEmitters", Value::array(vec![])).unwrap();

    // 1d2. Non-None LastPrimaryStatusEffect with OwnerTarget == None -> clears LastPrimaryStatusEffect cleanly.
    let eff = make(&mut x.vm, x.status_effect_def, "Eff");
    set(&mut x.vm, comp3, "LastPrimaryStatusEffect", Value::Object(Some(eff))).unwrap();
    x.vm.call(x.f_clear_status, Some(comp3), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, comp3, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(None)));
    assert_eq!(get(&mut x.vm, comp3, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));

    // 1e. Mistyped field -> VmError::Script, zero writes, GetSkillManager not dispatched.
    let bad_props = vec![
        decl(&mut x.vm, "ActiveEmitters", PropKind::Array(Box::new(PropKind::Int))),
        decl(&mut x.vm, "ActiveEffectSounds", PropKind::Array(Box::new(PropKind::Int))),
        decl(
            &mut x.vm,
            "ActiveStatusEffects",
            PropKind::Array(Box::new(PropKind::Struct(x.active_effect_sid))),
        ),
        decl(&mut x.vm, "OngoingEffects", PropKind::Int), // mistyped!
        decl(&mut x.vm, "bStatusEffectsCleared", PropKind::Bool),
        decl(&mut x.vm, "LastPrimaryStatusEffect", PropKind::Object { class: x.object }),
    ];
    let bad_cls = def_class(&mut x.vm, "Test.BadStatusComp", x.object, bad_props);
    let bad_comp = make(&mut x.vm, bad_cls, "BadComp");
    let before = counters(&x.vm);
    assert!(matches!(x.vm.call(x.f_clear_status, Some(bad_comp), vec![]), Err(VmError::Script { .. })));
    assert_eq!(counters(&x.vm), before);
    assert!(!dispatched.get());

    // 1f. Unloaded Game on WorldInfo -> NotRead, zero writes/loads.
    let comp4 = make(&mut x.vm, x.status_comp, "Comp4");
    set(&mut x.vm, comp4, "Owner", Value::Object(Some(pawn))).unwrap();
    let lazy_gi = x
        .vm
        .space
        .alloc_stand_in(x.game_info, "LazyGI", Origin::Default { class: x.game_info })
        .unwrap();
    set(&mut x.vm, wi, "Game", Value::Object(Some(lazy_gi))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp4), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §7 item 3: `WillowPlayerController.ClearPostProcessOverlayQueue`
#[test]
fn clear_post_process_overlay_queue_edits_array_and_checks_type() {
    let mut x = fx(ParityMode::Off);
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let item = |tag: i32| Value::structure(x.overlay_sid, vec![Value::Int(tag)]);

    // -1 clears all.
    set(&mut x.vm, wpc, "PostProcessOverlayList", Value::array(vec![item(10), item(20), item(30)])).unwrap();
    x.vm.call(x.f_clear_overlay, Some(wpc), vec![Value::Int(-1)]).unwrap();
    assert_eq!(get(&mut x.vm, wpc, "PostProcessOverlayList").unwrap(), Some(Value::array(vec![])));

    // 1 on 3 entries leaves only former index 1 at index 0.
    set(&mut x.vm, wpc, "PostProcessOverlayList", Value::array(vec![item(10), item(20), item(30)])).unwrap();
    x.vm.call(x.f_clear_overlay, Some(wpc), vec![Value::Int(1)]).unwrap();
    assert_eq!(
        get(&mut x.vm, wpc, "PostProcessOverlayList").unwrap(),
        Some(Value::array(vec![item(20)]))
    );

    // 0 on 3 entries leaves only index 0.
    set(&mut x.vm, wpc, "PostProcessOverlayList", Value::array(vec![item(10), item(20), item(30)])).unwrap();
    x.vm.call(x.f_clear_overlay, Some(wpc), vec![Value::Int(0)]).unwrap();
    assert_eq!(
        get(&mut x.vm, wpc, "PostProcessOverlayList").unwrap(),
        Some(Value::array(vec![item(10)]))
    );

    // Non-struct array -> VmError::Script, nothing written.
    let bad_props = vec![decl(&mut x.vm, "PostProcessOverlayList", PropKind::Array(Box::new(PropKind::Int)))];
    let bad_cls = def_class(&mut x.vm, "Test.BadOverlayWPC", x.object, bad_props);
    let bad_wpc = make(&mut x.vm, bad_cls, "BadWPC");
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_overlay, Some(bad_wpc), vec![Value::Int(-1)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §7 item 4: `PlayCameraAnim` / `StopCameraAnim`
#[test]
fn play_and_stop_camera_anim_noop_when_none_and_refuse_when_active() {
    let mut x = fx(ParityMode::Off);
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let before = counters(&x.vm);
    x.vm.call(x.f_play_cam, Some(wpc), vec![]).unwrap();
    x.vm.call(x.f_stop_cam, Some(wpc), vec![Value::Bool(true)]).unwrap();
    assert_eq!(counters(&x.vm), before);

    let player = make(&mut x.vm, x.object, "CamPlayer");
    set(&mut x.vm, wpc, "CameraAnimPlayer", Value::Object(Some(player))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_play_cam, Some(wpc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        x.vm.call(x.f_stop_cam, Some(wpc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
}

/// §7 item 5: `Controller.IsLocalController` / `PlayerController.IsLocalController`
#[test]
fn is_local_controller_handles_ai_standalone_and_networked_delegation() {
    let mut x = fx(ParityMode::Off);
    // Allow-listed in ow-behavior READ_ONLY_QUERIES.
    assert!(ow_behavior::kernel::run::READ_ONLY_QUERIES.contains(&CONTROLLER_IS_LOCAL));
    assert!(ow_behavior::kernel::run::READ_ONLY_QUERIES.contains(&PLAYER_CONTROLLER_IS_LOCAL));

    // Plain Controller & WillowMind: always true (even without a WorldInfo).
    let c = make(&mut x.vm, x.controller, "Ctrl");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    assert_eq!(x.vm.call(x.f_ctrl_local, Some(c), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(x.vm.call(x.f_ctrl_local, Some(mind), vec![]).unwrap().ret, Value::Bool(true));

    // WillowPlayerController standalone -> true.
    let wi = make(&mut x.vm, x.world_info, "WI");
    set(&mut x.vm, wi, "NetMode", Value::Byte(0)).unwrap(); // NM_Standalone
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    set(&mut x.vm, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    assert_eq!(x.vm.call(x.f_pc_local, Some(wpc), vec![]).unwrap().ret, Value::Bool(true));

    // Also test a genuinely COLD/unloaded package subclass (`WillowGame.ColdPlayerController`, whose own
    // `IsLocalPlayerController` code has never been loaded): networked `IsLocalController` must NOT load its code.
    let cold_base = {
        let (code, store) = x.vm.defs.code_mut();
        let key = code.find_class(store, "WillowGame.ColdPlayerController").unwrap();
        code.define_layout(store, &mut x.vm.space.names, &mut x.vm.space.classes, key)
            .unwrap()
    };
    let o_prop = PropKind::Object { class: x.object };
    let cold_props = vec![
        decl(&mut x.vm, "WorldInfo", o_prop.clone()),
        decl(&mut x.vm, "Player", o_prop),
        decl(&mut x.vm, "bDeleteMe", PropKind::Bool),
    ];
    let cold_sub = def_class(&mut x.vm, "Test.ColdPlayerController", cold_base, cold_props);
    let cold_pc = make(&mut x.vm, cold_sub, "ColdPC");
    set(&mut x.vm, cold_pc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    assert_eq!(
        x.vm.find_loaded_method(cold_sub, "IsLocalPlayerController", None),
        None,
        "ColdPlayerController class code must start unloaded"
    );

    set(&mut x.vm, wi, "NetMode", Value::Byte(3)).unwrap(); // NM_Client
    // Without Actors service -> LayerAbsent, zero writes/loads/class-code loads.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_pc_local, Some(cold_pc), vec![]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.find_loaded_method(cold_sub, "IsLocalPlayerController", None), None);

    // With Actors service: unlisted ColdPC with Player=None -> false; listed -> true; zero class-code loads.
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    let actors_svc = x.vm.add_service(actors).unwrap();
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_pc_local, Some(cold_pc), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.find_loaded_method(cold_sub, "IsLocalPlayerController", None), None);

    // Unlisted ColdPC with non-None Player -> NotPorted, zero writes/loads/class-code loads.
    let player_obj = make(&mut x.vm, x.object, "RemoteConn");
    set(&mut x.vm, cold_pc, "Player", Value::Object(Some(player_obj))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_pc_local, Some(cold_pc), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.find_loaded_method(cold_sub, "IsLocalPlayerController", None), None);

    // Listed local player -> true, zero writes/loads/class-code loads; ColdPlayerController STILL unloaded!
    actors_svc.borrow_mut().add_local_player(cold_pc).unwrap();
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_pc_local, Some(cold_pc), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(
        x.vm.find_loaded_method(cold_sub, "IsLocalPlayerController", None),
        None,
        "networked IsLocalController must never load controller class code"
    );

    // Even when an IsLocalPlayerController override IS loaded and registered on a controller, networked
    // IsLocalController never invokes it.
    let override_called = Rc::new(Cell::new(false));
    let called_flag = Rc::clone(&override_called);
    let ilpc = x.vm.find_function("WillowGame.ColdPlayerController.IsLocalPlayerController").unwrap();
    x.vm.register_native_for(
        ilpc,
        Rc::new(move |_| {
            called_flag.set(true);
            Ok(Value::Bool(false))
        }),
    )
    .unwrap();
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_pc_local, Some(cold_pc), vec![]).unwrap().ret, Value::Bool(true));
    assert_eq!(counters(&x.vm), before);
    assert!(!override_called.get(), "override must never be dispatched");
}

/// §7 item 6: `WillowPawn.StopSounds` and `WillowPlayerPawn.MarkDLEsForUpdate`
#[test]
fn stop_sounds_and_mark_dles_follow_headless_presentation_setting() {
    let mut x = fx(ParityMode::Off);
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    let other = make(&mut x.vm, x.other_component, "Other");
    let ak = make(&mut x.vm, x.ak_component, "Ak");
    let dle = make(&mut x.vm, x.dle_component, "DLE");

    // Empty / non-matching Components -> no-op, no log.
    x.vm.call(x.f_stop_sounds, Some(pawn), vec![]).unwrap();
    x.vm.call(x.f_mark_dles, Some(pawn), vec![]).unwrap();
    set(&mut x.vm, pawn, "Components", Value::array(vec![Value::Object(Some(other))])).unwrap();
    x.vm.call(x.f_stop_sounds, Some(pawn), vec![]).unwrap();
    x.vm.call(x.f_mark_dles, Some(pawn), vec![]).unwrap();
    assert!(x.vm.log.is_empty());

    // Unloaded component entry -> NotRead, zero loads.
    let lazy = x
        .vm
        .space
        .alloc_stand_in(x.ak_component, "LazyComp", Origin::Default { class: x.ak_component })
        .unwrap();
    set(&mut x.vm, pawn, "Components", Value::array(vec![Value::Object(Some(lazy))])).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_stop_sounds, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        x.vm.call(x.f_mark_dles, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // Matching components with headless presentation OFF -> NotPorted.
    set(
        &mut x.vm,
        pawn,
        "Components",
        Value::array(vec![Value::Object(Some(ak)), Value::Object(Some(dle))]),
    )
    .unwrap();
    assert!(matches!(
        x.vm.call(x.f_stop_sounds, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(x.f_mark_dles, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));

    // Headless presentation ON -> logged no-op.
    enable_headless_presentation(&mut x.vm).unwrap();
    assert!(matches!(enable_headless_presentation(&mut x.vm), Err(VmError::Registration { .. })));
    x.vm.call(x.f_stop_sounds, Some(pawn), vec![]).unwrap();
    x.vm.call(x.f_mark_dles, Some(pawn), vec![]).unwrap();
    assert!(x.vm.log.iter().any(|l| l == STOP_SOUNDS_HEADLESS_LINE));
    assert!(x.vm.log.iter().any(|l| l == MARK_DLES_HEADLESS_LINE));

    // Reference refuses enabling headless presentation and binds nothing.
    let mut r = fx(ParityMode::Reference);
    assert!(matches!(enable_headless_presentation(&mut r.vm), Err(VmError::Registration { .. })));
    assert!(!r.vm.is_bound(r.f_stop_sounds));
    assert!(!r.vm.is_bound(r.f_mark_dles));
}

/// §7 item 7: `Actor.SetCollision`
#[test]
fn set_collision_handles_noop_block_toggle_event_and_collide_actors_refusal() {
    let mut x = fx(ParityMode::Off);
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    set(&mut x.vm, pawn, "bCollideActors", Value::Bool(true)).unwrap();
    set(&mut x.vm, pawn, "bBlockActors", Value::Bool(true)).unwrap();
    set(&mut x.vm, pawn, "bIgnoreEncroachers", Value::Bool(false)).unwrap();

    // Hook CollisionChanged to verify when it runs.
    let changed_calls = Rc::new(Cell::new(0u32));
    let calls_flag = Rc::clone(&changed_calls);
    let f_cc = x.vm.find_function("Engine.Actor.CollisionChanged").unwrap();
    x.vm.register_native_for(
        f_cc,
        Rc::new(move |_| {
            calls_flag.set(calls_flag.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();

    // No flag change (and omitted args) -> no-op, no event, bNetDirty still false.
    let before = counters(&x.vm);
    x.vm.call(x.f_set_collision, Some(pawn), vec![Value::Bool(true), Value::Bool(true), Value::Bool(false)])
        .unwrap();
    x.vm.call(x.f_set_collision, Some(pawn), vec![]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(changed_calls.get(), 0);
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(false)));

    // bBlockActors toggled with bCollideActors unchanged -> writes bBlockActors, raises CollisionChanged, sets bNetDirty.
    x.vm.call(
        x.f_set_collision,
        Some(pawn),
        vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)],
    )
    .unwrap();
    assert_eq!(get(&mut x.vm, pawn, "bBlockActors").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, pawn, "bIgnoreEncroachers").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(true)));
    assert_eq!(changed_calls.get(), 1);

    // bCollideActors changed -> NotRead, nothing written.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_collision, Some(pawn), vec![Value::Bool(false), Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(changed_calls.get(), 1);

    // Failing CollisionChanged preserves typed stop kind and attaches partial-writes evidence mark.
    let mut x2 = fx(ParityMode::Off);
    let p2 = make(&mut x2.vm, x2.willow_player_pawn, "PawnFail");
    set(&mut x2.vm, p2, "bCollideActors", Value::Bool(true)).unwrap();
    set(&mut x2.vm, p2, "bBlockActors", Value::Bool(true)).unwrap();
    set(&mut x2.vm, p2, "bIgnoreEncroachers", Value::Bool(false)).unwrap();
    let f_cc2 = x2.vm.find_function("Engine.Actor.CollisionChanged").unwrap();
    x2.vm
        .register_native_for(
            f_cc2,
            Rc::new(|_| Err(NotYet::not_read("CollisionChanged body stop", RECORD).into())),
        )
        .unwrap();
    match x2.vm.call(
        x2.f_set_collision,
        Some(p2),
        vec![Value::Bool(true), Value::Bool(false), Value::Bool(true)],
    ) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.contains(ow_world::actors::PARTIAL_WRITES),
                "expected partial-writes mark, got: {}",
                n.what
            );
        }
        other => panic!("expected NotRead with partial-writes mark, got {other:?}"),
    }
    assert_eq!(get(&mut x2.vm, p2, "bBlockActors").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x2.vm, p2, "bIgnoreEncroachers").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x2.vm, p2, "bNetDirty").unwrap(), Some(Value::Bool(false)));
}

/// §7 item 8: `Controller.IsUsingVehicleEx`
#[test]
fn is_using_vehicle_ex_checks_out_false_flag_and_driven_vehicle() {
    let mut x = fx(ParityMode::Off);
    let ctrl = make(&mut x.vm, x.willow_player_controller, "WPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Maya");
    let stale = make(&mut x.vm, x.vehicle, "StaleVeh");
    set(&mut x.vm, ctrl, "Pawn", Value::Object(Some(pawn))).unwrap();

    // bCheckDrivenVehicle == false: sets out Vehicle to None and returns false WITHOUT reading DrivenVehicle!
    set(&mut x.vm, pawn, "DrivenVehicle", Value::Object(Some(stale))).unwrap();
    let r = x
        .vm
        .call(x.f_is_using_veh, Some(ctrl), vec![Value::Bool(false), Value::Object(Some(stale))])
        .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs.get(1), Some(&Value::Object(None)));

    // bCheckDrivenVehicle == true with DrivenVehicle non-None -> NotRead, no out write.
    assert!(matches!(
        x.vm.call(x.f_is_using_veh, Some(ctrl), vec![Value::Bool(true), Value::Object(Some(stale))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // bCheckDrivenVehicle == true with DrivenVehicle None -> sets out Vehicle to None and returns false.
    set(&mut x.vm, pawn, "DrivenVehicle", Value::Object(None)).unwrap();
    let r = x
        .vm
        .call(x.f_is_using_veh, Some(ctrl), vec![Value::Bool(true), Value::Object(Some(stale))])
        .unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs.get(1), Some(&Value::Object(None)));

    // Vehicle subclass pawn -> NotRead.
    set(&mut x.vm, ctrl, "Pawn", Value::Object(Some(stale))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_is_using_veh, Some(ctrl), vec![Value::Bool(false), Value::Object(None)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // Omitted or explicit None bCheckDrivenVehicle -> VmError::Script, zero writes.
    set(&mut x.vm, ctrl, "Pawn", Value::Object(None)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_is_using_veh, Some(ctrl), vec![]),
        Err(VmError::Script { .. })
    ));
    assert!(matches!(
        x.vm.call(x.f_is_using_veh, Some(ctrl), vec![Value::None, Value::Object(None)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);

    // Non-out parameter failing declaration / check_out -> VmError::Script, nothing written.
    let bad_fn = def_native(
        &mut x.vm,
        "Test.BadCtrl.IsUsingVehicleEx",
        x.controller,
        &[
            ("bCheckDrivenVehicle", PropKind::Bool, 0),
            ("Vehicle", PropKind::Object { class: x.object }, 0), // NOT out!
        ],
        Some(PropKind::Bool),
    );
    x.vm.register_native_for(bad_fn, Rc::new(is_using_vehicle_ex)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(bad_fn, Some(ctrl), vec![Value::Bool(true), Value::Object(None)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);

    // Non-object out parameter declaration -> VmError::Script, nothing written.
    let bad_kind_fn = def_native(
        &mut x.vm,
        "Test.BadKindCtrl.IsUsingVehicleEx",
        x.controller,
        &[
            ("bCheckDrivenVehicle", PropKind::Bool, 0),
            ("Vehicle", PropKind::Int, PropertyDecl::OUT),
        ],
        Some(PropKind::Bool),
    );
    x.vm.register_native_for(bad_kind_fn, Rc::new(is_using_vehicle_ex)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(bad_kind_fn, Some(ctrl), vec![Value::Bool(true), Value::Int(0)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);

    // Fixed-array out parameter declaration (array_dim != 1) -> VmError::Script, nothing written.
    let p_check = PropertyDecl::new(x.vm.space.names.intern("bCheckDrivenVehicle"), PropKind::Bool);
    let p_veh_arr = PropertyDecl::new(
        x.vm.space.names.intern("Vehicle"),
        PropKind::Object { class: x.object },
    )
    .with_flags(PropertyDecl::OUT)
    .with_array_dim(2);
    let bad_arr_decl = FunctionDecl::native(
        ObjectPath::parse("Test.BadArrCtrl.IsUsingVehicleEx").unwrap(),
        "Test.BadArrCtrl.IsUsingVehicleEx",
    )
    .with_owner(x.controller)
    .with_params(vec![p_check, p_veh_arr])
    .with_result(PropertyDecl::new(x.vm.space.names.intern("ReturnValue"), PropKind::Bool));
    let bad_arr_fn = x.vm.declare_function(bad_arr_decl).unwrap();
    x.vm.register_native_for(bad_arr_fn, Rc::new(is_using_vehicle_ex)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(bad_arr_fn, Some(ctrl), vec![Value::Bool(true), Value::Object(None)]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §7 item 9: `Pawn.TermRagdoll`
#[test]
fn term_ragdoll_returns_false_without_active_mesh_and_refuses_when_matching_collision() {
    let mut x = fx(ParityMode::Off);
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    let mesh = make(&mut x.vm, x.other_component, "Mesh");
    let cyl = make(&mut x.vm, x.other_component, "Cyl");

    // Mesh None -> false, zero writes.
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_term_ragdoll, Some(pawn), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&x.vm), before);

    // Mesh != CollisionComponent -> false, zero writes.
    set(&mut x.vm, pawn, "Mesh", Value::Object(Some(mesh))).unwrap();
    set(&mut x.vm, pawn, "CollisionComponent", Value::Object(Some(cyl))).unwrap();
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_term_ragdoll, Some(pawn), vec![]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&x.vm), before);

    // Mesh == CollisionComponent -> NotRead.
    set(&mut x.vm, pawn, "CollisionComponent", Value::Object(Some(mesh))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_term_ragdoll, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // bDeleteMe true -> false even if Mesh == CollisionComponent.
    set(&mut x.vm, pawn, "bDeleteMe", Value::Bool(true)).unwrap();
    assert_eq!(x.vm.call(x.f_term_ragdoll, Some(pawn), vec![]).unwrap().ret, Value::Bool(false));
}

/// §7 item 10: `Actor.SetLocation`, `WillowPlayerController.NoFailSetPawnLocation`, `Actor.SetRotation`
#[test]
fn set_location_no_fail_location_and_set_rotation_respect_teleport_and_geometry_rules() {
    let mut x = fx(ParityMode::Off);
    let wi = make(&mut x.vm, x.world_info, "WI");
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    actors.begin_play();
    x.vm.add_service(actors).unwrap();

    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    set(&mut x.vm, wpc, "bMovable", Value::Bool(true)).unwrap();
    set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();

    // 10a. Static / immovable after play began -> false, zero writes.
    set(&mut x.vm, pawn, "bStatic", Value::Bool(true)).unwrap();
    let target_loc = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
    let target_rot = rot_val(x.rotator_sid, 0, 16384, 0);
    let before = counters(&x.vm);
    assert_eq!(
        x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), target_loc.clone()])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(x.vm.call(x.f_set_rot, Some(pawn), vec![target_rot.clone()]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&x.vm), before);
    set(&mut x.vm, pawn, "bStatic", Value::Bool(false)).unwrap();

    // 10b. SetRotation with identical rotation -> true, zero writes.
    let zero_rot = rot_val(x.rotator_sid, 0, 0, 0);
    let before = counters(&x.vm);
    assert_eq!(x.vm.call(x.f_set_rot, Some(wpc), vec![zero_rot]).unwrap().ret, Value::Bool(true));
    assert_eq!(counters(&x.vm), before);

    // 10c. SetRotation on !bCollideActors controller -> writes Rotation, returns true, no headless log.
    assert_eq!(x.vm.call(x.f_set_rot, Some(wpc), vec![target_rot.clone()]).unwrap().ret, Value::Bool(true));
    assert_eq!(get(&mut x.vm, wpc, "Rotation").unwrap(), Some(target_rot.clone()));
    assert!(x.vm.log.is_empty());

    // 10d. NoFailSetPawnLocation on !bCollideActors unbased empty-Attached pawn -> writes bJustTeleported + Location.
    assert_eq!(
        x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), target_loc.clone()])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(target_loc.clone()));

    // 10e. bCollideActors true with headless teleport OFF -> NotRead on both NoFailSetPawnLocation and SetRotation.
    set(&mut x.vm, pawn, "bCollideActors", Value::Bool(true)).unwrap();
    set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(true)).unwrap();
    let loc2 = vec_val(x.vector_sid, 40.0, 50.0, 60.0);
    let rot2 = rot_val(x.rotator_sid, 100, 200, 300);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), loc2.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        x.vm.call(x.f_set_rot, Some(pawn), vec![rot2.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 10f. Headless teleport ON + NoLevel (holds_no_geometry == true) -> NoFailSetPawnLocation, SetRotation,
    // and Actor.SetLocation (when Base==None, Attached empty, Touching empty) all commit and log (hub ruling 2026-12-04-09).
    install_collision(&mut x.vm, Rc::new(NoLevel)).unwrap();
    enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
    assert_eq!(
        x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), loc2.clone()])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(loc2.clone()));
    assert!(x.vm.log.iter().any(|l| l == NO_FAIL_TELEPORT_HEADLESS_LINE));
    assert_eq!(x.vm.call(x.f_set_rot, Some(pawn), vec![rot2.clone()]).unwrap().ret, Value::Bool(true));
    assert_eq!(get(&mut x.vm, pawn, "Rotation").unwrap(), Some(rot2.clone()));
    assert!(x.vm.log.iter().any(|l| l == SET_ROTATION_HEADLESS_LINE));
    let loc3 = vec_val(x.vector_sid, 70.0, 80.0, 90.0);
    assert_eq!(x.vm.call(x.f_set_loc, Some(pawn), vec![loc3.clone()]).unwrap().ret, Value::Bool(true));
    assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(loc3.clone()));
    assert!(x.vm.log.iter().any(|l| l == SET_LOCATION_HEADLESS_LINE));

    // Non-empty Touching refuses Actor.SetLocation with NotRead even when HeadlessNoGeometryTeleport is ON!
    let other = make(&mut x.vm, x.willow_player_pawn, "Other");
    set(&mut x.vm, pawn, "Touching", Value::array(vec![Value::Object(Some(other))])).unwrap();
    let loc4 = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_loc, Some(pawn), vec![loc4]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 10g. Headless teleport ON + collision service WITH geometry -> BOTH NoFailSetPawnLocation and SetRotation refuse!
    let mut g = fx(ParityMode::Off);
    install_collision(&mut g.vm, Rc::new(WithGeometry)).unwrap();
    enable_headless_no_geometry_teleport(&mut g.vm).unwrap();
    let gwpc = make(&mut g.vm, g.willow_player_controller, "WPC");
    let gpawn = make(&mut g.vm, g.willow_player_pawn, "Pawn");
    set(&mut g.vm, gpawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut g.vm, gpawn, "bCollideActors", Value::Bool(true)).unwrap();
    let gloc = vec_val(g.vector_sid, 1.0, 2.0, 3.0);
    let grot = rot_val(g.rotator_sid, 1, 2, 3);
    let before = counters(&g.vm);
    assert!(matches!(
        g.vm.call(g.f_no_fail_loc, Some(gwpc), vec![Value::Object(Some(gpawn)), gloc]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        g.vm.call(g.f_set_rot, Some(gpawn), vec![grot]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&g.vm), before);

    // 10h. Non-empty Attached array containing only None entries -> NotRead, zero writes on SetLocation,
    // NoFailSetPawnLocation, and SetRotation.
    let mut a = fx(ParityMode::Off);
    let awpc = make(&mut a.vm, a.willow_player_controller, "AWPC");
    let apawn = make(&mut a.vm, a.willow_player_pawn, "APawn");
    set(&mut a.vm, apawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut a.vm, apawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();
    set(&mut a.vm, apawn, "Attached", Value::array(vec![Value::Object(None)])).unwrap();
    let aloc = vec_val(a.vector_sid, 9.0, 8.0, 7.0);
    let arot = rot_val(a.rotator_sid, 11, 22, 33);
    let before = counters(&a.vm);
    assert!(matches!(
        a.vm.call(a.f_set_loc, Some(apawn), vec![aloc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        a.vm.call(a.f_no_fail_loc, Some(awpc), vec![Value::Object(Some(apawn)), aloc]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        a.vm.call(a.f_set_rot, Some(apawn), vec![arot]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&a.vm), before);

    // Reference refuses enabling headless teleport and binds none of the three.
    let mut r = fx(ParityMode::Reference);
    assert!(matches!(enable_headless_no_geometry_teleport(&mut r.vm), Err(VmError::Registration { .. })));
    assert!(!r.vm.is_bound(r.f_set_loc));
    assert!(!r.vm.is_bound(r.f_no_fail_loc));
    assert!(!r.vm.is_bound(r.f_set_rot));
}

/// §7 item 12: `WillowPawn.RefreshPawnGearLikenessComponents`
#[test]
fn refresh_pawn_gear_likeness_zeroes_empty_counters_and_refuses_active_slots_or_mesh() {
    let mut x = fx(ParityMode::Off);
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    set(&mut x.vm, pawn, "HolsteredWeaponSlotUsed", Value::Byte(2)).unwrap();
    set(&mut x.vm, pawn, "CurrentNumOfHolsteredWeaponSlots", Value::Byte(3)).unwrap();

    // Empty inventory, mesh, and slots -> zeroes both byte counters.
    x.vm.call(x.f_refresh_gear, Some(pawn), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, pawn, "HolsteredWeaponSlotUsed").unwrap(), Some(Value::Byte(0)));
    assert_eq!(get(&mut x.vm, pawn, "CurrentNumOfHolsteredWeaponSlots").unwrap(), Some(Value::Byte(0)));

    // Non-None Mesh -> NotRead, counters untouched.
    set(&mut x.vm, pawn, "HolsteredWeaponSlotUsed", Value::Byte(1)).unwrap();
    let mesh = make(&mut x.vm, x.other_component, "Mesh");
    set(&mut x.vm, pawn, "Mesh", Value::Object(Some(mesh))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, pawn, "HolsteredWeaponSlotUsed").unwrap(), Some(Value::Byte(1)));

    // Active holstered display slot -> NotRead, counters untouched.
    set(&mut x.vm, pawn, "Mesh", Value::Object(None)).unwrap();
    let p_disp = x.vm.space.prop(x.willow_player_pawn, "HolsteredWeaponDisplaySlots").unwrap();
    let active_slot = Value::structure(x.holster_sid, vec![Value::Object(None), Value::Byte(1)]);
    x.vm.space.write(pawn, PropAddr::element(p_disp, 1), active_slot).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // Malformed scalar HolsteredWeaponSlots / HolsteredWeaponDisplaySlots (array_dim != 3) -> VmError::Script, zero writes.
    let o = PropKind::Object { class: x.object };
    let bad_slots_props = vec![
        decl(&mut x.vm, "InvManager", o.clone()),
        decl(&mut x.vm, "Mesh", o.clone()),
        decl(&mut x.vm, "HolsteredWeaponSlotUsed", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "CurrentNumOfHolsteredWeaponSlots", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "HolsteredWeaponSlots", PropKind::Struct(x.holster_sid)), // scalar (array_dim == 1)!
        decl_arr(&mut x.vm, "HolsteredWeaponDisplaySlots", PropKind::Struct(x.holster_sid), 3),
    ];
    let bad_slots_cls = def_class(&mut x.vm, "Test.BadHolsterSlotsPawn", x.object, bad_slots_props);
    let bad_slots_pawn = make(&mut x.vm, bad_slots_cls, "BadSlotsPawn");
    set(&mut x.vm, bad_slots_pawn, "HolsteredWeaponSlotUsed", Value::Byte(2)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(bad_slots_pawn), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);

    let bad_disp_props = vec![
        decl(&mut x.vm, "InvManager", o.clone()),
        decl(&mut x.vm, "Mesh", o),
        decl(&mut x.vm, "HolsteredWeaponSlotUsed", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "CurrentNumOfHolsteredWeaponSlots", PropKind::Byte { enum_: None }),
        decl_arr(&mut x.vm, "HolsteredWeaponSlots", PropKind::Struct(x.holster_sid), 3),
        decl(&mut x.vm, "HolsteredWeaponDisplaySlots", PropKind::Struct(x.holster_sid)), // scalar (array_dim == 1)!
    ];
    let bad_disp_cls = def_class(&mut x.vm, "Test.BadHolsterDispPawn", x.object, bad_disp_props);
    let bad_disp_pawn = make(&mut x.vm, bad_disp_cls, "BadDispPawn");
    set(&mut x.vm, bad_disp_pawn, "HolsteredWeaponSlotUsed", Value::Byte(2)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(bad_disp_pawn), vec![]),
        Err(VmError::Script { .. })
    ));
    assert_eq!(counters(&x.vm), before);
}

/// §7 item 13: `Actor.SetHidden`
#[test]
fn set_hidden_handles_noop_empty_components_and_headless_presentation_setting() {
    let mut x = fx(ParityMode::Off);
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");

    // Unchanged -> no-op, zero writes.
    let before = counters(&x.vm);
    x.vm.call(x.f_set_hidden, Some(pawn), vec![Value::Bool(false)]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(false)));

    // Changed with empty Components -> writes bHidden and bNetDirty, no log.
    x.vm.call(x.f_set_hidden, Some(pawn), vec![Value::Bool(true)]).unwrap();
    assert_eq!(get(&mut x.vm, pawn, "bHidden").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(true)));
    assert!(x.vm.log.is_empty());

    // Changed with non-empty Components and headless presentation OFF -> NotPorted BEFORE any write.
    let comp = make(&mut x.vm, x.other_component, "Comp");
    set(&mut x.vm, pawn, "bNetDirty", Value::Bool(false)).unwrap();
    set(&mut x.vm, pawn, "Components", Value::array(vec![Value::Object(Some(comp))])).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_hidden, Some(pawn), vec![Value::Bool(false)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, pawn, "bHidden").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(false)));

    // Headless presentation ON -> commits BOTH bHidden and bNetDirty and logs harness input.
    enable_headless_presentation(&mut x.vm).unwrap();
    x.vm.call(x.f_set_hidden, Some(pawn), vec![Value::Bool(false)]).unwrap();
    assert_eq!(get(&mut x.vm, pawn, "bHidden").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(true)));
    assert!(x.vm.log.iter().any(|l| l == SET_HIDDEN_HEADLESS_LINE));

    // Reference unchanged.
    let r = fx(ParityMode::Reference);
    assert!(!r.vm.is_bound(r.f_set_hidden));
}

/// #831 §3 (`Actor.SetLocation`, finalized `a103e7e8c`): unified `NotRead` for both `None` and `Some(NoLevel)` when
/// headless teleport is off (non-colliding -> `SetZone`, colliding/touch-only -> `FindTouchingActors` + `SetZone`),
/// headless no-geometry commit + log on both `None` and `Some(NoLevel)`, blocked `FindSpot` -> `false` (0 writes),
/// held-geometry `FindSpot` pass -> write-free `NotRead` (`SetZone` / `FindTouchingActors`), and Reference unchanged.
#[test]
fn set_location_covers_non_colliding_blocked_find_spot_and_held_geometry_boundaries() {
    // 1. No level geometry (BOTH collision_model == None and Some(NoLevel)) with HeadlessNoGeometryTeleport OFF:
    //    - !bCollideActors -> unified NotRead ("SetZone"), 0 writes
    //    - bCollideActors (including touch-only bNoEncroachCheck=true) -> unified NotRead ("FindTouchingActors"), 0 writes.
    for with_no_level in [false, true] {
        let mut x = fx(ParityMode::Off);
        if with_no_level {
            install_collision(&mut x.vm, Rc::new(NoLevel)).unwrap();
        }
        let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
        set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
        let loc1 = vec_val(x.vector_sid, 11.0, 22.0, 33.0);
        let before = counters(&x.vm);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(pawn), vec![loc1.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("SetZone (physics zone update)")
        ));
        assert_eq!(counters(&x.vm), before);

        // Touch-only actor (bCollideActors=true, bNoEncroachCheck=true, bCollideWorld=false).
        set(&mut x.vm, pawn, "bCollideActors", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();
        let before = counters(&x.vm);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(pawn), vec![loc1.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("FindTouchingActors overlap query and SetZone")
        ));
        assert_eq!(counters(&x.vm), before);

        // Colliding actor (bCollideWorld=true, bCollideActors=true, bNoEncroachCheck=false) -> same NotRead (not LayerAbsent).
        set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bNoEncroachCheck", Value::Bool(false)).unwrap();
        let before = counters(&x.vm);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(pawn), vec![loc1.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("FindTouchingActors overlap query and SetZone")
        ));
        assert_eq!(counters(&x.vm), before);

        // HeadlessNoGeometryTeleport ON -> commits Location + bJustTeleported and logs SET_LOCATION_HEADLESS_LINE.
        enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
        assert_eq!(x.vm.call(x.f_set_loc, Some(pawn), vec![loc1.clone()]).unwrap().ret, Value::Bool(true));
        assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(loc1));
        assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
        assert!(x.vm.log.iter().any(|l| l == SET_LOCATION_HEADLESS_LINE));
    }

    // 2. Blocked world geometry -> FindSpot fails, returns false with 0 writes even when HeadlessNoGeometryTeleport ON!
    let mut b = fx(ParityMode::Off);
    b.vm.add_service(Actors::new(b.actor)).unwrap();
    install_collision(&mut b.vm, Rc::new(BlockedGeometry)).unwrap();
    enable_headless_no_geometry_teleport(&mut b.vm).unwrap();
    let bpawn = make(&mut b.vm, b.willow_player_pawn, "BPawn");
    let cyl = make(&mut b.vm, b.cylinder_component, "Cyl");
    set(&mut b.vm, cyl, "CollisionRadius", Value::Float(34.0)).unwrap();
    set(&mut b.vm, cyl, "CollisionHeight", Value::Float(78.0)).unwrap();
    set(&mut b.vm, bpawn, "CollisionComponent", Value::Object(Some(cyl))).unwrap();
    set(&mut b.vm, bpawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut b.vm, bpawn, "bCollideWorld", Value::Bool(true)).unwrap();
    set(&mut b.vm, bpawn, "bCollideActors", Value::Bool(true)).unwrap();
    let bloc = vec_val(b.vector_sid, 100.0, 200.0, 300.0);
    let before = counters(&b.vm);
    assert_eq!(b.vm.call(b.f_set_loc, Some(bpawn), vec![bloc]).unwrap().ret, Value::Bool(false));
    assert_eq!(counters(&b.vm), before);

    // 3. Held clear geometry (WithGeometry, holds_no_geometry == false): HeadlessNoGeometryTeleport never applies!
    //    - bCollideActors=true (colliding or touch-only) -> NotRead(FindTouchingActors), 0 writes
    //    - world-only (bCollideWorld=true, bCollideActors=false) passing FindSpot -> NotRead(SetZone), 0 writes
    //    - non-colliding (!bCollideWorld, !bCollideActors) -> NotRead(SetZone), 0 writes.
    let mut c = fx(ParityMode::Off);
    c.vm.add_service(Actors::new(c.actor)).unwrap();
    install_collision(&mut c.vm, Rc::new(WithGeometry)).unwrap();
    enable_headless_no_geometry_teleport(&mut c.vm).unwrap();
    let cpawn = make(&mut c.vm, c.willow_player_pawn, "CPawn");
    let ccyl = make(&mut c.vm, c.cylinder_component, "CCyl");
    set(&mut c.vm, ccyl, "CollisionRadius", Value::Float(34.0)).unwrap();
    set(&mut c.vm, ccyl, "CollisionHeight", Value::Float(78.0)).unwrap();
    set(&mut c.vm, cpawn, "CollisionComponent", Value::Object(Some(ccyl))).unwrap();
    set(&mut c.vm, cpawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut c.vm, cpawn, "bCollideWorld", Value::Bool(true)).unwrap();
    set(&mut c.vm, cpawn, "bCollideActors", Value::Bool(true)).unwrap();
    let cloc = vec_val(c.vector_sid, 5.0, 6.0, 7.0);
    let before = counters(&c.vm);
    assert!(matches!(
        c.vm.call(c.f_set_loc, Some(cpawn), vec![cloc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("FindTouchingActors overlap query and SetZone")
    ));
    assert_eq!(counters(&c.vm), before);

    set(&mut c.vm, cpawn, "bCollideActors", Value::Bool(false)).unwrap();
    let before = counters(&c.vm);
    assert!(matches!(
        c.vm.call(c.f_set_loc, Some(cpawn), vec![cloc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("SetZone (physics zone update)")
    ));
    assert_eq!(counters(&c.vm), before);

    set(&mut c.vm, cpawn, "bCollideWorld", Value::Bool(false)).unwrap();
    let before = counters(&c.vm);
    assert!(matches!(
        c.vm.call(c.f_set_loc, Some(cpawn), vec![cloc]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("SetZone (physics zone update)")
    ));
    assert_eq!(counters(&c.vm), before);

    // 4. Reference unchanged.
    let r = fx(ParityMode::Reference);
    assert!(!r.vm.is_bound(r.f_set_loc));
}

/// #831 §5 (`WillowPlayerController.PlayUIAkEvent` & `WillowPlayerPawn.PlayUIAkEvent`) + hub ruling `2026-12-04-09`.
#[test]
fn play_ui_ak_event_handles_none_unloaded_event_headless_presentation_and_reference() {
    let mut x = fx(ParityMode::Off);
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    // Unloaded stand-in AkEvent proves PlayUIAkEvent NEVER loads the AkEvent asset.
    let unloaded_ev = x
        .vm
        .space
        .alloc_stand_in(x.ak_event_cls, "UnloadedAkEvent", Origin::Default { class: x.ak_event_cls })
        .unwrap();

    // 1. Controller PlayUIAkEvent is left unbound by bleed_natives (owned by l13_injured_tail::ControllerHelperRoutes
    // on origin/main for zero native shadows).
    assert!(!x.vm.is_bound(x.f_play_ui_pc));
    assert!(x.vm.native_shadows().is_empty());

    // 2. Pawn PlayUIAkEvent(None), Controller == None, Controller == WillowMind -> no-op even with HeadlessPresentation OFF.
    x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(None)]).unwrap();
    x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(unloaded_ev))]).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(mind))).unwrap();
    let before = counters(&x.vm);
    x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(unloaded_ev))]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert!(x.vm.log.is_empty());

    // 3. Pawn with unloaded Controller -> typed NotRead.
    let unloaded_ctrl = x
        .vm
        .space
        .alloc_stand_in(
            x.willow_player_controller,
            "LazyWPC",
            Origin::Default { class: x.willow_player_controller },
        )
        .unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(unloaded_ctrl))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(unloaded_ev))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));

    // 4. Pawn with resident WPC + HeadlessPresentation OFF -> NotPorted.
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(unloaded_ev))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));

    // 5. HeadlessPresentation ON -> Pawn logs PLAY_UI_AK_EVENT_HEADLESS_LINE with 0 loads & 0 writes.
    enable_headless_presentation(&mut x.vm).unwrap();
    let before = counters(&x.vm);
    let log_before = x.vm.log.len();
    x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(unloaded_ev))]).unwrap();
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.log.len(), log_before + 1);
    assert_eq!(x.vm.log[log_before], PLAY_UI_AK_EVENT_HEADLESS_LINE);

    // 6. Mistyped argument -> VmError::Script.
    assert!(matches!(
        x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Int(7)]),
        Err(VmError::Script { .. })
    ));

    // 7. Reference unchanged.
    let r = fx(ParityMode::Reference);
    assert!(!r.vm.is_bound(r.f_play_ui_pc));
    assert!(!r.vm.is_bound(r.f_play_ui_pawn));
}

/// #835 §2 + hub ruling `2026-12-04-13`: non-empty `StatusEffectsComponent.ClearAllStatusEffects` covering
/// `ActiveEffectSounds` (headless presentation), `ActiveStatusEffects` (`OnDurationEnd`, deduplicated
/// `NotifySkillEvent(41)`, `ClearDenStats`), `ActiveEmitters` (`NotRead`), and `OwnerTarget.ReactToPrimaryStatusEffect`.
#[test]
fn clear_all_status_effects_nonempty_sounds_behaviors_skill_events_den_stats_and_react_target() {
    use ow_vm::api::NativePack;
    let mut x = fx(ParityMode::Off);
    ow_behavior::kernel::natives::Pack.register(&mut x.vm).unwrap();

    // Bind `WillowGame.Behavior_StatusEnd.ApplyBehavior` spy to record the context `SelfObject` passed by
    // `BehaviorBase.RunBehaviors` (`run_behaviors_counted`).
    let beh_contexts: Rc<RefCell<Vec<Option<ObjRef>>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let ctx_log = Rc::clone(&beh_contexts);
        let f_ab = x
            .vm
            .find_method(x.behavior_cls, "ApplyBehavior", None)
            .unwrap()
            .expect("Behavior_StatusEnd.ApplyBehavior");
        x.vm.register_native_for(
            f_ab,
            Rc::new(move |c| {
                let ctx = match c.arg(0)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                ctx_log.borrow_mut().push(ctx);
                Ok(Value::None)
            }),
        )
        .unwrap();
    }

    // Bind `SkillEffectManager.NotifySkillEvent` spy to record exact arguments.
    let skill_events: Rc<RefCell<Vec<(u8, Option<ObjRef>, Option<ObjRef>, Option<ObjRef>)>>> =
        Rc::new(RefCell::new(Vec::new()));
    {
        let log = Rc::clone(&skill_events);
        let f_nse = x.vm.find_function("WillowGame.SkillEffectManager.NotifySkillEvent").unwrap();
        x.vm.register_native_for(
            f_nse,
            Rc::new(move |c| {
                let ev_type = match c.arg(0)? {
                    Value::Byte(b) => *b,
                    _ => panic!("expected byte EventType"),
                };
                let instigator = match c.arg(1)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                let recipient = match c.arg(2)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                let ctx = match c.arg(5)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                log.borrow_mut().push((ev_type, instigator, recipient, ctx));
                Ok(Value::None)
            }),
        )
        .unwrap();
    }

    // Bind `TestReactTarget.ReactToPrimaryStatusEffect` and `TestReactStopTarget.ReactToPrimaryStatusEffect`.
    let react_calls: Rc<RefCell<Vec<(ObjRef, Option<ObjRef>)>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let calls = Rc::clone(&react_calls);
        let f_rt = x.vm.find_function("WillowGame.TestReactTarget.ReactToPrimaryStatusEffect").unwrap();
        x.vm.register_native_for(
            f_rt,
            Rc::new(move |c| {
                let me = c.this.unwrap();
                let arg = match c.arg(0)? {
                    Value::Object(o) => *o,
                    _ => None,
                };
                calls.borrow_mut().push((me, arg));
                Ok(Value::None)
            }),
        )
        .unwrap();
        let f_rst = x
            .vm
            .find_function("WillowGame.TestReactStopTarget.ReactToPrimaryStatusEffect")
            .unwrap();
        x.vm.register_native_for(
            f_rst,
            Rc::new(|_| Err(NotYet::not_ported("synthetic react stop", RECORD_STATUS_CLEAR).into())),
        )
        .unwrap();
    }

    let wi = make(&mut x.vm, x.world_info, "WI");
    let gi = make(&mut x.vm, x.game_info, "GI");
    let mgr = make(&mut x.vm, x.skill_mgr, "SkillMgr");
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Maya");
    let comp = make(&mut x.vm, x.status_comp, "Comp");
    let sound_obj = make(&mut x.vm, x.object, "LoopSound");
    let beh_end = make(&mut x.vm, x.behavior_cls, "BehEnd");
    let fire1 = make(&mut x.vm, x.status_effect_def, "Fire1");
    let fire2 = make(&mut x.vm, x.status_effect_def, "Fire2");
    let shock = make(&mut x.vm, x.status_effect_def, "Shock");
    let react = make(&mut x.vm, x.react_target, "React");

    set(&mut x.vm, wi, "Game", Value::Object(Some(gi))).unwrap();
    set(&mut x.vm, gi, "GlobalSkillManager", Value::Object(Some(mgr))).unwrap();
    set(&mut x.vm, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    set(&mut x.vm, comp, "Owner", Value::Object(Some(pawn))).unwrap();
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(Some(react))).unwrap();

    set(&mut x.vm, fire1, "StatusEffectType", Value::Byte(1)).unwrap();
    set(&mut x.vm, fire1, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh_end))])).unwrap();
    set(&mut x.vm, fire2, "StatusEffectType", Value::Byte(1)).unwrap();
    set(&mut x.vm, shock, "StatusEffectType", Value::Byte(3)).unwrap();

    let mk_active = |def: ObjRef| Value::structure(x.active_effect_sid, vec![Value::Object(Some(def))]);
    set(
        &mut x.vm,
        comp,
        "ActiveStatusEffects",
        Value::array(vec![mk_active(fire1), mk_active(fire2), mk_active(shock)]),
    )
    .unwrap();
    set(&mut x.vm, comp, "ActiveEffectSounds", Value::array(vec![Value::Object(Some(sound_obj))])).unwrap();
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(Some(fire1))).unwrap();

    // 1. ActiveEffectSounds non-empty + HeadlessPresentation OFF -> NotPorted BEFORE any write or dispatch.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before);
    assert!(beh_contexts.borrow().is_empty());
    assert!(skill_events.borrow().is_empty());

    // 2. Enable HeadlessPresentation -> runs OnDurationEnd, deduplicated NotifySkillEvent(41), clears arrays,
    // resets OngoingEffects to 7 zeroed structs, sets bStatusEffectsCleared = true, clears LastPrimaryStatusEffect,
    // logs CLEAR_STATUS_SOUNDS_HEADLESS_LINE, and invokes OwnerTarget.ReactToPrimaryStatusEffect(None)!
    enable_headless_presentation(&mut x.vm).unwrap();
    x.vm.call(x.f_clear_status, Some(comp), vec![Value::Bool(true)]).unwrap();
    assert_eq!(*beh_contexts.borrow(), vec![Some(pawn)]);
    assert_eq!(
        *skill_events.borrow(),
        vec![
            (41, None, Some(wpc), Some(fire1)),
            (41, None, Some(wpc), Some(shock)),
        ]
    );
    assert_eq!(get(&mut x.vm, comp, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));
    assert_eq!(get(&mut x.vm, comp, "ActiveEffectSounds").unwrap(), Some(Value::array(vec![])));
    assert_eq!(get(&mut x.vm, comp, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(None)));
    assert_eq!(*react_calls.borrow(), vec![(react, None)]);
    assert!(x.vm.log.iter().any(|l| l == CLEAR_STATUS_SOUNDS_HEADLESS_LINE));

    // 3. Unbound OwnerTarget (plain Object without ReactToPrimaryStatusEffect) + non-None LastPrimaryStatusEffect -> NotRead, 0 writes.
    let plain_target = make(&mut x.vm, x.object, "PlainTarget");
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(Some(plain_target))).unwrap();
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(Some(shock))).unwrap();
    set(&mut x.vm, comp, "bStatusEffectsCleared", Value::Bool(false)).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 4. Mid-commit NotYet in OwnerTarget.ReactToPrimaryStatusEffect(None) -> preserves partial-writes prefix!
    let stop_target = make(&mut x.vm, x.react_stop_target, "StopTarget");
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(Some(stop_target))).unwrap();
    let err = x.vm.call(x.f_clear_status, Some(comp), vec![]).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(
                n.what.starts_with("stopped after partial writes"),
                "expected partial-writes prefix, got: {}",
                n.what
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(None)));

    // 5. AI pawn with active status effect and resolved PopulationOpportunityDen -> ClearDenStats decrements StatValue!
    let ai = make(&mut x.vm, x.willow_ai_pawn, "AI");
    let mind = make(&mut x.vm, x.willow_mind, "Mind");
    let ai_comp = make(&mut x.vm, x.status_comp, "AIComp");
    let den = make(&mut x.vm, x.pop_den, "Den");
    set(&mut x.vm, mind, "PopulationOpportunityIndex", Value::Int(5)).unwrap();
    set(&mut x.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x.vm, ai_comp, "Owner", Value::Object(Some(ai))).unwrap();
    set(&mut x.vm, ai_comp, "ActiveStatusEffects", Value::array(vec![mk_active(shock)])).unwrap();
    set(&mut x.vm, den, "TrackedStat", Value::Byte(4)).unwrap(); // Shock (3) -> DenStat_Shocked (4)
    set(&mut x.vm, den, "StatValue", Value::Int(3)).unwrap();
    crate::reset_ai::population_master(&mut x.vm)
        .unwrap()
        .borrow_mut()
        .set_opportunity(5, den);
    x.vm.call(x.f_clear_status, Some(ai_comp), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, den, "StatValue").unwrap(), Some(Value::Int(2)));
    assert_eq!(get(&mut x.vm, ai_comp, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));

    // 6. Non-empty ActiveEmitters STILL refuses with NotRead even when HeadlessPresentation is ON!
    let emitter = make(&mut x.vm, x.object, "Emitter");
    set(&mut x.vm, ai_comp, "ActiveEmitters", Value::array(vec![Value::Object(Some(emitter))])).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(ai_comp), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
}

/// Production registration (`go_down::register`, without calling `bleed_natives::register` directly) wires
/// `Actor.SetLocation`, `WillowPlayerController.PlayUIAkEvent`, `WillowPlayerPawn.PlayUIAkEvent`, and non-empty
/// `StatusEffectsComponent.ClearAllStatusEffects` without shadowing.
#[test]
fn go_down_register_wires_set_location_play_ui_ak_event_and_clear_status_without_shadow() {
    let mut x = fx_with(ParityMode::Off, crate::go_down::register);

    // 1. Actor.SetLocation through `go_down::register`: refuses NotRead(SetZone) with headless teleport off, commits + logs when enabled.
    let a = make(&mut x.vm, x.willow_player_pawn, "ProdLocActor");
    set(&mut x.vm, a, "bMovable", Value::Bool(true)).unwrap();
    let dest = vec_val(x.vector_sid, 12.0, -4.0, 8.0);
    assert!(matches!(
        x.vm.call(x.f_set_loc, Some(a), vec![dest.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("SetZone")
    ));
    enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
    let r = x.vm.call(x.f_set_loc, Some(a), vec![dest.clone()]).unwrap();
    assert_eq!(r.ret, Value::Bool(true));
    assert_eq!(get(&mut x.vm, a, "Location").unwrap(), Some(dest));
    assert_eq!(get(&mut x.vm, a, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
    assert!(x.vm.log.iter().any(|l| l == SET_LOCATION_HEADLESS_LINE));

    // 2. WillowPlayerPawn.PlayUIAkEvent refuses NotPorted when HeadlessPresentation is off and logs when enabled;
    //    WillowPlayerController.PlayUIAkEvent is left unbound by bleed_natives (owned by l13_injured_tail on main).
    assert!(x.vm.native_shadows().is_empty());
    assert!(!x.vm.is_bound(x.f_play_ui_pc));
    let wpc = make(&mut x.vm, x.willow_player_controller, "ProdWPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "ProdPawn");
    let ak = make(&mut x.vm, x.ak_event_cls, "ProdAk");
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    assert!(matches!(
        x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(ak))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    enable_headless_presentation(&mut x.vm).unwrap();
    x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(ak))]).unwrap();

    // 3. Non-empty ClearAllStatusEffects clears ActiveStatusEffects and sets bStatusEffectsCleared through `go_down::register`.
    let comp = make(&mut x.vm, x.status_comp, "ProdSC");
    let def = make(&mut x.vm, x.status_effect_def, "ProdFire");
    set(&mut x.vm, def, "StatusEffectType", Value::Byte(1)).unwrap();
    let row = Value::structure(x.active_effect_sid, vec![Value::Object(Some(def))]);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![row])).unwrap();
    x.vm.call(x.f_clear_status, Some(comp), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, comp, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));
    assert_eq!(get(&mut x.vm, comp, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));
}

/// Regression: `Actor.SetCollision` must preflight `CollisionChanged` via `Vm::check_call` BEFORE writing
/// `bBlockActors`, `bIgnoreEncroachers`, or `bNetDirty`, and `ClearAllStatusEffects` must reject undefined struct
/// parameter kinds in `NotifySkillEvent` / `ReactToPrimaryStatusEffect` as `VmError::Script` without panicking.
#[test]
fn set_collision_check_call_and_clear_status_undefined_struct_param_are_write_free() {
    // 1. SetCollision with an unbound native `CollisionChanged` refuses write-free before toggling bBlockActors.
    let mut x = fx(ParityMode::Off);
    let col_props = vec![
        decl(&mut x.vm, "bCollideActors", PropKind::Bool),
        decl(&mut x.vm, "bBlockActors", PropKind::Bool),
        decl(&mut x.vm, "bIgnoreEncroachers", PropKind::Bool),
        decl(&mut x.vm, "bNetDirty", PropKind::Bool),
    ];
    let col_cls = def_class(&mut x.vm, "Test.UncallableColActor", x.object, col_props);
    let pawn = make(&mut x.vm, col_cls, "ColPawn");
    let cc_decl = FunctionDecl::native(
        ObjectPath::parse("Test.UncallableColActor.CollisionChanged").unwrap(),
        "UncallableColActor.CollisionChanged()",
    )
    .with_owner(col_cls);
    let cc_fn = x.vm.declare_function(cc_decl).unwrap();
    x.vm.declare_method(col_cls, "CollisionChanged", None, cc_fn).unwrap();
    let before = counters(&x.vm);
    let err = x
        .vm
        .call(x.f_set_collision, Some(pawn), vec![Value::Bool(false), Value::Bool(true), Value::Bool(false)])
        .unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "expected check_call refusal, got {err}");
    assert_eq!(counters(&x.vm), before, "zero heap writes on check_call refusal");
    assert_eq!(get(&mut x.vm, pawn, "bBlockActors").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(false)));

    // 2. ClearAllStatusEffects with an undefined struct parameter on `ReactToPrimaryStatusEffect` returns
    //    `VmError::Script` write-free instead of panicking in `ClassTable::zero_value`.
    let mut x2 = fx(ParityMode::Off);
    let undef_sid = x2.vm.space.classes.declare_struct("Test.UndefinedTrailingStruct").unwrap();
    let p0 = PropertyDecl::new(x2.vm.space.names.intern("Primary"), PropKind::Object { class: x2.object });
    let p1 = PropertyDecl::new(x2.vm.space.names.intern("Extra"), PropKind::Struct(undef_sid));
    let react_decl = FunctionDecl::script(
        ObjectPath::parse("WillowGame.WillowPlayerPawn.ReactToPrimaryStatusEffect").unwrap(),
    )
    .with_owner(x2.willow_player_pawn)
    .with_params(vec![p0, p1]);
    let react_fn = x2.vm.declare_function(react_decl).unwrap();
    x2.vm.declare_method(x2.willow_player_pawn, "ReactToPrimaryStatusEffect", None, react_fn).unwrap();

    let comp = make(&mut x2.vm, x2.status_comp, "SC");
    let target = make(&mut x2.vm, x2.willow_player_pawn, "Target");
    let def = make(&mut x2.vm, x2.status_effect_def, "Fire");
    set(&mut x2.vm, comp, "OwnerTarget", Value::Object(Some(target))).unwrap();
    set(&mut x2.vm, comp, "LastPrimaryStatusEffect", Value::Object(Some(def))).unwrap();
    let before = counters(&x2.vm);
    let err = x2.vm.call(x2.f_clear_status, Some(comp), vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "expected Script error for undefined struct param, got {err}");
    assert_eq!(counters(&x2.vm), before, "zero heap writes on undefined struct param");
}
