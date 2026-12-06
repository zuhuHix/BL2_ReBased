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
    other_component: ClassId,
    cylinder_component: ClassId,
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
            decl(vm, "BaseSkelComponent", o.clone()),
            decl(vm, "Attached", o_arr.clone()),
            decl(vm, "Touching", o_arr.clone()),
            decl(vm, "Components", o_arr.clone()),
            decl(vm, "Location", PropKind::Struct(vector_sid)),
            decl(vm, "RelativeLocation", PropKind::Struct(vector_sid)),
            decl(vm, "Rotation", PropKind::Struct(rotator_sid)),
            decl(vm, "Physics", PropKind::Byte { enum_: Some(phys_enum) }),
            decl(vm, "bStatic", PropKind::Bool),
            decl(vm, "bMovable", PropKind::Bool),
            decl(vm, "bHardAttach", PropKind::Bool),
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
    let other_component = def_class(&mut vm, "Engine.OtherComponent", object, vec![]);
    let prim_props = vec![
        decl(&mut vm, "CollideActors", PropKind::Bool),
        decl(&mut vm, "bAttached", PropKind::Bool),
    ];
    let prim_component = def_class(&mut vm, "Engine.PrimitiveComponent", object, prim_props);
    let cyl_props = vec![
        decl(&mut vm, "CollisionRadius", PropKind::Float),
        decl(&mut vm, "CollisionHeight", PropKind::Float),
    ];
    let cylinder_component = def_class(&mut vm, "Engine.CylinderComponent", prim_component, cyl_props);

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
        other_component,
        cylinder_component,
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

    // bCollideActors true -> false with attached component refuses write-free as NotPorted (shared with default_physics).
    let comp = make(&mut x.vm, x.object, "Comp");
    set(&mut x.vm, pawn, "Components", Value::array(vec![Value::Object(Some(comp))])).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_collision, Some(pawn), vec![Value::Bool(false), Value::Bool(true)]),
        Err(VmError::NotYet(n))
            if n.missing == Missing::NotPorted
                && n.what == crate::default_physics::COLLISION_COMPONENT_REFRESH
                && !ow_core::notyet::is_partial_writes(&n.to_string())
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(changed_calls.get(), 1);

    // Clear attached components: bCollideActors true -> false now succeeds directly via bound Actor.SetCollision.
    set(&mut x.vm, pawn, "Components", Value::array(Vec::new())).unwrap();
    set(&mut x.vm, pawn, "bNetDirty", Value::Bool(false)).unwrap();
    x.vm.call(x.f_set_collision, Some(pawn), vec![Value::Bool(false), Value::Bool(true)])
        .unwrap();
    assert_eq!(get(&mut x.vm, pawn, "bCollideActors").unwrap(), Some(Value::Bool(false)));
    assert_eq!(get(&mut x.vm, pawn, "bBlockActors").unwrap(), Some(Value::Bool(true)));
    assert_eq!(get(&mut x.vm, pawn, "bNetDirty").unwrap(), Some(Value::Bool(true)));
    assert_eq!(changed_calls.get(), 2);

    // bCollideActors false -> true refuses write-free as LayerAbsent("spatial collision").
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_collision, Some(pawn), vec![Value::Bool(true), Value::Bool(true)]),
        Err(VmError::NotYet(n))
            if n.missing == Missing::LayerAbsent("spatial collision")
                && n.what == crate::default_physics::SPATIAL_COLLISION_ENABLE
                && !ow_core::notyet::is_partial_writes(&n.to_string())
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(changed_calls.get(), 2);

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

    // 10e. bCollideActors/bCollideWorld true with headless teleport OFF -> NotRead on SetLocation (same shared
    // write-free NotRead for None and Some(NoLevel) per #831 §3.2), NotRead on NoFailSetPawnLocation and SetRotation.
    set(&mut x.vm, pawn, "bCollideActors", Value::Bool(true)).unwrap();
    set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(true)).unwrap();
    let loc2 = vec_val(x.vector_sid, 40.0, 50.0, 60.0);
    let rot2 = rot_val(x.rotator_sid, 100, 200, 300);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_loc, Some(pawn), vec![loc2.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_TOUCH_AND_ZONE_NOT_READ
    ));
    assert!(matches!(
        x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), loc2.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        x.vm.call(x.f_set_rot, Some(pawn), vec![rot2.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // 10f. Headless teleport ON + NoLevel (holds_no_geometry == true) -> NoFailSetPawnLocation, SetRotation, and
    // Actor.SetLocation (approved Hub ruling L14-R3 Option A, decisions 2026-12-04-09 & 2026-12-05-11) commit and log.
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
    // Actor.SetLocation succeeds under L14-R3 Option A when no collision geometry is held and Base/Touching are clear.
    let loc3 = vec_val(x.vector_sid, 70.0, 80.0, 90.0);
    set(&mut x.vm, pawn, "bJustTeleported", Value::Bool(false)).unwrap();
    assert_eq!(
        x.vm.call(x.f_set_loc, Some(pawn), vec![loc3.clone()]).unwrap().ret,
        Value::Bool(true)
    );
    assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(loc3.clone()));
    assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
    assert!(x.vm.log.iter().any(|l| l == SET_LOCATION_HEADLESS_LINE));
    // Non-empty Touching refuses Actor.SetLocation with NotRead even when HeadlessNoGeometryTeleport is ON!
    let other = make(&mut x.vm, x.willow_player_pawn, "Other");
    set(&mut x.vm, pawn, "Touching", Value::array(vec![Value::Object(Some(other))])).unwrap();
    let loc_touch = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_loc, Some(pawn), vec![loc_touch]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    set(&mut x.vm, pawn, "Touching", Value::array(Vec::new())).unwrap();
    // Actor.SetLocation still refuses with NotRead when Base is non-None, even with headless teleport ON!
    let base_actor = make(&mut x.vm, x.actor, "FloorBase");
    set(&mut x.vm, pawn, "Base", Value::Object(Some(base_actor))).unwrap();
    let loc4 = vec_val(x.vector_sid, 100.0, 110.0, 120.0);
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_set_loc, Some(pawn), vec![loc4]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    set(&mut x.vm, pawn, "Base", Value::Object(None)).unwrap();

    // 10g. Headless teleport ON + collision service WITH geometry -> SetLocation, NoFailSetPawnLocation, and SetRotation refuse!
    let mut g = fx(ParityMode::Off);
    let g_actor_cls = g.vm.find_class("Engine.Actor").unwrap();
    g.vm.add_service(ow_world::actors::Actors::new(g_actor_cls)).unwrap();
    install_collision(&mut g.vm, Rc::new(WithGeometry)).unwrap();
    enable_headless_no_geometry_teleport(&mut g.vm).unwrap();
    let gwpc = make(&mut g.vm, g.willow_player_controller, "WPC");
    let gpawn = make(&mut g.vm, g.willow_player_pawn, "Pawn");
    set(&mut g.vm, gpawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut g.vm, gpawn, "bCollideActors", Value::Bool(true)).unwrap();
    set(&mut g.vm, gpawn, "bCollideWorld", Value::Bool(true)).unwrap();
    let gloc = vec_val(g.vector_sid, 1.0, 2.0, 3.0);
    let grot = rot_val(g.rotator_sid, 1, 2, 3);
    let before = counters(&g.vm);
    assert!(matches!(
        g.vm.call(g.f_set_loc, Some(gpawn), vec![gloc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        g.vm.call(g.f_no_fail_loc, Some(gwpc), vec![Value::Object(Some(gpawn)), gloc]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert!(matches!(
        g.vm.call(g.f_set_rot, Some(gpawn), vec![grot]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&g.vm), before);

    // 10h. Non-empty `Attached` on `SetRotation` and non-empty `Touching` (even `[None]`) on `SetLocation` and
    // `NoFailSetPawnLocation` still refuse write-free with `NotRead` even when `HeadlessNoGeometryTeleport` is ON.
    // (`SetLocation` / `NoFailSetPawnLocation` now handle `Attached` recursively per decision `2026-12-05-122`.)
    let mut a = fx(ParityMode::Off);
    enable_headless_no_geometry_teleport(&mut a.vm).unwrap();
    let awpc = make(&mut a.vm, a.willow_player_controller, "AWPC");
    let apawn = make(&mut a.vm, a.willow_player_pawn, "APawn");
    let achild = make(&mut a.vm, a.willow_player_pawn, "AChild");
    set(&mut a.vm, apawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut a.vm, apawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();
    let orig_loc = vec_val(a.vector_sid, 1.0, 2.0, 3.0);
    set(&mut a.vm, apawn, "Location", orig_loc.clone()).unwrap();
    let aloc = vec_val(a.vector_sid, 9.0, 8.0, 7.0);
    let arot = rot_val(a.rotator_sid, 11, 22, 33);

    for attached_val in [
        Value::array(vec![Value::Object(None)]),
        Value::array(vec![Value::Object(Some(achild))]),
    ] {
        set(&mut a.vm, apawn, "Attached", attached_val).unwrap();
        let before = counters(&a.vm);
        assert!(matches!(
            a.vm.call(a.f_set_rot, Some(apawn), vec![arot.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
        ));
        assert_eq!(counters(&a.vm), before);
        assert_eq!(get(&mut a.vm, apawn, "Location").unwrap(), Some(orig_loc.clone()));
        assert_eq!(get(&mut a.vm, apawn, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
    }
    set(&mut a.vm, apawn, "Attached", Value::array(vec![])).unwrap();

    // `Touching = [None]` must ALSO refuse write-free with `NotRead` on SetLocation and NoFailSetPawnLocation!
    set(&mut a.vm, apawn, "Touching", Value::array(vec![Value::Object(None)])).unwrap();
    let before = counters(&a.vm);
    assert!(matches!(
        a.vm.call(a.f_set_loc, Some(apawn), vec![aloc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_UNTOUCH_NOT_READ
    ));
    assert!(matches!(
        a.vm.call(a.f_no_fail_loc, Some(awpc), vec![Value::Object(Some(apawn)), aloc.clone()]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_UNTOUCH_NOT_READ
    ));
    assert_eq!(counters(&a.vm), before);
    assert_eq!(get(&mut a.vm, apawn, "Location").unwrap(), Some(orig_loc));
    assert_eq!(get(&mut a.vm, apawn, "bJustTeleported").unwrap(), Some(Value::Bool(false)));

    // Reference refuses enabling headless teleport and binds none of the three.
    let mut r = fx(ParityMode::Reference);
    assert!(matches!(enable_headless_no_geometry_teleport(&mut r.vm), Err(VmError::Registration { .. })));
    assert!(!r.vm.is_bound(r.f_set_loc));
    assert!(!r.vm.is_bound(r.f_no_fail_loc));
    assert!(!r.vm.is_bound(r.f_set_rot));
}

/// L14-R3 (`2026-12-05-11` / `2026-12-05-122`) boundary regression: non-empty `Touching` (both `[Some(other)]` and
/// `[None]`) ALWAYS refuses write-free with `NotRead` for BOTH `Actor.SetLocation` and `NoFailSetPawnLocation`, while
/// `Attached` refuses write-free when collision/zone updates cannot complete (e.g. headless teleport OFF) and commits
/// recursively when permitted.
#[test]
fn l14_r3_refuses_non_empty_touching_and_blocked_attached_write_free() {
    for (collide_actors, headless_on) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut x = fx(ParityMode::Off);
        if headless_on {
            enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
        }
        let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
        let root = make(&mut x.vm, x.willow_player_pawn, "Root");
        let child = make(&mut x.vm, x.willow_player_pawn, "Child");
        let orig = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
        let dest = vec_val(x.vector_sid, 50.0, 60.0, 70.0);
        set(&mut x.vm, root, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, root, "bNoEncroachCheck", Value::Bool(true)).unwrap();
        set(&mut x.vm, root, "bCollideActors", Value::Bool(collide_actors)).unwrap();
        set(&mut x.vm, root, "Location", orig.clone()).unwrap();
        set(&mut x.vm, child, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, child, "bCollideActors", Value::Bool(collide_actors)).unwrap();
        set(&mut x.vm, child, "Location", orig.clone()).unwrap();

        for attached_case in [
            Value::array(vec![Value::Object(Some(child))]),
            Value::array(vec![Value::Object(None)]),
        ] {
            set(&mut x.vm, root, "Location", orig.clone()).unwrap();
            set(&mut x.vm, root, "bJustTeleported", Value::Bool(false)).unwrap();
            set(&mut x.vm, child, "Location", orig.clone()).unwrap();
            set(&mut x.vm, child, "bJustTeleported", Value::Bool(false)).unwrap();
            set(&mut x.vm, root, "Attached", attached_case).unwrap();
            set(&mut x.vm, root, "Touching", Value::array(vec![])).unwrap();
            let before = counters(&x.vm);
            let log_before = x.vm.log.len();
            if !headless_on {
                assert!(matches!(
                    x.vm.call(x.f_set_loc, Some(root), vec![dest.clone()]),
                    Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
                ));
                assert_eq!(counters(&x.vm), before);
                assert_eq!(x.vm.log.len(), log_before);
                assert_eq!(get(&mut x.vm, root, "Location").unwrap(), Some(orig.clone()));
                assert_eq!(get(&mut x.vm, child, "Location").unwrap(), Some(orig.clone()));
                assert_eq!(get(&mut x.vm, root, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
            }
            if collide_actors && !headless_on {
                assert!(matches!(
                    x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(root)), dest.clone()]),
                    Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
                ));
                assert_eq!(counters(&x.vm), before);
                assert_eq!(x.vm.log.len(), log_before);
                assert_eq!(get(&mut x.vm, root, "Location").unwrap(), Some(orig.clone()));
                assert_eq!(get(&mut x.vm, child, "Location").unwrap(), Some(orig.clone()));
                assert_eq!(get(&mut x.vm, root, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
            }
        }

        set(&mut x.vm, root, "Location", orig.clone()).unwrap();
        set(&mut x.vm, root, "bJustTeleported", Value::Bool(false)).unwrap();
        set(&mut x.vm, root, "Attached", Value::array(vec![])).unwrap();
        for touching_case in [
            Value::array(vec![Value::Object(None)]),
            Value::array(vec![Value::Object(Some(child))]),
        ] {
            set(&mut x.vm, root, "Touching", touching_case).unwrap();
            let before = counters(&x.vm);
            let log_before = x.vm.log.len();
            assert!(matches!(
                x.vm.call(x.f_set_loc, Some(root), vec![dest.clone()]),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_UNTOUCH_NOT_READ
            ));
            assert!(matches!(
                x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(root)), dest.clone()]),
                Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_UNTOUCH_NOT_READ
            ));
            assert_eq!(counters(&x.vm), before);
            assert_eq!(x.vm.log.len(), log_before);
            assert_eq!(get(&mut x.vm, root, "Location").unwrap(), Some(orig.clone()));
            assert_eq!(get(&mut x.vm, root, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
        }
    }
}

/// Finalized `#831` (`c39bc37e3`, `NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` §3.1, §3.2 & §6):
/// 1. `None` and `Some(NoLevel)` share the exact same write-free `NotRead` outcome when headless no-geometry teleport
///    is disabled (`FindTouchingActors` + `SetZone` when `bCollideActors`, `SetZone` when `!bCollideActors`), and
///    both commit + log when enabled (while still refusing non-None `Base` and non-empty `Touching`).
/// 2. Held geometry (`holds_no_geometry() == false`) never uses headless teleport: blocked `FindSpot` returns `false`
///    with zero writes; world-only actor passing `FindSpot` at an adjusted destination `L` refuses write-free before
///    `SetZone`; touch-only actor (`bCollideActors` + `bNoEncroachCheck`, no world placement) skips `FindSpot` and
///    `CheckEncroachment` and refuses write-free with `FindTouchingActors` + `SetZone`.
/// 3. External-relocation encroacher guard requires `bCollideActors && (PHYS_RigidBody || PHYS_Interpolating ||
///    bCollideAsEncroacher)`.
#[test]
fn set_location_matches_831_no_geometry_held_geometry_and_encroacher_rules() {
    // (1) Shared `None` vs `Some(NoLevel)` parity when headless teleport is OFF and ON.
    for install_no_level in [false, true] {
        let mut x = fx(ParityMode::Off);
        if install_no_level {
            install_collision(&mut x.vm, Rc::new(NoLevel)).unwrap();
        }
        let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
        let other = make(&mut x.vm, x.actor, "Other");
        let orig = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "Location", orig.clone()).unwrap();

        // Headless OFF, bCollideActors == false -> NotRead(SET_LOCATION_ZONE_NOT_READ), zero writes.
        set(&mut x.vm, pawn, "bCollideActors", Value::Bool(false)).unwrap();
        set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(false)).unwrap();
        let before = counters(&x.vm);
        match x.vm.call(x.f_set_loc, Some(pawn), vec![dest.clone()]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "install_no_level={install_no_level}: {n}");
                assert_eq!(n.what.as_ref(), SET_LOCATION_ZONE_NOT_READ);
            }
            other => panic!("expected NotRead(SetZone), got {other:?}"),
        }
        assert_eq!(counters(&x.vm), before);

        // Headless OFF, touch-only (bCollideActors == true, bNoEncroachCheck == true, no world placement) ->
        // NotRead(SET_LOCATION_TOUCH_AND_ZONE_NOT_READ), zero writes.
        set(&mut x.vm, pawn, "bCollideActors", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();
        let before = counters(&x.vm);
        match x.vm.call(x.f_set_loc, Some(pawn), vec![dest.clone()]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "install_no_level={install_no_level}: {n}");
                assert_eq!(n.what.as_ref(), SET_LOCATION_TOUCH_AND_ZONE_NOT_READ);
            }
            other => panic!("expected NotRead(FindTouchingActors+SetZone), got {other:?}"),
        }
        assert_eq!(counters(&x.vm), before);

        // Headless ON: both `None` and `Some(NoLevel)` refuse non-empty Touching write-free, and commit when clean.
        enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
        set(&mut x.vm, pawn, "Touching", Value::array(vec![Value::Object(Some(other))])).unwrap();
        let before = counters(&x.vm);
        match x.vm.call(x.f_set_loc, Some(pawn), vec![dest.clone()]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead);
                assert_eq!(n.what.as_ref(), SET_LOCATION_UNTOUCH_NOT_READ);
            }
            other => panic!("expected NotRead(un-touch), got {other:?}"),
        }
        assert_eq!(counters(&x.vm), before);

        set(&mut x.vm, pawn, "Touching", Value::array(vec![])).unwrap();
        assert_eq!(x.vm.call(x.f_set_loc, Some(pawn), vec![dest.clone()]).unwrap().ret, Value::Bool(true));
        assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(dest));
        assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
        assert!(x.vm.log.iter().any(|l| l == SET_LOCATION_HEADLESS_LINE));
    }

    // (2a) Geometry-bearing SpawnCollision with blocked world geometry: FindSpot fails -> returns `false` with zero
    // writes, even when HeadlessNoGeometryTeleport is enabled.
    struct BlockedGeometry;
    impl SpawnCollision for BlockedGeometry {
        fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
            Ok(Test::Blocked)
        }
        fn box_sweep(&self, _extent: [f32; 3], _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
            Ok(Sweep::Hit { location: [0.0; 3], normal: [0.0, 0.0, 1.0], fraction: 0.0 })
        }
        fn point_sweep(&self, _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
            Ok(Sweep::Hit { location: [0.0; 3], normal: [0.0, 0.0, 1.0], fraction: 0.0 })
        }
        fn holds_no_geometry(&self) -> bool {
            false
        }
    }
    {
        let mut x = fx(ParityMode::Off);
        x.vm.add_service(Actors::new(x.actor)).unwrap();
        install_collision(&mut x.vm, Rc::new(BlockedGeometry)).unwrap();
        enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
        let cyl = make(&mut x.vm, x.cylinder_component, "Cyl");
        set(&mut x.vm, cyl, "CollisionRadius", Value::Float(30.0)).unwrap();
        set(&mut x.vm, cyl, "CollisionHeight", Value::Float(50.0)).unwrap();
        let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
        let orig = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
        set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "CollisionComponent", Value::Object(Some(cyl))).unwrap();
        set(&mut x.vm, pawn, "Location", orig.clone()).unwrap();

        let before = counters(&x.vm);
        assert_eq!(
            x.vm.call(x.f_set_loc, Some(pawn), vec![vec_val(x.vector_sid, 10.0, 20.0, 30.0)])
                .unwrap()
                .ret,
            Value::Bool(false)
        );
        assert_eq!(counters(&x.vm), before, "blocked FindSpot writes nothing");
        assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(orig));
        assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
    }

    // (2b) World-only actor passing FindSpot at an adjusted destination L (bCollideWorld = true, bCollideActors = false):
    // skips CheckEncroachment and FindTouchingActors, refuses write-free before SetZone (never partially commits L).
    struct AdjustedSpotGeometry {
        adjusted_tests: Rc<Cell<u32>>,
    }
    impl SpawnCollision for AdjustedSpotGeometry {
        fn box_test(&self, extent: [f32; 3], at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
            // Initial full-height test at requested (10, 20, 30) is blocked; thin slice and adjusted Z are clear.
            if at == [10.0, 20.0, 30.0] && extent[2] > 1.0 {
                return Ok(Test::Blocked);
            }
            if at[2] > 30.0 {
                self.adjusted_tests.set(self.adjusted_tests.get() + 1);
            }
            Ok(Test::Clear)
        }
        fn box_sweep(&self, _extent: [f32; 3], start: [f32; 3], end: [f32; 3]) -> Result<Sweep, VmError> {
            if end[2] < start[2] {
                Ok(Sweep::Hit {
                    location: [start[0], start[1], start[2] - 25.0],
                    normal: [0.0, 0.0, 1.0],
                    fraction: 0.25,
                })
            } else {
                Ok(Sweep::Clear)
            }
        }
        fn point_sweep(&self, _start: [f32; 3], _end: [f32; 3]) -> Result<Sweep, VmError> {
            Ok(Sweep::Clear)
        }
        fn holds_no_geometry(&self) -> bool {
            false
        }
    }
    {
        let mut x = fx(ParityMode::Off);
        x.vm.add_service(Actors::new(x.actor)).unwrap();
        let adjusted_tests = Rc::new(Cell::new(0u32));
        install_collision(&mut x.vm, Rc::new(AdjustedSpotGeometry { adjusted_tests: Rc::clone(&adjusted_tests) }))
            .unwrap();
        let cyl = make(&mut x.vm, x.cylinder_component, "CylAdj");
        set(&mut x.vm, cyl, "CollisionRadius", Value::Float(30.0)).unwrap();
        set(&mut x.vm, cyl, "CollisionHeight", Value::Float(50.0)).unwrap();
        let pawn = make(&mut x.vm, x.willow_player_pawn, "WorldOnlyPawn");
        let orig = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
        set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bCollideActors", Value::Bool(false)).unwrap();
        set(&mut x.vm, pawn, "CollisionComponent", Value::Object(Some(cyl))).unwrap();
        set(&mut x.vm, pawn, "Location", orig.clone()).unwrap();

        let before = counters(&x.vm);
        match x.vm.call(x.f_set_loc, Some(pawn), vec![vec_val(x.vector_sid, 10.0, 20.0, 30.0)]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{n}");
                assert_eq!(n.what.as_ref(), SET_LOCATION_ZONE_NOT_READ);
            }
            other => panic!("expected NotRead(SetZone) after adjusted FindSpot, got {other:?}"),
        }
        assert!(adjusted_tests.get() > 0, "FindSpot must have tested and accepted an adjusted destination L");
        assert_eq!(counters(&x.vm), before, "never partially commits adjusted destination L");
        assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(orig));
        assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
    }

    // (2c) Touch-only actor under geometry-bearing SpawnCollision (bCollideActors = true, bNoEncroachCheck = true,
    // bCollideWorld = false, bCollideWhenPlacing = false): skips FindSpot and CheckEncroachment (0 box_test calls)
    // and refuses write-free with NotRead(SET_LOCATION_TOUCH_AND_ZONE_NOT_READ).
    struct CountingGeometry {
        box_tests: Rc<Cell<u32>>,
    }
    impl SpawnCollision for CountingGeometry {
        fn box_test(&self, _extent: [f32; 3], _at: [f32; 3], _mode: Mode) -> Result<Test, VmError> {
            self.box_tests.set(self.box_tests.get() + 1);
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
    {
        let mut x = fx(ParityMode::Off);
        let box_tests = Rc::new(Cell::new(0u32));
        install_collision(&mut x.vm, Rc::new(CountingGeometry { box_tests: Rc::clone(&box_tests) })).unwrap();
        let pawn = make(&mut x.vm, x.willow_player_pawn, "TouchOnlyPawn");
        set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bCollideActors", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();
        set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(false)).unwrap();
        set(&mut x.vm, pawn, "bCollideWhenPlacing", Value::Bool(false)).unwrap();

        let before = counters(&x.vm);
        match x.vm.call(x.f_set_loc, Some(pawn), vec![vec_val(x.vector_sid, 10.0, 20.0, 30.0)]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{n}");
                assert_eq!(n.what.as_ref(), SET_LOCATION_TOUCH_AND_ZONE_NOT_READ);
            }
            other => panic!("expected NotRead(FindTouchingActors+SetZone), got {other:?}"),
        }
        assert_eq!(box_tests.get(), 0, "touch-only actor must skip FindSpot and CheckEncroachment");
        assert_eq!(counters(&x.vm), before);
    }

    // (3) External-relocation encroacher guard (`is_encroacher`): requires `bCollideActors` AND
    // (`PHYS_RigidBody` || `PHYS_Interpolating` || `bCollideAsEncroacher`).
    {
        let x = fx(ParityMode::Off);
        let p_phys = x.vm.space.prop(x.willow_player_pawn, "Physics").unwrap();
        let phys_decl = x.vm.space.classes.decl(p_phys).unwrap().clone();
        // In fx(): 1 = PHYS_Walking, 3 = PHYS_Interpolating, 4 = PHYS_RigidBody.
        assert!(!is_encroacher(&x.vm, false, false, &phys_decl, 4, "test").unwrap(), "RigidBody without bCollideActors");
        assert!(!is_encroacher(&x.vm, false, false, &phys_decl, 3, "test").unwrap(), "Interpolating without bCollideActors");
        assert!(!is_encroacher(&x.vm, false, true, &phys_decl, 1, "test").unwrap(), "bCollideAsEncroacher without bCollideActors");
        assert!(!is_encroacher(&x.vm, true, false, &phys_decl, 1, "test").unwrap(), "Walking non-encroacher");
        assert!(is_encroacher(&x.vm, true, false, &phys_decl, 4, "test").unwrap(), "bCollideActors + PHYS_RigidBody");
        assert!(is_encroacher(&x.vm, true, false, &phys_decl, 3, "test").unwrap(), "bCollideActors + PHYS_Interpolating");
        assert!(is_encroacher(&x.vm, true, true, &phys_decl, 1, "test").unwrap(), "bCollideActors + bCollideAsEncroacher");
    }

    // (4) Non-finite NewLocation -> VmError::Script before any write.
    {
        let mut x = fx(ParityMode::Off);
        let pawn = make(&mut x.vm, x.willow_player_pawn, "NanPawn");
        let before = counters(&x.vm);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(pawn), vec![vec_val(x.vector_sid, f32::NAN, 0.0, 0.0)]),
            Err(VmError::Script { .. })
        ));
        assert_eq!(counters(&x.vm), before);
    }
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

    // Non-None Mesh (without HeadlessPresentation) -> NotRead, counters untouched.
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

    // Non-None InvManager (without HeadlessPresentation) -> NotRead, counters untouched.
    set(&mut x.vm, pawn, "Mesh", Value::Object(None)).unwrap();
    let inv = make(&mut x.vm, x.object, "InvMgr");
    set(&mut x.vm, pawn, "InvManager", Value::Object(Some(inv))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);
    assert_eq!(get(&mut x.vm, pawn, "HolsteredWeaponSlotUsed").unwrap(), Some(Value::Byte(1)));

    // Active holstered display slot (without HeadlessPresentation) -> NotRead, counters untouched.
    set(&mut x.vm, pawn, "InvManager", Value::Object(None)).unwrap();
    let p_disp = x.vm.space.prop(x.willow_player_pawn, "HolsteredWeaponDisplaySlots").unwrap();
    let active_slot = Value::structure(x.holster_sid, vec![Value::Object(None), Value::Byte(1)]);
    x.vm.space.write(pawn, PropAddr::element(p_disp, 1), active_slot).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(pawn), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before);

    // Hub ruling L14-R6: with HeadlessPresentation enabled, active InvManager + Mesh + slots commit
    // HolsteredWeaponSlotUsed := 0 and CurrentNumOfHolsteredWeaponSlots := 0 and log REFRESH_GEAR_LIKENESS_HEADLESS_LINE.
    enable_headless_presentation(&mut x.vm).unwrap();
    set(&mut x.vm, pawn, "InvManager", Value::Object(Some(inv))).unwrap();
    set(&mut x.vm, pawn, "Mesh", Value::Object(Some(mesh))).unwrap();
    set(&mut x.vm, pawn, "HolsteredWeaponSlotUsed", Value::Byte(2)).unwrap();
    set(&mut x.vm, pawn, "CurrentNumOfHolsteredWeaponSlots", Value::Byte(3)).unwrap();
    x.vm.call(x.f_refresh_gear, Some(pawn), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, pawn, "HolsteredWeaponSlotUsed").unwrap(), Some(Value::Byte(0)));
    assert_eq!(get(&mut x.vm, pawn, "CurrentNumOfHolsteredWeaponSlots").unwrap(), Some(Value::Byte(0)));
    assert!(x.vm.log.iter().any(|l| l == REFRESH_GEAR_LIKENESS_HEADLESS_LINE));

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

    // Foreign NameId inside HolsteredWeaponSlots must return VmError::Script without panicking.
    let mut foreign_names = ow_object::names::NameTable::new();
    for i in 0..500 {
        foreign_names.intern(&format!("Foreign{i}Slot"));
    }
    let foreign_id = foreign_names.intern("ForeignWeaponName");
    let weapon_name_decl = decl(&mut x.vm, "WeaponName", PropKind::Name);
    let name_slot_sid = x
        .vm
        .space
        .classes
        .define_struct("Test.NamedHolsterSlot", None, vec![weapon_name_decl])
        .unwrap();
    let named_props = vec![
        decl(&mut x.vm, "InvManager", PropKind::Object { class: x.object }),
        decl(&mut x.vm, "Mesh", PropKind::Object { class: x.object }),
        decl(&mut x.vm, "HolsteredWeaponSlotUsed", PropKind::Byte { enum_: None }),
        decl(&mut x.vm, "CurrentNumOfHolsteredWeaponSlots", PropKind::Byte { enum_: None }),
        decl_arr(&mut x.vm, "HolsteredWeaponSlots", PropKind::Struct(name_slot_sid), 3),
        decl_arr(&mut x.vm, "HolsteredWeaponDisplaySlots", PropKind::Struct(name_slot_sid), 3),
    ];
    let named_cls = def_class(&mut x.vm, "Test.NamedHolsterPawn", x.object, named_props);
    let named_pawn = make(&mut x.vm, named_cls, "NamedPawn");
    let p_slots = x.vm.space.prop(named_cls, "HolsteredWeaponSlots").unwrap();
    x.vm.space
        .write(
            named_pawn,
            PropAddr::element(p_slots, 0),
            Value::structure(name_slot_sid, vec![Value::Name(foreign_id)]),
        )
        .unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_refresh_gear, Some(named_pawn), vec![]),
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
    set(&mut c.vm, cpawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();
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

    // 1. ActiveEffectSounds non-empty + HeadlessPresentation OFF -> NotRead BEFORE any write or dispatch (§2.3 step 5).
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![Value::Bool(true)]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("ActiveEffectSounds audio stop")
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

    // 2. Both WillowPlayerController.PlayUIAkEvent (owned by l13_injured_tail::ControllerHelperRoutes) and
    //    WillowPlayerPawn.PlayUIAkEvent share the exact same HeadlessPresentation rule without loading AkEvent
    //    and with zero native shadows.
    assert!(x.vm.native_shadows().is_empty());
    assert!(x.vm.is_bound_unaudited(x.f_play_ui_pc));
    let wpc = make(&mut x.vm, x.willow_player_controller, "ProdWPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "ProdPawn");
    let cold_ak = x
        .vm
        .space
        .alloc_stand_in(x.ak_event_cls, "ProdColdAk", Origin::Default { class: x.ak_event_cls })
        .unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    let loads_before = x.vm.defs.load_transitions();
    let log_before = x.vm.log.len();
    // Both entry points accept None even with HeadlessPresentation OFF (zero logs, zero loads).
    assert_eq!(x.vm.call(x.f_play_ui_pc, Some(wpc), vec![Value::Object(None)]).unwrap().ret, Value::None);
    assert_eq!(x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(None)]).unwrap().ret, Value::None);
    assert_eq!(x.vm.log.len(), log_before);
    // Both entry points refuse unloaded non-None AkEvent with NotPorted when HeadlessPresentation is OFF.
    assert!(matches!(
        x.vm.call(x.f_play_ui_pc, Some(wpc), vec![Value::Object(Some(cold_ak))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert!(matches!(
        x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(cold_ak))]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(x.vm.defs.load_transitions(), loads_before);
    assert_eq!(x.vm.log.len(), log_before);
    // With HeadlessPresentation ON, both log PLAY_UI_AK_EVENT_HEADLESS_LINE without loading AkEvent.
    enable_headless_presentation(&mut x.vm).unwrap();
    let log_after_enable = x.vm.log.len();
    x.vm.call(x.f_play_ui_pc, Some(wpc), vec![Value::Object(Some(cold_ak))]).unwrap();
    x.vm.call(x.f_play_ui_pawn, Some(pawn), vec![Value::Object(Some(cold_ak))]).unwrap();
    assert_eq!(x.vm.defs.load_transitions(), loads_before);
    assert_eq!(x.vm.log.len(), log_after_enable + 2);
    assert_eq!(x.vm.log[log_after_enable], PLAY_UI_AK_EVENT_HEADLESS_LINE);
    assert_eq!(x.vm.log[log_after_enable + 1], PLAY_UI_AK_EVENT_HEADLESS_LINE);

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

/// #884 / #831 alignment: with `HeadlessNoGeometryTeleport` enabled on a no-geometry world, non-colliding moves on
/// `NoFailSetPawnLocation` / `Actor.SetRotation` and static/immovable `Actor.SetLocation` after `BegunPlay` emit ZERO
/// stand-in logs, while non-colliding movable `Actor.SetLocation` keeps `#831` §3.2 (`SetZone`) exact behavior intact.
#[test]
fn non_colliding_moves_and_static_set_location_emit_zero_standin_logs_with_headless_teleport_on() {
    let mut x = fx(ParityMode::Off);
    let wi = make(&mut x.vm, x.world_info, "WI");
    let mut actors = Actors::new(x.actor);
    actors.place_world_info(wi).unwrap();
    actors.begin_play();
    x.vm.add_service(actors).unwrap();
    install_collision(&mut x.vm, Rc::new(NoLevel)).unwrap();
    enable_headless_no_geometry_teleport(&mut x.vm).unwrap();

    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
    set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
    set(&mut x.vm, pawn, "bCollideActors", Value::Bool(false)).unwrap();
    set(&mut x.vm, pawn, "bCollideWorld", Value::Bool(false)).unwrap();
    set(&mut x.vm, pawn, "bCollideWhenPlacing", Value::Bool(false)).unwrap();
    set(&mut x.vm, pawn, "bNoEncroachCheck", Value::Bool(true)).unwrap();

    let log_before = x.vm.log.len();
    let loc1 = vec_val(x.vector_sid, 11.0, 22.0, 33.0);
    let rot1 = rot_val(x.rotator_sid, 0, 8192, 0);
    assert_eq!(
        x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), loc1.clone()])
            .unwrap()
            .ret,
        Value::Bool(true)
    );
    assert_eq!(x.vm.call(x.f_set_rot, Some(pawn), vec![rot1.clone()]).unwrap().ret, Value::Bool(true));
    assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(loc1.clone()));
    assert_eq!(get(&mut x.vm, pawn, "Rotation").unwrap(), Some(rot1));
    assert_eq!(
        x.vm.log.len(),
        log_before,
        "non-colliding NoFailSetPawnLocation / SetRotation must emit zero stand-in logs"
    );

    // Static actor SetLocation after BegunPlay -> false, zero writes, zero stand-in logs even with headless teleport ON.
    set(&mut x.vm, pawn, "bStatic", Value::Bool(true)).unwrap();
    let before = counters(&x.vm);
    assert_eq!(
        x.vm.call(x.f_set_loc, Some(pawn), vec![vec_val(x.vector_sid, 99.0, 88.0, 77.0)])
            .unwrap()
            .ret,
        Value::Bool(false)
    );
    assert_eq!(counters(&x.vm), before);
    assert_eq!(x.vm.log.len(), log_before);
}

/// Pre-Sol hardening: an empty `OngoingEffects` array whose element struct is only forward-declared (undefined)
/// returns `VmError::Script` write-free instead of panicking inside `ClassTable::zero_value`.
#[test]
fn clear_all_status_effects_rejects_undefined_ongoing_struct_layout_write_free() {
    let mut x = fx(ParityMode::Off);
    let forward_sid = x.vm.space.classes.declare_struct("Toy.ForwardOngoingStruct").unwrap();
    let obj_k = PropKind::Object { class: x.object };
    let d = |vm: &mut Vm, n: &str, k: PropKind| PropertyDecl::new(vm.space.names.intern(n), k);
    let props = vec![
        d(&mut x.vm, "ActiveEmitters", PropKind::Array(Box::new(obj_k.clone()))),
        d(&mut x.vm, "ActiveEffectSounds", PropKind::Array(Box::new(obj_k.clone()))),
        d(&mut x.vm, "ActiveStatusEffects", PropKind::Array(Box::new(PropKind::Struct(x.active_effect_sid)))),
        d(&mut x.vm, "OngoingEffects", PropKind::Array(Box::new(PropKind::Struct(forward_sid)))),
        d(&mut x.vm, "bStatusEffectsCleared", PropKind::Bool),
        d(&mut x.vm, "LastPrimaryStatusEffect", obj_k.clone()),
        d(&mut x.vm, "Owner", obj_k),
    ];
    let bad_sec_cls = def_class(&mut x.vm, "Toy.ForwardStatusEffectsComponent", x.object, props);
    let sec = make(&mut x.vm, bad_sec_cls, "BadSEC");
    let before = counters(&x.vm);
    let err = x.vm.call(x.f_clear_status, Some(sec), vec![]).unwrap_err();
    assert!(matches!(err, VmError::Script { ref message, .. } if message.contains("not defined")), "{err:?}");
    assert_eq!(counters(&x.vm), before);
}

/// Decision `2026-12-05-122` (`NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` §3.1): recursive attached-actor movement
/// for BOTH `Actor.SetLocation` and `WillowPlayerController.NoFailSetPawnLocation` in `ParityMode::Off`:
/// - (a) `None`-only and mixed `Attached` arrays skip `None` entries cleanly;
/// - (b) parent + child + grandchild + sibling based on earlier moved sibling + child based on stationary external base
///   all move by `delta`, preserve `Base`, and recompute `RelativeLocation := child_new_loc - Base.Location` in UE3
///   commit order (parent-based child sees parent's pre-move `Location`, sibling based on earlier moved sibling sees
///   that sibling's updated `Location`);
/// - (c) `bHardAttach == true`, `Physics == PHYS_Interpolating`, and `BaseSkelComponent != None` move `Location` and
///   set `bJustTeleported = true` while preserving `RelativeLocation`.
#[test]
fn set_location_and_no_fail_move_attached_hierarchy_and_recompute_relative_location() {
    for use_no_fail in [false, true] {
        // (a) `None`-only `Attached` succeeds on both SetLocation (headless ON) and NoFailSetPawnLocation (headless OFF,
        // non-colliding, emitting zero stand-in logs).
        {
            let mut x = fx(ParityMode::Off);
            if !use_no_fail {
                enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
            }
            let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
            let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn");
            set(&mut x.vm, pawn, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, pawn, "Location", vec_val(x.vector_sid, 1.0, 2.0, 3.0)).unwrap();
            set(&mut x.vm, pawn, "Attached", Value::array(vec![Value::Object(None), Value::Object(None)])).unwrap();
            let log_before = x.vm.log.len();
            let dest = vec_val(x.vector_sid, 11.0, 22.0, 33.0);
            let res = if use_no_fail {
                x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(pawn)), dest.clone()])
            } else {
                x.vm.call(x.f_set_loc, Some(pawn), vec![dest.clone()])
            }
            .unwrap()
            .ret;
            assert_eq!(res, Value::Bool(true));
            assert_eq!(get(&mut x.vm, pawn, "Location").unwrap(), Some(dest));
            assert_eq!(get(&mut x.vm, pawn, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
            if use_no_fail {
                assert_eq!(x.vm.log.len(), log_before, "non-colliding NoFailSetPawnLocation emits zero headless logs");
            } else {
                assert_eq!(x.vm.log.len(), log_before + 1);
                assert_eq!(x.vm.log.last().map(String::as_str), Some(SET_LOCATION_HEADLESS_LINE));
            }
        }

        // (b) + (c) Full hierarchy & RelativeLocation eligibility matrix.
        let mut x = fx(ParityMode::Off);
        install_collision(&mut x.vm, Rc::new(NoLevel)).unwrap();
        enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
        let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
        let parent = make(&mut x.vm, x.willow_player_pawn, "Parent");
        let child1 = make(&mut x.vm, x.willow_player_pawn, "Child1");
        let grandchild = make(&mut x.vm, x.willow_player_pawn, "Grandchild");
        let sib2 = make(&mut x.vm, x.willow_player_pawn, "SibBasedOnChild1");
        let ext_base = make(&mut x.vm, x.willow_player_pawn, "ExternalBase");
        let ext_child = make(&mut x.vm, x.willow_player_pawn, "ExtBasedChild");
        let unbased_child = make(&mut x.vm, x.willow_player_pawn, "UnbasedChild");
        let hard_child = make(&mut x.vm, x.willow_player_pawn, "HardAttachChild");
        let interp_child = make(&mut x.vm, x.willow_player_pawn, "InterpChild");
        let skel_child = make(&mut x.vm, x.willow_player_pawn, "SkelChild");
        let skel_comp = make(&mut x.vm, x.object, "FakeSkelComp");

        for a in [parent, child1, grandchild, sib2, ext_child, unbased_child, hard_child, interp_child, skel_child] {
            set(&mut x.vm, a, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, a, "bCollideActors", Value::Bool(true)).unwrap();
        }
        // Parent moves (10, 20, 30) -> (110, 220, 330), delta = (+100, +200, +300).
        set(&mut x.vm, parent, "Location", vec_val(x.vector_sid, 10.0, 20.0, 30.0)).unwrap();
        set(&mut x.vm, ext_base, "Location", vec_val(x.vector_sid, 5.0, 5.0, 5.0)).unwrap();

        set(&mut x.vm, child1, "Location", vec_val(x.vector_sid, 15.0, 25.0, 35.0)).unwrap();
        set(&mut x.vm, child1, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, child1, "RelativeLocation", vec_val(x.vector_sid, 5.0, 5.0, 5.0)).unwrap();
        set(&mut x.vm, child1, "Attached", Value::array(vec![Value::Object(None), Value::Object(Some(grandchild))])).unwrap();

        set(&mut x.vm, grandchild, "Location", vec_val(x.vector_sid, 17.0, 27.0, 37.0)).unwrap();
        set(&mut x.vm, grandchild, "Base", Value::Object(Some(child1))).unwrap();
        set(&mut x.vm, grandchild, "RelativeLocation", vec_val(x.vector_sid, 2.0, 2.0, 2.0)).unwrap();

        set(&mut x.vm, sib2, "Location", vec_val(x.vector_sid, 18.0, 28.0, 38.0)).unwrap();
        set(&mut x.vm, sib2, "Base", Value::Object(Some(child1))).unwrap();
        set(&mut x.vm, sib2, "RelativeLocation", vec_val(x.vector_sid, 99.0, 99.0, 99.0)).unwrap();

        set(&mut x.vm, ext_child, "Location", vec_val(x.vector_sid, 20.0, 30.0, 40.0)).unwrap();
        set(&mut x.vm, ext_child, "Base", Value::Object(Some(ext_base))).unwrap();
        set(&mut x.vm, ext_child, "RelativeLocation", vec_val(x.vector_sid, 15.0, 25.0, 35.0)).unwrap();

        let sentinel_rel = vec_val(x.vector_sid, 7.0, 8.0, 9.0);
        set(&mut x.vm, unbased_child, "Location", vec_val(x.vector_sid, 1.0, 2.0, 3.0)).unwrap();
        set(&mut x.vm, unbased_child, "RelativeLocation", sentinel_rel.clone()).unwrap();

        set(&mut x.vm, hard_child, "Location", vec_val(x.vector_sid, 2.0, 3.0, 4.0)).unwrap();
        set(&mut x.vm, hard_child, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, hard_child, "bHardAttach", Value::Bool(true)).unwrap();
        set(&mut x.vm, hard_child, "RelativeLocation", sentinel_rel.clone()).unwrap();

        set(&mut x.vm, interp_child, "Location", vec_val(x.vector_sid, 3.0, 4.0, 5.0)).unwrap();
        set(&mut x.vm, interp_child, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, interp_child, "Physics", Value::Byte(3)).unwrap(); // PHYS_Interpolating in fx()
        set(&mut x.vm, interp_child, "RelativeLocation", sentinel_rel.clone()).unwrap();

        set(&mut x.vm, skel_child, "Location", vec_val(x.vector_sid, 4.0, 5.0, 6.0)).unwrap();
        set(&mut x.vm, skel_child, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, skel_child, "BaseSkelComponent", Value::Object(Some(skel_comp))).unwrap();
        set(&mut x.vm, skel_child, "RelativeLocation", sentinel_rel.clone()).unwrap();

        set(
            &mut x.vm,
            parent,
            "Attached",
            Value::array(vec![
                Value::Object(None),
                Value::Object(Some(child1)),
                Value::Object(Some(sib2)),
                Value::Object(Some(ext_child)),
                Value::Object(Some(unbased_child)),
                Value::Object(Some(hard_child)),
                Value::Object(Some(interp_child)),
                Value::Object(Some(skel_child)),
            ]),
        )
        .unwrap();

        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 110.0, 220.0, 330.0);
        let res = if use_no_fail {
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest.clone()])
        } else {
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()])
        }
        .unwrap()
        .ret;
        assert_eq!(res, Value::Bool(true));

        // Exactly one headless teleport log line per top-level move.
        assert_eq!(x.vm.log.len(), log_before + 1);
        assert_eq!(
            x.vm.log.last().map(String::as_str),
            Some(if use_no_fail { NO_FAIL_TELEPORT_HEADLESS_LINE } else { SET_LOCATION_HEADLESS_LINE })
        );

        // Locations and bJustTeleported on every moving node.
        for (actor, expected_loc) in [
            (parent, vec_val(x.vector_sid, 110.0, 220.0, 330.0)),
            (child1, vec_val(x.vector_sid, 115.0, 225.0, 335.0)),
            (grandchild, vec_val(x.vector_sid, 117.0, 227.0, 337.0)),
            (sib2, vec_val(x.vector_sid, 118.0, 228.0, 338.0)),
            (ext_child, vec_val(x.vector_sid, 120.0, 230.0, 340.0)),
            (unbased_child, vec_val(x.vector_sid, 101.0, 202.0, 303.0)),
            (hard_child, vec_val(x.vector_sid, 102.0, 203.0, 304.0)),
            (interp_child, vec_val(x.vector_sid, 103.0, 204.0, 305.0)),
            (skel_child, vec_val(x.vector_sid, 104.0, 205.0, 306.0)),
        ] {
            assert_eq!(get(&mut x.vm, actor, "Location").unwrap(), Some(expected_loc));
            assert_eq!(get(&mut x.vm, actor, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
        }

        // Attached children preserve their Base unchanged.
        assert_eq!(get(&mut x.vm, child1, "Base").unwrap(), Some(Value::Object(Some(parent))));
        assert_eq!(get(&mut x.vm, grandchild, "Base").unwrap(), Some(Value::Object(Some(child1))));
        assert_eq!(get(&mut x.vm, sib2, "Base").unwrap(), Some(Value::Object(Some(child1))));
        assert_eq!(get(&mut x.vm, ext_child, "Base").unwrap(), Some(Value::Object(Some(ext_base))));
        assert_eq!(get(&mut x.vm, unbased_child, "Base").unwrap(), Some(Value::Object(None)));
        assert_eq!(get(&mut x.vm, hard_child, "Base").unwrap(), Some(Value::Object(Some(parent))));
        assert_eq!(get(&mut x.vm, interp_child, "Base").unwrap(), Some(Value::Object(Some(parent))));
        assert_eq!(get(&mut x.vm, skel_child, "Base").unwrap(), Some(Value::Object(Some(parent))));

        // Eligible RelativeLocation recomputations reflect exact UE3 commit order:
        // - child1 (based on parent) observes parent's PRE-MOVE Location (10, 20, 30): (115, 225, 335) - (10, 20, 30).
        assert_eq!(
            get(&mut x.vm, child1, "RelativeLocation").unwrap(),
            Some(vec_val(x.vector_sid, 105.0, 205.0, 305.0))
        );
        // - grandchild (based on child1) observes child1's PRE-MOVE Location (15, 25, 35): (117, 227, 337) - (15, 25, 35).
        assert_eq!(
            get(&mut x.vm, grandchild, "RelativeLocation").unwrap(),
            Some(vec_val(x.vector_sid, 102.0, 202.0, 302.0))
        );
        // - sib2 (based on earlier moved sibling child1) observes child1's UPDATED Location (115, 225, 335).
        assert_eq!(
            get(&mut x.vm, sib2, "RelativeLocation").unwrap(),
            Some(vec_val(x.vector_sid, 3.0, 3.0, 3.0))
        );
        // - ext_child (based on stationary ext_base at (5, 5, 5)): (120, 230, 340) - (5, 5, 5).
        assert_eq!(
            get(&mut x.vm, ext_child, "RelativeLocation").unwrap(),
            Some(vec_val(x.vector_sid, 115.0, 225.0, 335.0))
        );

        // Ineligible children preserve RelativeLocation untouched.
        for actor in [unbased_child, hard_child, interp_child, skel_child] {
            assert_eq!(get(&mut x.vm, actor, "RelativeLocation").unwrap(), Some(sentinel_rel.clone()));
        }
    }
}

/// Decision `2026-12-05-122` (case d): after `BegunPlay`, static (`bStatic = true`) or immovable (`bMovable = false`)
/// attached children immediately return `false` with zero writes — skipping both their own `RelativeLocation` and
/// their nested `Attached` subtree — while the parent and movable siblings still commit.
#[test]
fn set_location_static_or_immovable_attached_child_skips_subtree_while_parent_moves() {
    for use_no_fail in [false, true] {
        let mut x = fx(ParityMode::Off);
        let wi = make(&mut x.vm, x.world_info, "WI");
        let mut actors = Actors::new(x.actor);
        actors.place_world_info(wi).unwrap();
        actors.begin_play();
        x.vm.add_service(actors).unwrap();
        enable_headless_no_geometry_teleport(&mut x.vm).unwrap();

        let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
        let parent = make(&mut x.vm, x.willow_player_pawn, "Parent");
        let static_child = make(&mut x.vm, x.willow_player_pawn, "StaticChild");
        let immovable_child = make(&mut x.vm, x.willow_player_pawn, "ImmovableChild");
        let nested_movable = make(&mut x.vm, x.willow_player_pawn, "NestedMovableUnderStatic");
        let movable_sib = make(&mut x.vm, x.willow_player_pawn, "MovableSibling");

        set(&mut x.vm, parent, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, parent, "Location", vec_val(x.vector_sid, 0.0, 0.0, 0.0)).unwrap();

        let orig_static = vec_val(x.vector_sid, 1.0, 2.0, 3.0);
        let orig_immov = vec_val(x.vector_sid, 4.0, 5.0, 6.0);
        let orig_nested = vec_val(x.vector_sid, 7.0, 8.0, 9.0);
        let orig_rel = vec_val(x.vector_sid, 42.0, 42.0, 42.0);

        set(&mut x.vm, static_child, "bStatic", Value::Bool(true)).unwrap();
        set(&mut x.vm, static_child, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, static_child, "Location", orig_static.clone()).unwrap();
        set(&mut x.vm, static_child, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, static_child, "RelativeLocation", orig_rel.clone()).unwrap();
        set(&mut x.vm, static_child, "Attached", Value::array(vec![Value::Object(Some(nested_movable))])).unwrap();

        set(&mut x.vm, nested_movable, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, nested_movable, "Location", orig_nested.clone()).unwrap();
        set(&mut x.vm, nested_movable, "Base", Value::Object(Some(static_child))).unwrap();
        set(&mut x.vm, nested_movable, "RelativeLocation", orig_rel.clone()).unwrap();

        set(&mut x.vm, immovable_child, "bMovable", Value::Bool(false)).unwrap();
        set(&mut x.vm, immovable_child, "Location", orig_immov.clone()).unwrap();
        set(&mut x.vm, immovable_child, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, immovable_child, "RelativeLocation", orig_rel.clone()).unwrap();

        set(&mut x.vm, movable_sib, "bMovable", Value::Bool(true)).unwrap();
        set(&mut x.vm, movable_sib, "Location", vec_val(x.vector_sid, 10.0, 10.0, 10.0)).unwrap();
        set(&mut x.vm, movable_sib, "Base", Value::Object(Some(parent))).unwrap();

        set(
            &mut x.vm,
            parent,
            "Attached",
            Value::array(vec![
                Value::Object(Some(static_child)),
                Value::Object(Some(immovable_child)),
                Value::Object(Some(movable_sib)),
            ]),
        )
        .unwrap();

        let dest = vec_val(x.vector_sid, 50.0, 60.0, 70.0);
        let res = if use_no_fail {
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest.clone()])
        } else {
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()])
        }
        .unwrap()
        .ret;
        assert_eq!(res, Value::Bool(true));

        // Parent and movable sibling moved.
        assert_eq!(get(&mut x.vm, parent, "Location").unwrap(), Some(dest));
        assert_eq!(get(&mut x.vm, parent, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
        assert_eq!(get(&mut x.vm, movable_sib, "Location").unwrap(), Some(vec_val(x.vector_sid, 60.0, 70.0, 80.0)));
        assert_eq!(get(&mut x.vm, movable_sib, "bJustTeleported").unwrap(), Some(Value::Bool(true)));

        // Static child, immovable child, and nested grandchild under static child received ZERO writes.
        for (actor, loc) in [
            (static_child, orig_static),
            (immovable_child, orig_immov),
            (nested_movable, orig_nested),
        ] {
            assert_eq!(get(&mut x.vm, actor, "Location").unwrap(), Some(loc));
            assert_eq!(get(&mut x.vm, actor, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
            assert_eq!(get(&mut x.vm, actor, "RelativeLocation").unwrap(), Some(orig_rel.clone()));
        }
    }
}

/// Decision `2026-12-05-122` (cases e & f): every attached-subtree preflight failure (descendant `Touching`, non-resident
/// child, non-resident `Base` on an eligible child, cycle, duplicate/diamond entry, colliding child without headless
/// teleport, colliding child with held geometry, non-finite child coordinate) leaves the parent AND earlier movable
/// siblings completely untouched (`counters`, `vm.log`, `Location`, `bJustTeleported`, `RelativeLocation`), and
/// `ParityMode::Reference` remains unbound.
#[test]
fn set_location_attached_preflight_failures_are_write_free() {
    let setup = |headless_on: bool, with_geom: bool| {
        let mut x = fx(ParityMode::Off);
        if with_geom {
            install_collision(&mut x.vm, Rc::new(WithGeometry)).unwrap();
        }
        if headless_on {
            enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
        }
        let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
        let parent = make(&mut x.vm, x.willow_player_pawn, "Parent");
        let good_sib = make(&mut x.vm, x.willow_player_pawn, "GoodSib");
        let bad_sib = make(&mut x.vm, x.willow_player_pawn, "BadSib");
        for a in [parent, good_sib, bad_sib] {
            set(&mut x.vm, a, "bMovable", Value::Bool(true)).unwrap();
        }
        set(&mut x.vm, parent, "Location", vec_val(x.vector_sid, 1.0, 2.0, 3.0)).unwrap();
        set(&mut x.vm, good_sib, "Location", vec_val(x.vector_sid, 4.0, 5.0, 6.0)).unwrap();
        set(&mut x.vm, good_sib, "Base", Value::Object(Some(parent))).unwrap();
        set(&mut x.vm, good_sib, "RelativeLocation", vec_val(x.vector_sid, 3.0, 3.0, 3.0)).unwrap();
        set(&mut x.vm, bad_sib, "Location", vec_val(x.vector_sid, 7.0, 8.0, 9.0)).unwrap();
        set(&mut x.vm, bad_sib, "Base", Value::Object(Some(parent))).unwrap();
        set(
            &mut x.vm,
            parent,
            "Attached",
            Value::array(vec![Value::Object(Some(good_sib)), Value::Object(Some(bad_sib))]),
        )
        .unwrap();
        (x, wpc, parent, good_sib, bad_sib)
    };

    let assert_unchanged = |x: &mut Fx, parent: ObjRef, good_sib: ObjRef, before: (u64, u64, u64, u64), log_before: usize| {
        assert_eq!(counters(&x.vm), before, "preflight refusal must write nothing");
        assert_eq!(x.vm.log.len(), log_before, "preflight refusal must log nothing");
        assert_eq!(get(&mut x.vm, parent, "Location").unwrap(), Some(vec_val(x.vector_sid, 1.0, 2.0, 3.0)));
        assert_eq!(get(&mut x.vm, parent, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
        assert_eq!(get(&mut x.vm, good_sib, "Location").unwrap(), Some(vec_val(x.vector_sid, 4.0, 5.0, 6.0)));
        assert_eq!(get(&mut x.vm, good_sib, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
        assert_eq!(get(&mut x.vm, good_sib, "RelativeLocation").unwrap(), Some(vec_val(x.vector_sid, 3.0, 3.0, 3.0)));
    };

    // 1. Descendant with non-empty `Touching` (`[None]` and `[Some(other)]`).
    for use_none in [true, false] {
        let (mut x, wpc, parent, good_sib, bad_sib) = setup(true, false);
        let touching = if use_none {
            Value::array(vec![Value::Object(None)])
        } else {
            Value::array(vec![Value::Object(Some(good_sib))])
        };
        set(&mut x.vm, bad_sib, "Touching", touching).unwrap();
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_UNTOUCH_NOT_READ
        ));
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.as_ref() == SET_LOCATION_UNTOUCH_NOT_READ
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // 2. Non-resident attached child (`alloc_stand_in`).
    {
        let (mut x, wpc, parent, good_sib, _bad_sib) = setup(true, false);
        let ghost = x
            .vm
            .space
            .alloc_stand_in(
                x.willow_player_pawn,
                "GhostChild",
                Origin::Default { class: x.willow_player_pawn },
            )
            .unwrap();
        set(
            &mut x.vm,
            parent,
            "Attached",
            Value::array(vec![Value::Object(Some(good_sib)), Value::Object(Some(ghost))]),
        )
        .unwrap();
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("has not loaded")
        ));
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("has not loaded")
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // 3. Non-resident `Base` on an eligible attached child.
    {
        let (mut x, wpc, parent, good_sib, bad_sib) = setup(true, false);
        let ghost_base = x
            .vm
            .space
            .alloc_stand_in(
                x.willow_player_pawn,
                "GhostBase",
                Origin::Default { class: x.willow_player_pawn },
            )
            .unwrap();
        set(&mut x.vm, bad_sib, "Base", Value::Object(Some(ghost_base))).unwrap();
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("has not loaded")
        ));
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead && n.what.contains("has not loaded")
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // 4. Cycle (`parent -> good_sib -> bad_sib -> parent`) and duplicate/diamond entry.
    for is_cycle in [true, false] {
        let (mut x, wpc, parent, good_sib, bad_sib) = setup(true, false);
        if is_cycle {
            set(&mut x.vm, bad_sib, "Attached", Value::array(vec![Value::Object(Some(parent))])).unwrap();
        } else {
            // Diamond: good_sib and bad_sib both attach shared_leaf.
            let shared_leaf = make(&mut x.vm, x.willow_player_pawn, "SharedLeaf");
            set(&mut x.vm, shared_leaf, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, good_sib, "Attached", Value::array(vec![Value::Object(Some(shared_leaf))])).unwrap();
            set(&mut x.vm, bad_sib, "Attached", Value::array(vec![Value::Object(Some(shared_leaf))])).unwrap();
        }
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()]),
            Err(VmError::Script { ref message, .. }) if message.contains("cycle or duplicate")
        ));
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::Script { ref message, .. }) if message.contains("cycle or duplicate")
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // 5. Colliding child without `HeadlessNoGeometryTeleport` (parent & good_sib are non-colliding, bad_sib collides).
    {
        let (mut x, wpc, parent, good_sib, bad_sib) = setup(false, false);
        set(&mut x.vm, bad_sib, "bCollideActors", Value::Bool(true)).unwrap();
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // 6. Colliding child with held geometry (`WithGeometry`) on `NoFailSetPawnLocation`, even with headless teleport ON!
    {
        let (mut x, wpc, parent, good_sib, bad_sib) = setup(true, true);
        set(&mut x.vm, bad_sib, "bCollideActors", Value::Bool(true)).unwrap();
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, 10.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // 7. Non-finite child `Location` (and `f32::MAX` overflow on `child.Location + delta`).
    for bad_x in [f32::NAN, f32::MAX] {
        let (mut x, wpc, parent, good_sib, bad_sib) = setup(true, false);
        set(&mut x.vm, bad_sib, "Location", vec_val(x.vector_sid, bad_x, 0.0, 0.0)).unwrap();
        let before = counters(&x.vm);
        let log_before = x.vm.log.len();
        let dest = vec_val(x.vector_sid, f32::MAX / 2.0, 20.0, 30.0);
        assert!(matches!(
            x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()]),
            Err(VmError::Script { .. })
        ));
        assert!(matches!(
            x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest]),
            Err(VmError::Script { .. })
        ));
        assert_unchanged(&mut x, parent, good_sib, before, log_before);
    }

    // (f) `ParityMode::Reference` remains unbound.
    let r = fx(ParityMode::Reference);
    assert!(!r.vm.is_bound(r.f_set_loc));
    assert!(!r.vm.is_bound(r.f_no_fail_loc));
}

/// Sol r1 regressions on PR #996 (`2026-12-05-122`):
/// (a) `f32` rounding propagation: root delta `+1.0`, child at `16_777_216.0` rounds to `16_777_216.0` (`child_delta == 0.0`),
///     so grandchild at `16_777_215.0` stays at `16_777_215.0` with matching `RelativeLocation = (-1.0, 0.0, 0.0)`;
/// (b) static / immovable attached child with `Location.X = NaN` after `BegunPlay` exits before reading `Location`,
///     letting the parent and movable sibling move cleanly with zero writes to the static/immovable child;
/// (c) acyclic 65-edge-deep `Attached` chain succeeds via iterative DFS stack in exact child-before-parent order.
#[test]
fn set_location_sol_r1_f32_child_delta_static_nan_and_deep_chain() {
    for use_no_fail in [false, true] {
        // (a) `f32` rounding displacement propagation from child to grandchild.
        {
            let mut x = fx(ParityMode::Off);
            enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
            let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
            let root = make(&mut x.vm, x.willow_player_pawn, "Root");
            let child = make(&mut x.vm, x.willow_player_pawn, "Child");
            let grandchild = make(&mut x.vm, x.willow_player_pawn, "Grandchild");
            for a in [root, child, grandchild] {
                set(&mut x.vm, a, "bMovable", Value::Bool(true)).unwrap();
            }
            set(&mut x.vm, root, "Location", vec_val(x.vector_sid, 0.0, 0.0, 0.0)).unwrap();
            set(&mut x.vm, child, "Location", vec_val(x.vector_sid, 16_777_216.0, 0.0, 0.0)).unwrap();
            set(&mut x.vm, child, "Base", Value::Object(Some(root))).unwrap();
            set(&mut x.vm, grandchild, "Location", vec_val(x.vector_sid, 16_777_215.0, 0.0, 0.0)).unwrap();
            set(&mut x.vm, grandchild, "Base", Value::Object(Some(child))).unwrap();
            set(&mut x.vm, root, "Attached", Value::array(vec![Value::Object(Some(child))])).unwrap();
            set(&mut x.vm, child, "Attached", Value::array(vec![Value::Object(Some(grandchild))])).unwrap();

            let dest = vec_val(x.vector_sid, 1.0, 0.0, 0.0);
            let res = if use_no_fail {
                x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(root)), dest.clone()])
            } else {
                x.vm.call(x.f_set_loc, Some(root), vec![dest.clone()])
            }
            .unwrap()
            .ret;
            assert_eq!(res, Value::Bool(true));
            assert_eq!(get(&mut x.vm, root, "Location").unwrap(), Some(dest));
            assert_eq!(
                get(&mut x.vm, child, "Location").unwrap(),
                Some(vec_val(x.vector_sid, 16_777_216.0, 0.0, 0.0))
            );
            assert_eq!(
                get(&mut x.vm, grandchild, "Location").unwrap(),
                Some(vec_val(x.vector_sid, 16_777_215.0, 0.0, 0.0))
            );
            assert_eq!(
                get(&mut x.vm, grandchild, "RelativeLocation").unwrap(),
                Some(vec_val(x.vector_sid, -1.0, 0.0, 0.0))
            );
        }

        // (b) Static and immovable attached children with `Location.X = NaN` after `BegunPlay` do not abort parent.
        {
            let mut x = fx(ParityMode::Off);
            let wi = make(&mut x.vm, x.world_info, "WI");
            let mut actors = Actors::new(x.actor);
            actors.place_world_info(wi).unwrap();
            actors.begin_play();
            x.vm.add_service(actors).unwrap();
            enable_headless_no_geometry_teleport(&mut x.vm).unwrap();

            let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
            let parent = make(&mut x.vm, x.willow_player_pawn, "Parent");
            let static_nan = make(&mut x.vm, x.willow_player_pawn, "StaticNaN");
            let immov_nan = make(&mut x.vm, x.willow_player_pawn, "ImmovNaN");
            let movable_sib = make(&mut x.vm, x.willow_player_pawn, "MovableSib");

            set(&mut x.vm, parent, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, parent, "Location", vec_val(x.vector_sid, 1.0, 2.0, 3.0)).unwrap();

            set(&mut x.vm, static_nan, "bStatic", Value::Bool(true)).unwrap();
            set(&mut x.vm, static_nan, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, static_nan, "Location", vec_val(x.vector_sid, f32::NAN, 0.0, 0.0)).unwrap();

            set(&mut x.vm, immov_nan, "bMovable", Value::Bool(false)).unwrap();
            set(&mut x.vm, immov_nan, "Location", vec_val(x.vector_sid, f32::NAN, 0.0, 0.0)).unwrap();

            set(&mut x.vm, movable_sib, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, movable_sib, "Location", vec_val(x.vector_sid, 5.0, 6.0, 7.0)).unwrap();

            set(
                &mut x.vm,
                parent,
                "Attached",
                Value::array(vec![
                    Value::Object(Some(static_nan)),
                    Value::Object(Some(immov_nan)),
                    Value::Object(Some(movable_sib)),
                ]),
            )
            .unwrap();

            let dest = vec_val(x.vector_sid, 11.0, 22.0, 33.0);
            let res = if use_no_fail {
                x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(parent)), dest.clone()])
            } else {
                x.vm.call(x.f_set_loc, Some(parent), vec![dest.clone()])
            }
            .unwrap()
            .ret;
            assert_eq!(res, Value::Bool(true));
            assert_eq!(get(&mut x.vm, parent, "Location").unwrap(), Some(dest));
            assert_eq!(get(&mut x.vm, parent, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
            assert_eq!(
                get(&mut x.vm, movable_sib, "Location").unwrap(),
                Some(vec_val(x.vector_sid, 15.0, 26.0, 37.0))
            );
            assert_eq!(get(&mut x.vm, static_nan, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
            assert_eq!(get(&mut x.vm, immov_nan, "bJustTeleported").unwrap(), Some(Value::Bool(false)));
        }

        // (c) Acyclic 65-edge-deep `Attached` chain succeeds in exact child-before-parent post-order.
        {
            let mut x = fx(ParityMode::Off);
            enable_headless_no_geometry_teleport(&mut x.vm).unwrap();
            let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
            let root = make(&mut x.vm, x.willow_player_pawn, "ChainRoot");
            set(&mut x.vm, root, "bMovable", Value::Bool(true)).unwrap();
            set(&mut x.vm, root, "Location", vec_val(x.vector_sid, 0.0, 0.0, 0.0)).unwrap();

            let mut chain = Vec::with_capacity(65);
            let mut prev = root;
            for i in 0..65usize {
                let node = make(&mut x.vm, x.willow_player_pawn, &format!("Deep{i}"));
                set(&mut x.vm, node, "bMovable", Value::Bool(true)).unwrap();
                set(&mut x.vm, node, "Location", vec_val(x.vector_sid, (i + 1) as f32, 0.0, 0.0)).unwrap();
                set(&mut x.vm, node, "Base", Value::Object(Some(prev))).unwrap();
                set(&mut x.vm, prev, "Attached", Value::array(vec![Value::Object(Some(node))])).unwrap();
                chain.push(node);
                prev = node;
            }

            let dest = vec_val(x.vector_sid, 10.0, 0.0, 0.0);
            let res = if use_no_fail {
                x.vm.call(x.f_no_fail_loc, Some(wpc), vec![Value::Object(Some(root)), dest.clone()])
            } else {
                x.vm.call(x.f_set_loc, Some(root), vec![dest.clone()])
            }
            .unwrap()
            .ret;
            assert_eq!(res, Value::Bool(true));
            assert_eq!(get(&mut x.vm, root, "Location").unwrap(), Some(dest));
            assert_eq!(get(&mut x.vm, root, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
            for (i, &node) in chain.iter().enumerate() {
                assert_eq!(
                    get(&mut x.vm, node, "Location").unwrap(),
                    Some(vec_val(x.vector_sid, (i + 11) as f32, 0.0, 0.0))
                );
                assert_eq!(get(&mut x.vm, node, "bJustTeleported").unwrap(), Some(Value::Bool(true)));
                // Every child observes its parent's PRE-MOVE Location (`i`), so `(i + 11) - i == 11.0`.
                assert_eq!(
                    get(&mut x.vm, node, "RelativeLocation").unwrap(),
                    Some(vec_val(x.vector_sid, 11.0, 0.0, 0.0))
                );
            }
        }
    }
}

/// Pre-Sol audit regression: runtime `ClearAllStatusEffects` preflight uses `is_bound_unaudited` (zero
/// `native_shadows()` pollution for bound `NotifySkillEvent` and `ReactToPrimaryStatusEffect`) and preserves
/// `VmError::StepLimit` from `Vm::check_call` without turning it into `VmError::Script`.
#[test]
fn clear_all_status_effects_preflight_keeps_zero_shadows_and_preserves_step_limit() {
    let mut x = fx(ParityMode::Off);
    let f_nse = x.vm.find_function("WillowGame.SkillEffectManager.NotifySkillEvent").unwrap();
    x.vm.register_native_for(f_nse, Rc::new(|_| Ok(Value::None))).unwrap();
    let f_rt = x.vm.find_function("WillowGame.TestReactTarget.ReactToPrimaryStatusEffect").unwrap();
    x.vm.register_native_for(f_rt, Rc::new(|_| Ok(Value::None))).unwrap();
    x.vm.audit_native_shadows();

    let wi = make(&mut x.vm, x.world_info, "WI");
    let gi = make(&mut x.vm, x.game_info, "GI");
    let mgr = make(&mut x.vm, x.skill_mgr, "SkillMgr");
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Maya");
    let comp = make(&mut x.vm, x.status_comp, "Comp");
    let fire = make(&mut x.vm, x.status_effect_def, "Fire");
    let react = make(&mut x.vm, x.react_target, "React");

    set(&mut x.vm, wi, "Game", Value::Object(Some(gi))).unwrap();
    set(&mut x.vm, gi, "GlobalSkillManager", Value::Object(Some(mgr))).unwrap();
    set(&mut x.vm, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    set(&mut x.vm, comp, "Owner", Value::Object(Some(pawn))).unwrap();
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(Some(react))).unwrap();
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap();

    let active = Value::array(vec![Value::structure(x.active_effect_sid, vec![Value::Object(Some(fire))])]);
    set(&mut x.vm, comp, "ActiveStatusEffects", active.clone()).unwrap();
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(Some(fire))).unwrap();

    // 1. Running ClearAllStatusEffects with bound NotifySkillEvent + ReactToPrimaryStatusEffect adds 0 shadows.
    x.vm.call(x.f_clear_status, Some(comp), vec![]).unwrap();
    assert!(x.vm.native_shadows().is_empty(), "shadows: {:?}", x.vm.native_shadows());

    // 2. Exhausted step limit during NotifySkillEvent preflight returns VmError::StepLimit (not Script), 0 writes.
    set(&mut x.vm, comp, "ActiveStatusEffects", active).unwrap();
    set(&mut x.vm, comp, "bStatusEffectsCleared", Value::Bool(false)).unwrap();
    let saved_limit = x.vm.limits.step_limit;
    x.vm.limits.step_limit = 1; // 1 step for ClearAllStatusEffects entry; NotifySkillEvent check_call hits StepLimit.
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::StepLimit)
    ));
    assert_eq!(counters(&x.vm), before);

    // 3. Exhausted step limit during ReactToPrimaryStatusEffect preflight returns VmError::StepLimit, 0 writes.
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![])).unwrap();
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(Some(fire))).unwrap();
    let before = counters(&x.vm);
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::StepLimit)
    ));
    assert_eq!(counters(&x.vm), before);
    x.vm.limits.step_limit = saved_limit;
}

/// Sol r1 findings 2 & 3 regressions for `StatusEffectsComponent.ClearAllStatusEffects`:
/// 1. Unbound native `OnDurationEnd` `ApplyBehavior` refuses write-free BEFORE clearing `ActiveEffectSounds` or
///    logging `CLEAR_STATUS_SOUNDS_HEADLESS_LINE`.
/// 2. Production `SkillEffectManager.NotifySkillEvent` (`skill_event::register`) refuses write-free BEFORE clearing
///    `ActiveEffectSounds` or logging when `ActiveSkills` holds an unloaded skill (`NotRead`) or when
///    `DeferredSkillActivationList` is non-empty (`NotPorted`).
/// 3. Live post-callback teardown re-reads `LastPrimaryStatusEffect` and `OwnerTarget` after `OnDurationEnd` runs:
///    - when a callback sets `LastPrimaryStatusEffect` (initially `None`) and switches `OwnerTarget`, the final step
///      clears `LastPrimaryStatusEffect` and invokes `ReactToPrimaryStatusEffect(None)` on the new `OwnerTarget`;
///    - when a callback sets `LastPrimaryStatusEffect` and switches `OwnerTarget` to an unbound target, the post-
///      callback refusal carries the `"stopped after partial writes"` prefix.
#[test]
fn clear_all_status_effects_write_free_behavior_and_skill_event_preflight_and_live_final_teardown() {
    use ow_vm::api::NativePack;

    let mut x = fx(ParityMode::Off);
    ow_behavior::kernel::natives::Pack.register(&mut x.vm).unwrap();
    enable_headless_presentation(&mut x.vm).unwrap();

    // Build a SkillEffectManager subclass declaring the production `skill_event` properties.
    let dummy_field = vec![decl(&mut x.vm, "Dummy", PropKind::Int)];
    let deferred_sid = x
        .vm
        .space
        .classes
        .define_struct(crate::skill_event::DEFERRED_ACTIVATION_STRUCT, None, dummy_field)
        .unwrap();
    let skill_props = vec![
        decl(&mut x.vm, "SkillInstigator", PropKind::Object { class: x.object }),
        decl(&mut x.vm, "Definition", PropKind::Object { class: x.object }),
    ];
    let skill_cls = def_class(&mut x.vm, "Test.ActiveSkill", x.object, skill_props);
    let prod_mgr_props = vec![
        decl(&mut x.vm, "bAllowSkillActivation", PropKind::Bool),
        decl(
            &mut x.vm,
            "ActiveSkills",
            PropKind::Array(Box::new(PropKind::Object { class: x.object })),
        ),
        decl(
            &mut x.vm,
            "DeferredSkillActivationList",
            PropKind::Array(Box::new(PropKind::Struct(deferred_sid))),
        ),
    ];
    let prod_mgr_cls = def_class(&mut x.vm, "Test.ProdSkillEffectManager", x.skill_mgr, prod_mgr_props);
    crate::skill_event::register(&mut x.vm).unwrap();

    let wi = make(&mut x.vm, x.world_info, "WI_S2");
    let gi = make(&mut x.vm, x.game_info, "GI_S2");
    let mgr = make(&mut x.vm, prod_mgr_cls, "ProdMgr");
    let wpc = make(&mut x.vm, x.willow_player_controller, "WPC_S2");
    let pawn = make(&mut x.vm, x.willow_player_pawn, "Pawn_S2");
    let comp = make(&mut x.vm, x.status_comp, "Comp_S2");
    let sound_obj = make(&mut x.vm, x.object, "Sound_S2");
    let fire = make(&mut x.vm, x.status_effect_def, "Fire_S2");
    let beh_unbound = make(&mut x.vm, x.behavior_cls, "BehUnbound");

    set(&mut x.vm, wi, "Game", Value::Object(Some(gi))).unwrap();
    set(&mut x.vm, gi, "GlobalSkillManager", Value::Object(Some(mgr))).unwrap();
    set(&mut x.vm, wpc, "WorldInfo", Value::Object(Some(wi))).unwrap();
    set(&mut x.vm, pawn, "Controller", Value::Object(Some(wpc))).unwrap();
    set(&mut x.vm, comp, "Owner", Value::Object(Some(pawn))).unwrap();
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap();
    set(
        &mut x.vm,
        fire,
        "OnDurationEnd",
        Value::array(vec![Value::Object(Some(beh_unbound))]),
    )
    .unwrap();
    let active_row = Value::structure(x.active_effect_sid, vec![Value::Object(Some(fire))]);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![active_row.clone()])).unwrap();
    set(
        &mut x.vm,
        comp,
        "ActiveEffectSounds",
        Value::array(vec![Value::Object(Some(sound_obj))]),
    )
    .unwrap();

    // 1. Unbound native `OnDurationEnd` ApplyBehavior -> NotPorted BEFORE any write or sound-skip log!
    let before = counters(&x.vm);
    let log_before = x.vm.log.len();
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before, "unbound ApplyBehavior must refuse write-free");
    assert_eq!(x.vm.log.len(), log_before, "sound-skip must not log before preflight passes");
    assert_eq!(
        get(&mut x.vm, comp, "ActiveEffectSounds").unwrap(),
        Some(Value::array(vec![Value::Object(Some(sound_obj))]))
    );

    // Clear OnDurationEnd so we isolate production `NotifySkillEvent` preflight refusals.
    set(&mut x.vm, fire, "OnDurationEnd", Value::array(vec![])).unwrap();

    // 2a. Production NotifySkillEvent with an unloaded active skill -> NotRead write-free, zero logs!
    let cold_skill = x
        .vm
        .space
        .alloc_stand_in(skill_cls, "ColdSkill", Origin::Default { class: skill_cls })
        .unwrap();
    set(&mut x.vm, mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(cold_skill))])).unwrap();
    let before = counters(&x.vm);
    let log_before = x.vm.log.len();
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotRead
    ));
    assert_eq!(counters(&x.vm), before, "unloaded active skill must refuse write-free");
    assert_eq!(x.vm.log.len(), log_before);
    assert_eq!(
        get(&mut x.vm, comp, "ActiveEffectSounds").unwrap(),
        Some(Value::array(vec![Value::Object(Some(sound_obj))]))
    );

    // 2b. Production NotifySkillEvent with non-empty DeferredSkillActivationList -> NotPorted write-free, zero logs!
    set(&mut x.vm, mgr, "ActiveSkills", Value::array(vec![])).unwrap();
    let deferred_row = Value::structure(deferred_sid, vec![Value::Int(1)]);
    set(&mut x.vm, mgr, "DeferredSkillActivationList", Value::array(vec![deferred_row])).unwrap();
    let before = counters(&x.vm);
    let log_before = x.vm.log.len();
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::NotYet(n)) if n.missing == Missing::NotPorted
    ));
    assert_eq!(counters(&x.vm), before, "non-empty deferred queue must refuse write-free");
    assert_eq!(x.vm.log.len(), log_before);
    assert_eq!(
        get(&mut x.vm, comp, "ActiveEffectSounds").unwrap(),
        Some(Value::array(vec![Value::Object(Some(sound_obj))]))
    );

    // Clear deferred queue and verify live post-callback LastPrimaryStatusEffect / OwnerTarget teardown (Finding 3).
    set(&mut x.vm, mgr, "DeferredSkillActivationList", Value::array(vec![])).unwrap();

    let react_calls: Rc<RefCell<Vec<(ObjRef, Option<ObjRef>)>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let calls = Rc::clone(&react_calls);
        let f_rt = x
            .vm
            .find_function("WillowGame.TestReactTarget.ReactToPrimaryStatusEffect")
            .unwrap();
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
    }

    let react_old = make(&mut x.vm, x.react_target, "ReactOld");
    let react_new = make(&mut x.vm, x.react_target, "ReactNew");
    let plain_unbound = make(&mut x.vm, x.object, "PlainUnboundTarget");
    let next_target: Rc<RefCell<ObjRef>> = Rc::new(RefCell::new(react_new));

    // Bind `Behavior_StatusEnd.ApplyBehavior` so OnDurationEnd populates LastPrimaryStatusEffect (initially None)
    // and switches OwnerTarget to `*next_target` during commit.
    {
        let target_cell = Rc::clone(&next_target);
        let f_ab = x
            .vm
            .find_method(x.behavior_cls, "ApplyBehavior", None)
            .unwrap()
            .expect("Behavior_StatusEnd.ApplyBehavior");
        x.vm.register_native_for(
            f_ab,
            Rc::new(move |c| {
                let p_lp = c.vm.space.prop(c.vm.space.heap.get(comp)?.class, "LastPrimaryStatusEffect").unwrap();
                let p_ot = c.vm.space.prop(c.vm.space.heap.get(comp)?.class, "OwnerTarget").unwrap();
                c.vm.space.write(comp, PropAddr::scalar(p_lp), Value::Object(Some(fire)))?;
                let tgt = *target_cell.borrow();
                c.vm.space.write(comp, PropAddr::scalar(p_ot), Value::Object(Some(tgt)))?;
                Ok(Value::None)
            }),
        )
        .unwrap();
    }

    // 3a. Initially LastPrimaryStatusEffect == None and OwnerTarget == react_old; callback sets LastPrimaryStatusEffect
    //     and switches OwnerTarget to react_new -> teardown clears LastPrimaryStatusEffect and notifies react_new only!
    set(&mut x.vm, fire, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh_unbound))])).unwrap();
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(Some(react_old))).unwrap();
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(None)).unwrap();
    x.vm.call(x.f_clear_status, Some(comp), vec![]).unwrap();
    assert_eq!(get(&mut x.vm, comp, "LastPrimaryStatusEffect").unwrap(), Some(Value::Object(None)));
    assert_eq!(
        *react_calls.borrow(),
        vec![(react_new, None)],
        "teardown must invoke ReactToPrimaryStatusEffect(None) on live post-callback OwnerTarget"
    );

    // 3b. Callback sets LastPrimaryStatusEffect and switches OwnerTarget to unbound target -> NotRead WITH partial-writes prefix!
    *next_target.borrow_mut() = plain_unbound;
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![active_row])).unwrap();
    set(&mut x.vm, comp, "OwnerTarget", Value::Object(Some(react_old))).unwrap();
    set(&mut x.vm, comp, "LastPrimaryStatusEffect", Value::Object(None)).unwrap();
    let err = x.vm.call(x.f_clear_status, Some(comp), vec![]).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(
                n.what.starts_with("stopped after partial writes"),
                "post-callback teardown refusal must carry partial-writes prefix, got: {}",
                n.what
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }
}

/// Sol r2 findings 1–3 regressions for `StatusEffectsComponent.ClearAllStatusEffects`:
/// 1. Missing behavior kernel (`ow_behavior::kernel::natives::Pack` not registered) with a bound `OnDurationEnd`
///    behavior and non-empty `ActiveEffectSounds` refuses write-free in preflight with `Missing::LayerAbsent`,
///    emitting 0 writes and 0 sound-skip logs and leaving `ActiveEffectSounds` intact.
/// 2. Callback (`OnDurationEnd`) populating initially empty `ActiveEmitters` and `ActiveEffectSounds`: final
///    teardown re-checks live arrays and clears both to `[]` while setting `bStatusEffectsCleared = true`.
/// 3. Callback (`OnDurationEnd`) removing the last active effect of a tracked `StatusEffectType` before
///    `ClearDenStats` runs: live post-callback den cleanup skips decrementing the den and does not fire
///    `DenStatRemoved`; conversely, a post-callback den refusal preserves the `"stopped after partial writes"` prefix.
#[test]
fn clear_all_status_effects_missing_kernel_preflight_callback_arrays_and_live_den_cleanup() {
    use ow_vm::api::NativePack;

    // 1. Missing behavior kernel with bound `ApplyBehavior` and active sounds -> LayerAbsent, 0 writes, 0 logs!
    let mut x = fx(ParityMode::Off);
    enable_headless_presentation(&mut x.vm).unwrap();
    let f_ab = x
        .vm
        .find_method(x.behavior_cls, "ApplyBehavior", None)
        .unwrap()
        .expect("Behavior_StatusEnd.ApplyBehavior");
    x.vm.register_native_for(f_ab, Rc::new(|_| Ok(Value::None))).unwrap();

    let comp = make(&mut x.vm, x.status_comp, "CompNoKernel");
    let sound = make(&mut x.vm, x.object, "SoundNoKernel");
    let fire = make(&mut x.vm, x.status_effect_def, "FireNoKernel");
    let beh = make(&mut x.vm, x.behavior_cls, "BehNoKernel");
    set(&mut x.vm, fire, "StatusEffectType", Value::Byte(1)).unwrap();
    set(&mut x.vm, fire, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh))])).unwrap();
    let fire_row = Value::structure(x.active_effect_sid, vec![Value::Object(Some(fire))]);
    set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![fire_row])).unwrap();
    set(&mut x.vm, comp, "ActiveEffectSounds", Value::array(vec![Value::Object(Some(sound))])).unwrap();

    let before = counters(&x.vm);
    let log_before = x.vm.log.len();
    assert!(matches!(
        x.vm.call(x.f_clear_status, Some(comp), vec![]),
        Err(VmError::NotYet(n)) if matches!(n.missing, Missing::LayerAbsent(_))
    ));
    assert_eq!(counters(&x.vm), before, "missing behavior kernel must refuse write-free");
    assert_eq!(x.vm.log.len(), log_before, "sound-skip must not log when behavior kernel is absent");
    assert_eq!(
        get(&mut x.vm, comp, "ActiveEffectSounds").unwrap(),
        Some(Value::array(vec![Value::Object(Some(sound))]))
    );

    // 2 & 3. Install behavior kernel and test callback-added arrays + callback-removed status effect den cleanup!
    let mut x2 = fx(ParityMode::Off);
    ow_behavior::kernel::natives::Pack.register(&mut x2.vm).unwrap();

    // Aspect class with a recording native `DenStatRemoved(Pawn)` to confirm whether it fired.
    let aspect_cls = def_class(&mut x2.vm, "Test.LiveDenAspect", x2.object, vec![]);
    let p_pawn = PropertyDecl::new(x2.vm.space.names.intern("Pawn"), PropKind::Object { class: x2.object });
    let den_removed_decl = FunctionDecl::native(
        ObjectPath::parse("Test.LiveDenAspect.DenStatRemoved").unwrap(),
        "LiveDenAspect.DenStatRemoved(Object)",
    )
    .with_owner(aspect_cls)
    .with_params(vec![p_pawn]);
    let f_den_rm = x2.vm.declare_function(den_removed_decl).unwrap();
    x2.vm.declare_method(aspect_cls, "DenStatRemoved", None, f_den_rm).unwrap();
    let den_calls: Rc<RefCell<Vec<ObjRef>>> = Rc::new(RefCell::new(Vec::new()));
    {
        let log = Rc::clone(&den_calls);
        x2.vm
            .register_native_for(
                f_den_rm,
                Rc::new(move |c| {
                    log.borrow_mut().push(c.this.unwrap());
                    Ok(Value::None)
                }),
            )
            .unwrap();
    }

    let ai = make(&mut x2.vm, x2.willow_ai_pawn, "LiveAI");
    let mind = make(&mut x2.vm, x2.willow_mind, "LiveMind");
    let ai_comp = make(&mut x2.vm, x2.status_comp, "LiveComp");
    let den_burn = make(&mut x2.vm, x2.pop_den, "BurnDen");
    let den_shock = make(&mut x2.vm, x2.pop_den, "ShockDen");
    let aspect = make(&mut x2.vm, aspect_cls, "LiveAspect");
    let burn_def = make(&mut x2.vm, x2.status_effect_def, "LiveBurn");
    let shock_def = make(&mut x2.vm, x2.status_effect_def, "LiveShock");
    let beh_cb = make(&mut x2.vm, x2.behavior_cls, "BehCb");
    let added_emitter = make(&mut x2.vm, x2.object, "CbEmitter");
    let added_sound = make(&mut x2.vm, x2.object, "CbSound");

    set(&mut x2.vm, burn_def, "StatusEffectType", Value::Byte(1)).unwrap(); // Burn -> EDenStat 2
    set(&mut x2.vm, shock_def, "StatusEffectType", Value::Byte(3)).unwrap(); // Shock -> EDenStat 4
    set(&mut x2.vm, burn_def, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh_cb))])).unwrap();

    set(&mut x2.vm, mind, "PopulationOpportunityIndex", Value::Int(7)).unwrap();
    set(&mut x2.vm, ai, "MyWillowMind", Value::Object(Some(mind))).unwrap();
    set(&mut x2.vm, ai_comp, "Owner", Value::Object(Some(ai))).unwrap();
    set(&mut x2.vm, den_burn, "TrackedStat", Value::Byte(2)).unwrap();
    set(&mut x2.vm, den_burn, "StatValue", Value::Int(5)).unwrap();
    set(&mut x2.vm, den_burn, "Aspect", Value::Object(Some(aspect))).unwrap();
    set(&mut x2.vm, den_shock, "TrackedStat", Value::Byte(4)).unwrap();
    set(&mut x2.vm, den_shock, "StatValue", Value::Int(i32::MIN)).unwrap();
    set(
        &mut x2.vm,
        den_burn,
        "SharedThreatDens",
        Value::array(vec![Value::Object(Some(den_shock))]),
    )
    .unwrap();
    crate::reset_ai::population_master(&mut x2.vm)
        .unwrap()
        .borrow_mut()
        .set_opportunity(7, den_burn);

    let burn_row = Value::structure(x2.active_effect_sid, vec![Value::Object(Some(burn_def))]);
    let shock_row = Value::structure(x2.active_effect_sid, vec![Value::Object(Some(shock_def))]);
    let cb_next_active: Rc<RefCell<Value>> = Rc::new(RefCell::new(Value::array(vec![])));
    {
        let next_active = Rc::clone(&cb_next_active);
        let f_ab2 = x2
            .vm
            .find_method(x2.behavior_cls, "ApplyBehavior", None)
            .unwrap()
            .expect("Behavior_StatusEnd.ApplyBehavior");
        x2.vm
            .register_native_for(
                f_ab2,
                Rc::new(move |c| {
                    let cls = c.vm.space.heap.get(ai_comp)?.class;
                    let p_act = c.vm.space.prop(cls, "ActiveStatusEffects").unwrap();
                    let p_em = c.vm.space.prop(cls, "ActiveEmitters").unwrap();
                    let p_snd = c.vm.space.prop(cls, "ActiveEffectSounds").unwrap();
                    // Finding 2: populate initially empty ActiveEmitters and ActiveEffectSounds during callback.
                    c.vm.space
                        .write(ai_comp, PropAddr::scalar(p_em), Value::array(vec![Value::Object(Some(added_emitter))]))?;
                    c.vm.space
                        .write(ai_comp, PropAddr::scalar(p_snd), Value::array(vec![Value::Object(Some(added_sound))]))?;
                    // Finding 3: mutate ActiveStatusEffects during callback.
                    let replacement = next_active.borrow().clone();
                    c.vm.space.write(ai_comp, PropAddr::scalar(p_act), replacement)?;
                    Ok(Value::None)
                }),
            )
            .unwrap();
    }

    // 2 + 3a: Callback adds to initially empty ActiveEmitters/ActiveEffectSounds AND removes the last Burn effect.
    set(&mut x2.vm, ai_comp, "ActiveStatusEffects", Value::array(vec![burn_row.clone()])).unwrap();
    set(&mut x2.vm, ai_comp, "ActiveEmitters", Value::array(vec![])).unwrap();
    set(&mut x2.vm, ai_comp, "ActiveEffectSounds", Value::array(vec![])).unwrap();
    x2.vm.call(x2.f_clear_status, Some(ai_comp), vec![]).unwrap();
    assert_eq!(get(&mut x2.vm, ai_comp, "ActiveStatusEffects").unwrap(), Some(Value::array(vec![])));
    assert_eq!(
        get(&mut x2.vm, ai_comp, "ActiveEmitters").unwrap(),
        Some(Value::array(vec![])),
        "callback-added ActiveEmitters entries must be cleared by final teardown"
    );
    assert_eq!(
        get(&mut x2.vm, ai_comp, "ActiveEffectSounds").unwrap(),
        Some(Value::array(vec![])),
        "callback-added ActiveEffectSounds entries must be cleared by final teardown"
    );
    assert_eq!(get(&mut x2.vm, ai_comp, "bStatusEffectsCleared").unwrap(), Some(Value::Bool(true)));
    assert_eq!(
        get(&mut x2.vm, den_burn, "StatValue").unwrap(),
        Some(Value::Int(5)),
        "removing the last Burn effect in OnDurationEnd must skip decrementing BurnDen"
    );
    assert!(
        den_calls.borrow().is_empty(),
        "DenStatRemoved must not fire after OnDurationEnd removed the last effect of that type"
    );

    // Aspect class with an UNBOUND native `DenStatRemoved(Pawn)` to verify post-callback `NotYet` partial-writes marking.
    let unbound_aspect_cls = def_class(&mut x2.vm, "Test.UnboundLiveDenAspect", x2.object, vec![]);
    let p_pawn2 = PropertyDecl::new(x2.vm.space.names.intern("Pawn"), PropKind::Object { class: x2.object });
    let unbound_den_decl = FunctionDecl::native(
        ObjectPath::parse("Test.UnboundLiveDenAspect.DenStatRemoved").unwrap(),
        "UnboundLiveDenAspect.DenStatRemoved(Object)",
    )
    .with_owner(unbound_aspect_cls)
    .with_params(vec![p_pawn2]);
    let f_unbound_den_rm = x2.vm.declare_function(unbound_den_decl).unwrap();
    x2.vm
        .declare_method(unbound_aspect_cls, "DenStatRemoved", None, f_unbound_den_rm)
        .unwrap();
    let unbound_aspect = make(&mut x2.vm, unbound_aspect_cls, "UnboundAspect");

    // 3b: Callback replaces Burn with Shock whose shared den has an unbound DenStatRemoved aspect ->
    //     post-callback `NotYet(NotPorted)` carries `"stopped after partial writes"` prefix!
    set(&mut x2.vm, den_shock, "StatValue", Value::Int(5)).unwrap();
    set(&mut x2.vm, den_shock, "Aspect", Value::Object(Some(unbound_aspect))).unwrap();
    *cb_next_active.borrow_mut() = Value::array(vec![shock_row.clone()]);
    set(&mut x2.vm, ai_comp, "ActiveStatusEffects", Value::array(vec![burn_row.clone()])).unwrap();
    let err = x2.vm.call(x2.f_clear_status, Some(ai_comp), vec![]).unwrap_err();
    match err {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(
                n.what.starts_with("stopped after partial writes"),
                "post-callback den refusal must carry partial-writes prefix, got: {}",
                n.what
            );
        }
        other => panic!("expected NotYet after partial writes, got {other:?}"),
    }

    // 3c: Callback replaces Burn with Shock whose shared den is at i32::MIN -> refuses with underflow!
    set(&mut x2.vm, den_shock, "Aspect", Value::Object(None)).unwrap();
    set(&mut x2.vm, den_shock, "StatValue", Value::Int(i32::MIN)).unwrap();
    set(&mut x2.vm, ai_comp, "ActiveEmitters", Value::array(vec![])).unwrap();
    set(&mut x2.vm, ai_comp, "ActiveEffectSounds", Value::array(vec![])).unwrap();
    *cb_next_active.borrow_mut() = Value::array(vec![shock_row]);
    set(&mut x2.vm, ai_comp, "ActiveStatusEffects", Value::array(vec![burn_row])).unwrap();
    assert!(matches!(
        x2.vm.call(x2.f_clear_status, Some(ai_comp), vec![]),
        Err(VmError::Script { message, .. }) if message.contains("underflow")
    ));
}

/// Sol r4 regression: commit step 3 in `ClearAllStatusEffects` must check live `Owner` BEFORE scanning
/// `ActiveStatusEffects` definitions for den stats. When `OnDurationEnd` inserts an effect whose
/// `StatusEffectDefinition` is an unloaded stand-in handle onto a player-owned or ownerless component, step 3 skips
/// den-specific definition reads and step 4 clears `ActiveStatusEffects` cleanly without returning `NotRead`.
#[test]
fn clear_all_status_effects_non_ai_owner_skips_live_den_def_reads_on_unloaded_callback_effect() {
    use ow_vm::api::NativePack;

    for is_player_owned in [true, false] {
        let mut x = fx(ParityMode::Off);
        ow_behavior::kernel::natives::Pack.register(&mut x.vm).unwrap();

        let comp = make(&mut x.vm, x.status_comp, "NonAiComp");
        let owner_opt = if is_player_owned {
            Some(make(&mut x.vm, x.willow_player_pawn, "PlayerOwner"))
        } else {
            None
        };
        set(&mut x.vm, comp, "Owner", Value::Object(owner_opt)).unwrap();

        let burn_def = make(&mut x.vm, x.status_effect_def, "InitialBurn");
        let beh_cb = make(&mut x.vm, x.behavior_cls, "InsertUnloadedBeh");
        let unloaded_def = x
            .vm
            .space
            .alloc_stand_in(
                x.status_effect_def,
                "UnloadedCbEffectDef",
                Origin::Default { class: x.status_effect_def },
            )
            .unwrap();

        set(&mut x.vm, burn_def, "StatusEffectType", Value::Byte(1)).unwrap();
        set(&mut x.vm, burn_def, "OnDurationEnd", Value::array(vec![Value::Object(Some(beh_cb))])).unwrap();
        let burn_row = Value::structure(x.active_effect_sid, vec![Value::Object(Some(burn_def))]);
        let unloaded_row = Value::structure(x.active_effect_sid, vec![Value::Object(Some(unloaded_def))]);
        set(&mut x.vm, comp, "ActiveStatusEffects", Value::array(vec![burn_row])).unwrap();

        let f_ab = x
            .vm
            .find_method(x.behavior_cls, "ApplyBehavior", None)
            .unwrap()
            .expect("Behavior_StatusEnd.ApplyBehavior");
        x.vm.register_native_for(
            f_ab,
            Rc::new(move |c| {
                let cls = c.vm.space.heap.get(comp)?.class;
                let p_act = c.vm.space.prop(cls, "ActiveStatusEffects").unwrap();
                c.vm.space
                    .write(comp, PropAddr::scalar(p_act), Value::array(vec![unloaded_row.clone()]))?;
                Ok(Value::None)
            }),
        )
        .unwrap();

        let loads_before = x.vm.defs.load_transitions();
        x.vm.call(x.f_clear_status, Some(comp), vec![]).unwrap();
        assert_eq!(
            x.vm.defs.load_transitions(),
            loads_before,
            "must not load the unloaded callback effect def"
        );
        assert_eq!(
            get(&mut x.vm, comp, "ActiveStatusEffects").unwrap(),
            Some(Value::array(vec![])),
            "step 4 must still clear callback-inserted ActiveStatusEffects (is_player_owned={is_player_owned})"
        );
        assert_eq!(
            get(&mut x.vm, comp, "bStatusEffectsCleared").unwrap(),
            Some(Value::Bool(true))
        );
    }
}
