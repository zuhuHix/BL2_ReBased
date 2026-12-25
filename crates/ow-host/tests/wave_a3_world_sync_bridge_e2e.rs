//! Wave A3 E2E Verification: live `LevelCollisionProvider` and `WorldMissionBridge` wiring inside
//! `GameplayWorld` / `GameplayWorldLink` (`world_sync.rs`), structured `GameplayStepCmd` dispatch,
//! Wave A2-2 polish regression checks (`mission_bridge.rs`), and real-install discovery across all
//! four first-hour maps (`Glacial_Dynamic`, `SouthernShelf_Dynamic`, `Ice_Dynamic`, `Sanctuary_Dynamic`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! - Synthetic tests use invented packages and geometry only (`AGENTS.md` Rule 9).
//! - The `#[ignore = "requires local BL2 install"]` test reads the user's local `CookedPCConsole`
//!   packages at runtime with zero game payloads stored in the repository (`AGENTS.md` Rule 1).
//! - All host 3D physics, command routing, and mission-bridge tunings remain `UNVERIFIED` in game.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_assets::movement::level::LevelCollision;
use ow_attr::AttributeSystem;
use ow_core::{DetMap, PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::tracker::Status;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::{StructValue, Value};
use ow_package::store::PackageStore;
use ow_package::testkit::PackageBuilder;
use ow_package::testkit::reflect::{Declarations, PropSpec, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{NativePack, Vm};
use ow_world::world::World;

use ow_host::nav::NavMap;
use ow_host::play::world_sync::{
    GameplayStep, GameplayStepCmd, GameplayStepReply, GameplayStepRequest, GameplayWorld,
    GameplayWorldLink,
};
use ow_host::weapon::Gun;
use ow_host::world::{
    BehaviorDispatchEffect, LoadSummary, LoadedLevelPackages, MissionBridgeEvent,
    WorldMissionBridge, play_balance, world_mission_bridge,
};

static NEXT_TMP: AtomicU32 = AtomicU32::new(1);

const PHYS_WALKING: u8 = 1;
const PHYS_FALLING: u8 = 2;

fn make_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic box brush")
}

// ---------------------------------------------------------------------------------------------------------------
// Synthetic physics world fixture for live GameplayWorld ticks
// ---------------------------------------------------------------------------------------------------------------

fn synthetic_engine_physics_pkg() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "ScriptStruct",
        "Enum",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = t.class("Object", 0);
    let vec = toy_struct(&mut t, object, "Vector", None);
    for a in ["X", "Y", "Z"] {
        t.prop("Float", vec, a, 0, 0);
    }
    let rot = toy_struct(&mut t, object, "Rotator", None);
    for a in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rot, a, 0, 0);
    }

    let actor = t.class("Actor", object);
    let mut e_payload = ow_package::testkit::ints(&[0]);
    e_payload.extend_from_slice(&t.none);
    let phys_vals = [
        "PHYS_None",
        "PHYS_Walking",
        "PHYS_Falling",
        "PHYS_Swimming",
        "PHYS_Flying",
        "PHYS_Rotating",
        "PHYS_Projectile",
        "PHYS_Interpolating",
        "PHYS_Spider",
        "PHYS_Ladder",
        "PHYS_RigidBody",
        "PHYS_SoftBody",
        "PHYS_NavMeshWalking",
    ];
    e_payload.extend(ow_package::testkit::ints(&[0, phys_vals.len() as i32]));
    for v in phys_vals {
        let bytes = t.p.fname(v, 0);
        e_payload.extend_from_slice(&bytes);
    }
    let mut e = ow_package::testkit::Export::new(t.import("Enum"), "EPhysics", e_payload);
    e.outer = actor;
    let e_physics = t.p.add_export_with(e);

    t.prop("Byte", actor, "Physics", 0, e_physics);
    t.prop("Byte", actor, "Role", 0, 0);
    t.prop("Byte", actor, "RemoteRole", 0, 0);
    t.prop("Byte", actor, "TickGroup", 0, 0);
    t.prop("Float", actor, "CustomTimeDilation", 0, 0);
    t.prop("Float", actor, "LifeSpan", 0, 0);
    for b in [
        "bDeleteMe",
        "bStatic",
        "bMovable",
        "bTickIsDisabled",
        "bCollideActors",
        "bWorldGeometry",
        "bForceFloorCheck",
        "bSimulateGravity",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for v in [
        "Location",
        "Velocity",
        "Acceleration",
        "AngularVelocity",
        "RelativeLocation",
        "Floor",
    ] {
        t.prop("Struct", actor, v, 0, vec);
    }
    for r in ["Rotation", "RotationRate", "RelativeRotation"] {
        t.prop("Struct", actor, r, 0, rot);
    }
    for o in ["Base", "WorldInfo", "PhysicsVolume", "CollisionComponent"] {
        t.prop("Object", actor, o, 0, object);
    }
    t.prop("Float", actor, "GravityScale", 0, 0);

    let cyl = t.class("CylinderComponent", object);
    t.prop("Float", cyl, "CollisionRadius", 0, 0);
    t.prop("Float", cyl, "CollisionHeight", 0, 0);

    let wi = t.class("WorldInfo", actor);
    t.prop("Byte", wi, "NetMode", 0, 0);
    t.prop("Float", wi, "WorldGravityZ", 0, 0);
    t.prop("Float", wi, "TimeDilation", 0, 0);
    t.prop("Float", wi, "TimeSeconds", 0, 0);
    t.prop("Float", wi, "RealTimeSeconds", 0, 0);
    t.prop("Float", wi, "DeltaSeconds", 0, 0);

    let controller = t.class("Controller", actor);
    t.prop("Float", controller, "MoveTimer", 0, 0);

    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.prop("Object", pawn, "CylinderComponent", 0, cyl);
    for f in [
        "GroundSpeed",
        "AccelRate",
        "BrakingDeceleration",
        "MaxStepHeight",
        "WalkableFloorZ",
        "AirControl",
        "AvgPhysicsTime",
    ] {
        t.prop("Float", pawn, f, 0, 0);
    }
    t.prop("Byte", pawn, "WalkingPhysics", 0, e_physics);
    t.prop("Struct", pawn, "DesiredRotation", 0, rot);
    for b in [
        "bRunPhysicsWithNoController",
        "bForceRegularVelocity",
        "bWantsToCrouch",
        "bCanCrouch",
        "bIsCrouched",
        "bTryToUncrouch",
        "bDesiredRotationSet",
        "bRollToDesired",
    ] {
        t.prop("Bool", pawn, b, 0, 0);
    }

    t.p.build()
}

fn spawn_obj(vm: &mut Vm, class_path: &str) -> ObjRef {
    let c = vm.find_class(class_path).expect("class");
    vm.instantiate(c, "").expect("instantiate")
}

fn set_prop(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let c = vm.space.heap.get(o).expect("obj").class;
    let p = vm.space.prop(c, name).expect("prop");
    vm.space.write(o, PropAddr::scalar(p), v).expect("write");
}

fn get_prop(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let c = vm.space.heap.get(o).expect("obj").class;
    let p = vm.space.prop(c, name).expect("prop");
    vm.space.read(o, PropAddr::scalar(p)).expect("read").clone()
}

fn set_vec3(vm: &mut Vm, o: ObjRef, name: &str, xyz: [f32; 3]) {
    let c = vm.space.heap.get(o).expect("obj").class;
    let p = vm.space.prop(c, name).expect("prop");
    let old = vm.space.read(o, PropAddr::scalar(p)).expect("read vec").clone();
    let s = old.as_struct().expect("struct");
    let layout = vm.space.classes.struct_layout(s.ty).expect("layout");
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(xyz) {
        let id = vm.space.names.find(axis).expect("axis");
        let (entry, _) = layout.field(id).expect("field");
        fields[entry as usize] = Value::Float(val);
    }
    let ty = s.ty;
    vm.space
        .write(o, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields })))
        .expect("write vec");
}

fn get_vec3(vm: &Vm, o: ObjRef, name: &str) -> [f32; 3] {
    let v = get_prop(vm, o, name);
    let s = v.as_struct().expect("struct");
    let layout = vm.space.classes.struct_layout(s.ty).expect("layout");
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        let id = vm.space.names.find(axis).expect("axis");
        let (entry, _) = layout.field(id).expect("field");
        match s.fields[entry as usize] {
            Value::Float(f) => *slot = f,
            _ => panic!("expected float for {axis}"),
        }
    }
    out
}

fn empty_gun() -> Gun {
    Gun::new(Err(ow_core::NotYet::not_read(
        "synthetic test gun",
        "wave_a3_world_sync_bridge_e2e",
    )))
}

fn step_req(step: u64, dt: f32) -> GameplayStepRequest {
    let mut req = GameplayStepRequest::default();
    req.step = step;
    req.dt = dt;
    req
}

// ---------------------------------------------------------------------------------------------------------------
// Test 1: GameplayWorld + LevelCollisionProvider runs real 3D physFalling -> physWalking & StepCmd gate toggles
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn gameplay_world_level_collision_provider_runs_3d_physics_and_step_cmd_toggles() {
    let dir = std::env::temp_dir().join(format!(
        "ow-a3-phys-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_physics_pkg();
    let files: [(&str, &[u8]); 1] = [("Engine.upk", &eng)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("defs");
    let vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let mut world = World::new(vm, play_balance().expect("balance"), &[]).expect("world");

    let wi = spawn_obj(&mut world.vm, "Engine.WorldInfo");
    set_prop(&mut world.vm, wi, "WorldGravityZ", Value::Float(-980.0));
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut world.vm, wi, "Role", Value::Byte(3));
    world
        .actors()
        .borrow_mut()
        .place_world_info(wi)
        .expect("place world_info");

    let pawn = spawn_obj(&mut world.vm, "Engine.Pawn");
    let cyl = spawn_obj(&mut world.vm, "Engine.CylinderComponent");
    set_prop(&mut world.vm, cyl, "CollisionRadius", Value::Float(42.0));
    set_prop(&mut world.vm, cyl, "CollisionHeight", Value::Float(80.0));
    set_prop(&mut world.vm, pawn, "CylinderComponent", Value::Object(Some(cyl)));
    set_prop(&mut world.vm, pawn, "WorldInfo", Value::Object(Some(wi)));
    set_prop(&mut world.vm, pawn, "Role", Value::Byte(3));
    set_prop(&mut world.vm, pawn, "Physics", Value::Byte(PHYS_FALLING));
    set_prop(&mut world.vm, pawn, "WalkingPhysics", Value::Byte(PHYS_WALKING));
    set_prop(&mut world.vm, pawn, "bRunPhysicsWithNoController", Value::Bool(true));
    set_prop(&mut world.vm, pawn, "GroundSpeed", Value::Float(440.0));
    set_prop(&mut world.vm, pawn, "AccelRate", Value::Float(2048.0));
    set_prop(&mut world.vm, pawn, "MaxStepHeight", Value::Float(35.0));
    set_prop(&mut world.vm, pawn, "WalkableFloorZ", Value::Float(0.7));
    set_prop(&mut world.vm, pawn, "GravityScale", Value::Float(1.0));
    set_prop(&mut world.vm, pawn, "CustomTimeDilation", Value::Float(1.0));
    set_vec3(&mut world.vm, pawn, "Location", [0.0, 0.0, 180.0]);
    world
        .actors()
        .borrow_mut()
        .place(pawn)
        .expect("place pawn");

    // Floor (source 10), removable door gate at X=[120..160] (source 20), and a DynamicBlockingVolume at
    // X=[260..300] (source 30).
    let cw = CollisionWorld::new(vec![
        make_box_brush([-500.0, -500.0, -100.0], [800.0, 500.0, 0.0], 10),
        make_box_brush([120.0, -500.0, 0.0], [160.0, 500.0, 300.0], 20),
        make_box_brush([260.0, -500.0, 0.0], [300.0, 500.0, 300.0], 30),
    ]);
    let mut level_col = LevelCollision::from_world(cw.clone(), DetMap::new());
    level_col
        .dynamic_blocking_volume_sources
        .insert("Glacial_P.PersistentLevel.DynamicBlockingVolume_Gate".to_string(), 30);
    let shared_level_col = Arc::new(RwLock::new(level_col));

    let mut gw = GameplayWorld::new(world, cw, NavMap::new(Vec::new()), empty_gun(), true)
        .expect("GameplayWorld::new")
        .with_level_collision(Arc::clone(&shared_level_col))
        .expect("with_level_collision");
    assert!(gw.level_collision().is_some());
    assert!(world_mission_bridge(&gw.world().vm).is_some());

    // 1. Tick live GameplayWorld: pawn drops from Z=180 onto Z=0 floor and lands in PHYS_Walking!
    let mut landed = false;
    for step in 1..=60 {
        let rep = gw.step_gameplay(&step_req(step, 0.02));
        assert!(rep.world_frame.halted.is_none(), "unexpected halt: {:?}", rep.world_frame.halted);
        if get_prop(&gw.world().vm, pawn, "Physics") == Value::Byte(PHYS_WALKING) {
            landed = true;
            break;
        }
    }
    assert!(landed, "live GameplayWorld tick with LevelCollisionProvider must land falling pawn");
    let loc_landed = get_vec3(&gw.world().vm, pawn, "Location");
    assert!(
        (loc_landed[2] - 80.03125).abs() < 1.0,
        "expected landed pawn center Z ~80.03 on Z=0 floor, got {loc_landed:?}"
    );

    // 2. Accelerate +X toward closed gate at X=120 (capsule radius 42 => center X stops at ~78).
    set_vec3(&mut gw.world_mut().vm, pawn, "Acceleration", [1500.0, 0.0, 0.0]);
    for step in 61..=110 {
        let rep = gw.step_gameplay(&step_req(step, 0.02));
        assert!(rep.world_frame.halted.is_none());
    }
    let blocked_x = get_vec3(&gw.world().vm, pawn, "Location")[0];
    assert!(
        blocked_x > 50.0 && blocked_x <= 78.5,
        "pawn must be blocked by closed source-20 gate at X=120 (radius 42), got X={blocked_x}"
    );

    // 3. Open gate via GameplayStepCmd::SetCollisionSourceEnabled -> pawn walks cleanly past X=160 and stops
    //    at the DynamicBlockingVolume at X=260!
    let rep_open = gw.step_gameplay_with_commands(
        &step_req(111, 0.02),
        &[GameplayStepCmd::SetCollisionSourceEnabled {
            source: 20,
            enabled: false,
        }],
    );
    assert!(rep_open.world_frame.halted.is_none());
    for step in 112..=180 {
        gw.step_gameplay(&step_req(step, 0.02));
    }
    let second_gate_x = get_vec3(&gw.world().vm, pawn, "Location")[0];
    assert!(
        second_gate_x > 170.0 && second_gate_x <= 218.5,
        "pawn must walk through opened source-20 gate and stop at DynamicBlockingVolume X=260, got X={second_gate_x}"
    );

    // 4. Disable DynamicBlockingVolume via GameplayStepCmd::SetDynamicBlockingVolumeEnabled -> pawn passes X=300!
    gw.step_gameplay_with_commands(
        &step_req(181, 0.02),
        &[GameplayStepCmd::SetDynamicBlockingVolumeEnabled {
            actor_path: "DynamicBlockingVolume_Gate".to_string(),
            enabled: false,
        }],
    );
    for step in 182..=240 {
        gw.step_gameplay(&step_req(step, 0.02));
    }
    let final_x = get_vec3(&gw.world().vm, pawn, "Location")[0];
    assert!(
        final_x > 310.0,
        "pawn must pass disabled DynamicBlockingVolume at X=260..300, got X={final_x}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn install_level_collision_preserves_preinstalled_physics_step_and_exposes_provider() {
    let dir = std::env::temp_dir().join(format!(
        "ow-a3-phys-preserve-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_physics_pkg();
    let files: [(&str, &[u8]); 1] = [("Engine.upk", &eng)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("defs");
    let vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let mut world = World::new(vm, play_balance().expect("balance"), &[]).expect("world");
    let wi = spawn_obj(&mut world.vm, "Engine.WorldInfo");
    set_prop(&mut world.vm, wi, "WorldGravityZ", Value::Float(-980.0));
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    set_prop(&mut world.vm, wi, "Role", Value::Byte(3));
    world
        .actors()
        .borrow_mut()
        .place_world_info(wi)
        .expect("place world_info");

    let pawn = spawn_obj(&mut world.vm, "Engine.Pawn");
    set_prop(&mut world.vm, pawn, "WorldInfo", Value::Object(Some(wi)));
    set_prop(&mut world.vm, pawn, "Role", Value::Byte(3));
    set_prop(&mut world.vm, pawn, "Physics", Value::Byte(PHYS_WALKING));
    set_prop(&mut world.vm, pawn, "CustomTimeDilation", Value::Float(1.0));
    world
        .actors()
        .borrow_mut()
        .place(pawn)
        .expect("place pawn");

    // Pre-install a custom physics step (simulating build_installed's Matinee-backed physics hook).
    let spy_calls = Rc::new(std::cell::Cell::new(0u32));
    let saw_provider = Rc::new(std::cell::Cell::new(false));
    let spy_calls_hook = Rc::clone(&spy_calls);
    let saw_provider_hook = Rc::clone(&saw_provider);
    world
        .set_physics_step(Rc::new(move |vm: &mut Vm, _actor: ObjRef, _dt: f32| {
            spy_calls_hook.set(spy_calls_hook.get() + 1);
            if ow_world::world::physics::world_collision_provider(vm).is_some() {
                saw_provider_hook.set(true);
            }
            Ok(())
        }))
        .expect("pre-install custom physics step");

    let cw = CollisionWorld::new(vec![make_box_brush(
        [-500.0, -500.0, -100.0],
        [500.0, 500.0, 0.0],
        10,
    )]);
    let shared_level_col = Arc::new(RwLock::new(LevelCollision::from_world(
        cw.clone(),
        DetMap::new(),
    )));

    let mut gw = GameplayWorld::new(world, cw, NavMap::new(Vec::new()), empty_gun(), true)
        .expect("GameplayWorld::new")
        .with_level_collision(shared_level_col)
        .expect("with_level_collision must preserve pre-installed physics step");

    let rep = gw.step_gameplay(&step_req(1, 0.02));
    assert!(rep.world_frame.halted.is_none(), "{:?}", rep.world_frame.halted);
    assert_eq!(
        spy_calls.get(),
        1,
        "pre-installed physics_step must remain active after install_level_collision"
    );
    assert!(
        saw_provider.get(),
        "pre-installed physics_step must observe live LevelCollisionProvider on world.vm"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Synthetic mission & interactive behavior packages (reusable across Tests 2, 3, and 4)
// ---------------------------------------------------------------------------------------------------------------

fn obj_imp(p: &mut PackageBuilder) -> i32 {
    let core = p.add_import("Core", "Package", 0, "Core");
    p.add_import("Core", "Class", core, "Object")
}

fn synth_core_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&[]);
    let object = d.cls("Object", 0);
    d.cls("Package", object);
    d.build()
}

fn synth_engine_mission_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&["Float", "Byte", "Bool", "Struct", "Int", "Object"]);
    let object = obj_imp(&mut d.p);
    let vec = d.struct_("Vector", None);
    for a in ["X", "Y", "Z"] {
        d.prop("Float", vec, a, 0);
    }
    let rot = d.struct_("Rotator", None);
    for a in ["Pitch", "Yaw", "Roll"] {
        d.prop("Int", rot, a, 0);
    }
    let actor = d.cls("Actor", object);
    let e_physics = d.enum_(actor, "EPhysics", &["PHYS_None"]);
    d.prop("Byte", actor, "Role", 0);
    d.prop("Byte", actor, "RemoteRole", 0);
    d.prop("Byte", actor, "TickGroup", 0);
    d.prop("Byte", actor, "Physics", e_physics);
    d.prop("Bool", actor, "bDeleteMe", 0);
    d.prop("Bool", actor, "bStatic", 0);
    d.prop("Bool", actor, "bTickIsDisabled", 0);
    d.prop("Float", actor, "CustomTimeDilation", 0);
    d.prop("Float", actor, "LifeSpan", 0);
    d.prop("Struct", actor, "Location", vec);
    d.prop("Struct", actor, "Rotation", rot);
    d.prop("Object", actor, "WorldInfo", object);

    let wi = d.cls("WorldInfo", actor);
    d.prop("Float", wi, "TimeDilation", 0);
    d.prop("Float", wi, "TimeSeconds", 0);
    d.prop("Float", wi, "RealTimeSeconds", 0);
    d.prop("Float", wi, "DeltaSeconds", 0);

    let targetable = d.cls("ITargetable", object);
    d.enum_(targetable, "EChangeStatus", &["CHANGE_Toggle", "CHANGE_Enable", "CHANGE_Disable"]);
    d.build()
}

fn synth_gearbox_mission_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&["Int", "Float", "Bool", "Name", "Object", "Array", "Struct", "Byte", "Str"]);
    let object = obj_imp(&mut d.p);
    let bpd = d.cls("BehaviorProviderDefinition", object);
    let var_types = d.enum_(bpd, "EBehaviorVariableType", &["BVAR_None", "BVAR_Object", "BVAR_Int"]);
    let link_types = d.enum_(
        bpd,
        "EBehaviorVariableLinkType",
        &["BVARLINK_Unknown", "BVARLINK_Input", "BVARLINK_Output"],
    );
    let sub = d.struct_("SubarrayData", None);
    d.prop("Int", sub, "ArrayIndexAndLength", 0);
    let defaults = {
        let mut t = d.p.bool_tag("bEnabled", true);
        t.extend_from_slice(&d.none);
        t
    };
    let user = d.struct_("BehaviorEventUserData", Some(&defaults));
    d.prop("Name", user, "EventName", 0);
    d.prop("Bool", user, "bEnabled", 0);
    d.prop("Int", user, "MaxTriggerCount", 0);
    d.prop("Float", user, "ReTriggerDelay", 0);
    let event = d.struct_("BehaviorEventData2", None);
    d.prop("Struct", event, "UserData", user);
    d.prop("Struct", event, "OutputVariables", sub);
    d.prop("Struct", event, "OutputLinks", sub);
    let data = d.struct_("BehaviorData2", None);
    d.prop("Object", data, "Behavior", object);
    d.prop("Struct", data, "LinkedVariables", sub);
    d.prop("Struct", data, "OutputLinks", sub);
    let link = d.struct_("BehaviorOutputLinkData", None);
    d.prop("Int", link, "LinkIdAndLinkedBehavior", 0);
    d.prop("Float", link, "ActivateDelay", 0);
    let var = d.struct_("BehaviorVariableData", None);
    d.prop("Name", var, "Name", 0);
    d.prop("Byte", var, "Type", var_types);
    let vlink = d.struct_("BehaviorVariableLinkData2", None);
    d.prop("Name", vlink, "PropertyName", 0);
    d.prop("Byte", vlink, "VariableLinkType", link_types);
    d.prop("Byte", vlink, "ConnectionIndex", 0);
    d.prop("Struct", vlink, "LinkedVariables", sub);
    let seq = d.struct_("BehaviorSequenceData", None);
    d.prop("Name", seq, "BehaviorSequenceName", 0);
    d.prop("Bool", seq, "bEnabledOnSpawn", 0);
    d.prop("Bool", seq, "bSequenceEnabledMutex", 0);
    d.prop("Object", seq, "CustomEnableCondition", object);
    d.array_of(seq, "EventData2", "Struct", event);
    d.array_of(seq, "BehaviorData2", "Struct", data);
    d.array_of(seq, "VariableData", "Struct", var);
    d.array_of(seq, "ConsolidatedOutputLinkData", "Struct", link);
    d.array_of(seq, "ConsolidatedVariableLinkData", "Struct", vlink);
    d.array_of(seq, "ConsolidatedLinkedVariables", "Int", 0);
    d.array_of(bpd, "BehaviorSequences", "Struct", seq);

    let path = d.struct_("NameBasedObjectPath", None);
    let mut slots = PropSpec::new("Name", path, "PathComponentNames");
    slots.dim = 3;
    d.prop_with(&slots);
    let change = d.cls("Behavior_ChangeRemoteBehaviorSequenceState", object);
    d.prop("Struct", change, "ProviderDefinitionPathName", path);
    d.prop("Name", change, "SequenceName", 0);
    d.prop("Byte", change, "Action", 0);

    let trig_kismet = d.cls("Behavior_TriggerKismetEvent", object);
    d.prop("Name", trig_kismet, "EventName", 0);
    let play_ak = d.cls("Behavior_PlayAkEvent", object);
    d.prop("Name", play_ak, "EventName", 0);
    let spawn_vfx = d.cls("Behavior_SpawnParticleSystem", object);
    d.prop("Name", spawn_vfx, "TemplateName", 0);
    d.cls("Behavior_TriggerDialogEvent", object);
    // Unhandled behavior class used to trigger an error path mid-dispatch in Test 4.
    d.cls("Behavior_SynthFail", object);
    d.build()
}

fn synth_willow_mission_pkg() -> Vec<u8> {
    let mut d = Declarations::new(&["Float", "Object", "Struct", "Bool", "Array", "Int", "Name", "Str", "Byte"]);
    let object = obj_imp(&mut d.p);
    let mission = d.cls("MissionDefinition", object);
    d.array_of(mission, "ObjectiveSetDefs", "Object", object);
    d.array_of(mission, "ObjectiveDefs", "Object", object);
    d.prop("Object", mission, "InitialObjectiveSet", object);
    d.prop("Object", mission, "BehaviorProvider", object);
    d.prop("Bool", mission, "bActivateInitialObjectiveSet", 0);
    d.prop("Str", mission, "MissionName", 0);
    d.prop("Str", mission, "MissionSummary", 0);
    d.prop("Str", mission, "MissionDescription", 0);
    d.prop("Bool", mission, "bPlotCritical", 0);
    d.prop("Bool", mission, "bRepeatable", 0);
    d.array_of(mission, "Dependencies", "Object", object);
    let set = d.cls("MissionObjectiveSetDefinition", object);
    d.array_of(set, "ObjectiveDefinitions", "Object", object);
    d.prop("Object", set, "NextSet", object);
    d.prop("Bool", set, "bCanCompleteMission", 0);
    d.prop("Bool", set, "bAutoEnableNextSet", 0);
    let objective = d.cls("MissionObjectiveDefinition", object);
    d.prop("Int", objective, "ObjectiveCount", 0);
    d.prop("Bool", objective, "bRememberItemsWithinObjective", 0);
    d.prop("Bool", objective, "bObjectiveIsOptional", 0);
    d.prop("Str", objective, "ProgressMessage", 0);
    d.prop("Name", objective, "StatId", 0);
    let remote = d.cls("Behavior_MissionRemoteEvent", object);
    d.prop("Name", remote, "EventName", 0);
    let sw = d.cls("Behavior_ChangeInstanceDataSwitch", object);
    d.prop("Name", sw, "SwitchName", 0);
    d.prop("Int", sw, "NewValue", 0);
    d.build()
}

fn packed_sub(first: usize, length: usize) -> i32 {
    ((first << 16) | length) as i32
}

fn synth_startup_mission_pkg() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let none = p.none();
    let core = p.add_import("Core", "Package", 0, "Core");
    let c_pkg = p.add_import("Core", "Class", core, "Package");
    let willow = p.add_import("Core", "Package", 0, "WillowGame");
    let gearbox = p.add_import("Core", "Package", 0, "GearboxFramework");

    let c_mission = p.add_import("Core", "Class", willow, "MissionDefinition");
    let c_set = p.add_import("Core", "Class", willow, "MissionObjectiveSetDefinition");
    let c_obj = p.add_import("Core", "Class", willow, "MissionObjectiveDefinition");
    let c_bpd = p.add_import("Core", "Class", gearbox, "BehaviorProviderDefinition");
    let c_mremote = p.add_import("Core", "Class", willow, "Behavior_MissionRemoteEvent");
    let c_switch = p.add_import("Core", "Class", willow, "Behavior_ChangeInstanceDataSwitch");
    let c_kismet = p.add_import("Core", "Class", gearbox, "Behavior_TriggerKismetEvent");
    let c_ak = p.add_import("Core", "Class", gearbox, "Behavior_PlayAkEvent");
    let c_fail = p.add_import("Core", "Class", gearbox, "Behavior_SynthFail");

    let group = p.add_export(c_pkg, "GD_SynthA3", Vec::new());
    let mission = p.add_export(c_mission, "M_SynthA3", Vec::new());
    p.set_outer(mission, group);

    let mut obj1_pl = 0i32.to_le_bytes().to_vec();
    obj1_pl.extend(p.int_tag("ObjectiveCount", 2));
    obj1_pl.extend(p.str_tag("ProgressMessage", "Collect energy cells"));
    obj1_pl.extend_from_slice(&none);
    let obj1 = p.add_export(c_obj, "ObjCells", obj1_pl);
    p.set_outer(obj1, mission);

    let mut obj2_pl = 0i32.to_le_bytes().to_vec();
    obj2_pl.extend(p.int_tag("ObjectiveCount", 1));
    obj2_pl.extend(p.str_tag("ProgressMessage", "Activate power switch"));
    obj2_pl.extend_from_slice(&none);
    let obj2 = p.add_export(c_obj, "ObjSwitch", obj2_pl);
    p.set_outer(obj2, mission);

    let set2 = p.add_export(c_set, "Set2", Vec::new());
    p.set_outer(set2, mission);
    let mut set2_pl = 0i32.to_le_bytes().to_vec();
    set2_pl.extend(p.array_tag("ObjectiveDefinitions", 1, &obj2.to_le_bytes()));
    set2_pl.extend(p.bool_tag("bCanCompleteMission", true));
    set2_pl.extend_from_slice(&none);
    p.set_payload(set2, set2_pl);

    let set1 = p.add_export(c_set, "Set1", Vec::new());
    p.set_outer(set1, mission);
    let mut set1_pl = 0i32.to_le_bytes().to_vec();
    set1_pl.extend(p.array_tag("ObjectiveDefinitions", 1, &obj1.to_le_bytes()));
    set1_pl.extend(p.object_tag("NextSet", set2));
    set1_pl.extend(p.bool_tag("bCanCompleteMission", false));
    set1_pl.extend(p.bool_tag("bAutoEnableNextSet", true));
    set1_pl.extend_from_slice(&none);
    p.set_payload(set1, set1_pl);

    let m_bpd = p.add_export(c_bpd, "M_SynthA3Bpd", Vec::new());
    p.set_outer(m_bpd, mission);
    let mut rem_pl = 0i32.to_le_bytes().to_vec();
    rem_pl.extend(p.name_tag("EventName", "RE_SynthA3Start"));
    rem_pl.extend_from_slice(&none);
    let rem_beh = p.add_export(c_mremote, "BehMissionStart", rem_pl);
    p.set_outer(rem_beh, m_bpd);

    let sub_tag = |p: &mut PackageBuilder, name: &str, first: usize, length: usize| {
        let mut body = p.int_tag("ArrayIndexAndLength", packed_sub(first, length));
        body.extend_from_slice(&none);
        p.struct_tag(name, "SubarrayData", &body)
    };
    {
        let mut user = p.name_tag("EventName", "Default");
        user.extend_from_slice(&none);
        let mut ev = p.struct_tag("UserData", "BehaviorEventUserData", &user);
        ev.extend(sub_tag(&mut p, "OutputVariables", 0, 0));
        ev.extend(sub_tag(&mut p, "OutputLinks", 0, 1));
        ev.extend_from_slice(&none);

        let mut bdata = p.object_tag("Behavior", rem_beh);
        bdata.extend(sub_tag(&mut p, "LinkedVariables", 0, 0));
        bdata.extend(sub_tag(&mut p, "OutputLinks", 0, 0));
        bdata.extend_from_slice(&none);

        let mut ldata = p.int_tag("LinkIdAndLinkedBehavior", 0 | (7 << 24));
        ldata.extend(p.float_tag("ActivateDelay", 0.0));
        ldata.extend_from_slice(&none);

        let mut seq = p.name_tag("BehaviorSequenceName", "Main");
        seq.extend(p.bool_tag("bEnabledOnSpawn", true));
        seq.extend(p.array_tag("EventData2", 1, &ev));
        seq.extend(p.array_tag("BehaviorData2", 1, &bdata));
        seq.extend(p.array_tag("ConsolidatedOutputLinkData", 1, &ldata));
        seq.extend_from_slice(&none);

        let mut pl = 0i32.to_le_bytes().to_vec();
        pl.extend(p.array_tag("BehaviorSequences", 1, &seq));
        pl.extend_from_slice(&none);
        p.set_payload(m_bpd, pl);
    }

    let mut m_tags = 0i32.to_le_bytes().to_vec();
    let mut set_refs = Vec::new();
    set_refs.extend(set1.to_le_bytes());
    set_refs.extend(set2.to_le_bytes());
    m_tags.extend(p.array_tag("ObjectiveSetDefs", 2, &set_refs));
    let mut obj_refs = Vec::new();
    obj_refs.extend(obj1.to_le_bytes());
    obj_refs.extend(obj2.to_le_bytes());
    m_tags.extend(p.array_tag("ObjectiveDefs", 2, &obj_refs));
    m_tags.extend(p.object_tag("InitialObjectiveSet", set1));
    m_tags.extend(p.bool_tag("bActivateInitialObjectiveSet", true));
    m_tags.extend(p.object_tag("BehaviorProvider", m_bpd));
    m_tags.extend(p.str_tag("MissionName", "Synthetic Wave A3 Mission"));
    m_tags.extend(p.str_tag("MissionSummary", "Test live GameplayWorld mission bridge"));
    m_tags.extend(p.bool_tag("bPlotCritical", true));
    m_tags.extend_from_slice(&none);
    p.set_payload(mission, m_tags);

    // Interactive BehaviorProviderDefinition: InteractiveSwitchBpd (OnUsedBy -> Switch + Kismet + AkEvent)
    let i_bpd = p.add_export(c_bpd, "InteractiveSwitchBpd", Vec::new());

    let mut sw_pl = 0i32.to_le_bytes().to_vec();
    sw_pl.extend(p.name_tag("SwitchName", "GatePower"));
    sw_pl.extend(p.int_tag("NewValue", 1));
    sw_pl.extend_from_slice(&none);
    let beh_sw = p.add_export(c_switch, "BehSwitch", sw_pl);
    p.set_outer(beh_sw, i_bpd);

    let mut k_pl = 0i32.to_le_bytes().to_vec();
    k_pl.extend(p.name_tag("EventName", "RE_SwitchFlipped"));
    k_pl.extend_from_slice(&none);
    let beh_k = p.add_export(c_kismet, "BehKismet", k_pl);
    p.set_outer(beh_k, i_bpd);

    let mut ak_pl = 0i32.to_le_bytes().to_vec();
    ak_pl.extend(p.name_tag("EventName", "Ak_BreakerFlip"));
    ak_pl.extend_from_slice(&none);
    let beh_ak = p.add_export(c_ak, "BehAk", ak_pl);
    p.set_outer(beh_ak, i_bpd);

    let mut fail_pl = 0i32.to_le_bytes().to_vec();
    fail_pl.extend_from_slice(&none);
    let beh_fail = p.add_export(c_fail, "BehFail", fail_pl);
    p.set_outer(beh_fail, i_bpd);

    {
        let mut user1 = p.name_tag("EventName", "OnUsedBy");
        user1.extend_from_slice(&none);
        let mut ev1 = p.struct_tag("UserData", "BehaviorEventUserData", &user1);
        ev1.extend(sub_tag(&mut p, "OutputVariables", 0, 0));
        ev1.extend(sub_tag(&mut p, "OutputLinks", 0, 3));
        ev1.extend_from_slice(&none);

        // Second event "FailMidway" fires BehSwitch (pushes to effect_sink) then BehFail (unhandled -> Err).
        let mut user2 = p.name_tag("EventName", "FailMidway");
        user2.extend_from_slice(&none);
        let mut ev2 = p.struct_tag("UserData", "BehaviorEventUserData", &user2);
        ev2.extend(sub_tag(&mut p, "OutputVariables", 0, 0));
        ev2.extend(sub_tag(&mut p, "OutputLinks", 3, 2));
        ev2.extend_from_slice(&none);

        let mut events = Vec::new();
        events.extend(ev1);
        events.extend(ev2);

        let mut bdata = Vec::new();
        for &b in &[beh_sw, beh_k, beh_ak, beh_fail] {
            bdata.extend(p.object_tag("Behavior", b));
            bdata.extend(sub_tag(&mut p, "LinkedVariables", 0, 0));
            bdata.extend(sub_tag(&mut p, "OutputLinks", 0, 0));
            bdata.extend_from_slice(&none);
        }

        let mut ldata = Vec::new();
        // OnUsedBy links: 0, 1, 2
        for idx in 0..3i32 {
            ldata.extend(p.int_tag("LinkIdAndLinkedBehavior", idx | (-1i32 << 24)));
            ldata.extend(p.float_tag("ActivateDelay", 0.0));
            ldata.extend_from_slice(&none);
        }
        // FailMidway links: 0 (BehSwitch) then 3 (BehFail)
        for idx in [0i32, 3i32] {
            ldata.extend(p.int_tag("LinkIdAndLinkedBehavior", idx | (-1i32 << 24)));
            ldata.extend(p.float_tag("ActivateDelay", 0.0));
            ldata.extend_from_slice(&none);
        }

        let mut seq = p.name_tag("BehaviorSequenceName", "UseSeq");
        seq.extend(p.bool_tag("bEnabledOnSpawn", true));
        seq.extend(p.array_tag("EventData2", 2, &events));
        seq.extend(p.array_tag("BehaviorData2", 4, &bdata));
        seq.extend(p.array_tag("ConsolidatedOutputLinkData", 5, &ldata));
        seq.extend_from_slice(&none);

        let mut pl = 0i32.to_le_bytes().to_vec();
        pl.extend(p.array_tag("BehaviorSequences", 1, &seq));
        pl.extend_from_slice(&none);
        p.set_payload(i_bpd, pl);
    }

    p.build()
}

/// Synthetic map-dynamic sublevel importing `GD_SynthA3.M_SynthA3` (mirrors how `Glacial_Dynamic.upk` imports
/// `GD_Episode01.M_Ep1_Champion` cooked inside `Startup.upk`).
fn synth_map_dynamic_import_pkg() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let group = p.add_import("Core", "Package", 0, "GD_SynthA3");
    let _mission_imp = p.add_import("WillowGame", "MissionDefinition", group, "M_SynthA3");
    p.build()
}

fn write_synth_mission_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-a3-{tag}-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    for (name, bytes) in [
        ("Core.upk", synth_core_pkg()),
        ("Engine.upk", synth_engine_mission_pkg()),
        ("GearboxFramework.upk", synth_gearbox_mission_pkg()),
        ("WillowGame.upk", synth_willow_mission_pkg()),
        ("Startup.upk", synth_startup_mission_pkg()),
        ("SynthMap_Dynamic.upk", synth_map_dynamic_import_pkg()),
    ] {
        std::fs::write(dir.join(name), bytes).expect("write synth package");
    }
    dir
}

fn build_synth_mission_gameplay_world(dir: &PathBuf) -> GameplayWorld {
    let store = PackageStore::open(dir.clone()).expect("open synth store");
    let defs = DefStore::new(store, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_behavior::handlers::Pack
        .register(&mut vm)
        .expect("behavior pack");
    ow_behavior::registry::register(
        &mut vm,
        "GearboxFramework.Behavior_SynthFail",
        ow_behavior::registry::Handler::run(|_vm, _p, _id, _| {
            Err(ow_vm::error::VmError::Script {
                function: "Behavior_SynthFail".into(),
                message: "synthetic mid-dispatch failure".into(),
            }
            .into())
        }),
    )
    .expect("register fail handler");
    let mut world = World::new(vm, play_balance().expect("balance"), &[]).expect("world");
    let wi = spawn_obj(&mut world.vm, "Engine.WorldInfo");
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    world
        .actors()
        .borrow_mut()
        .place_world_info(wi)
        .expect("place world_info");

    let dyn_name = PackageName::parse("SynthMap_Dynamic").expect("pkg name");
    let _ = world.vm.defs.code_mut().1.load(&dyn_name).expect("load SynthMap_Dynamic");
    let startup_name = PackageName::parse("Startup").expect("pkg name");
    let _ = world.vm.defs.code_mut().1.load(&startup_name).expect("load Startup");
    let loaded = LoadedLevelPackages::from_store(
        world.vm.defs.packages(),
        &["SynthMap_Dynamic", "Startup"],
    );

    let mut gw = GameplayWorld::new(
        world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        empty_gun(),
        true,
    )
    .expect("GameplayWorld::new");
    let report = gw.register_loaded_level_missions(&loaded);
    assert_eq!(
        report.discovered.len(),
        1,
        "Startup.GD_SynthA3.M_SynthA3 and GD_SynthA3.M_SynthA3 must deduplicate to 1: {report:?}"
    );
    assert_eq!(report.registered, 1, "{report:?}");
    assert!(report.skipped.is_empty(), "{report:?}");
    gw
}

// ---------------------------------------------------------------------------------------------------------------
// Test 2: GameplayWorld + GameplayWorldLink mission lifecycle & interactive behaviors forwarded in reply
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn gameplay_world_mission_bridge_lifecycle_and_interactive_behaviors_in_reply() {
    let dir = write_synth_mission_dir("mission-sync");
    let dir_for_thread = dir.clone();

    let (mut link, _summary) = GameplayWorldLink::spawn(Box::new(move || {
        let gw = build_synth_mission_gameplay_world(&dir_for_thread);
        Ok((gw, LoadSummary::default()))
    }))
    .expect("GameplayWorldLink::spawn");

    assert!(link.initial_active_missions().is_empty());

    // 1. Start mission via queue_command + EvaluateInteractiveUse via step_gameplay_with_commands on the same tick!
    link.queue_command(GameplayStepCmd::StartMission {
        mission_key: "M_SynthA3".to_string(),
    });
    let rep1 = link.step_gameplay_with_commands(
        &step_req(1, 0.02),
        &[GameplayStepCmd::EvaluateInteractiveUse {
            actor_path: "SynthMap.Breaker_0".to_string(),
            provider_path: Some("Startup.InteractiveSwitchBpd".to_string()),
        }],
    );
    assert!(rep1.world_frame.halted.is_none(), "{:?}", rep1.world_frame.halted);
    assert!(rep1.diagnostics.is_empty(), "{:?}", rep1.diagnostics);
    assert!(
        rep1.mission_events
            .iter()
            .any(|e| matches!(e, MissionBridgeEvent::MissionStarted { .. })),
        "expected MissionStarted in reply: {:?}",
        rep1.mission_events
    );
    assert!(
        rep1.mission_events.iter().any(|e| matches!(
            e,
            MissionBridgeEvent::RemoteEvent { event_name, .. } if event_name == "RE_SynthA3Start"
        )),
        "expected mission RemoteEvent in reply: {:?}",
        rep1.mission_events
    );
    assert_eq!(rep1.active_missions.len(), 1, "{:?}", rep1.active_missions);
    assert_eq!(rep1.active_missions[0].status, Status::Active);
    assert_eq!(rep1.active_missions[0].objectives[0].name, "ObjCells");
    assert_eq!(rep1.active_missions[0].objectives[0].progress, 0);
    assert_eq!(rep1.active_missions[0].objectives[0].required, 2);

    assert_eq!(rep1.behavior_effects.len(), 3, "{:?}", rep1.behavior_effects);
    assert!(rep1.behavior_effects.contains(&BehaviorDispatchEffect::InstanceDataSwitch {
        actor_path: "SynthMap.Breaker_0".to_string(),
        switch_name: "GatePower".to_string(),
        new_value: 1,
    }));
    assert!(rep1.behavior_effects.contains(&BehaviorDispatchEffect::KismetRemoteEvent {
        actor_path: "SynthMap.Breaker_0".to_string(),
        event_name: "RE_SwitchFlipped".to_string(),
    }));
    assert!(rep1.behavior_effects.contains(&BehaviorDispatchEffect::AudioCue {
        actor_path: "SynthMap.Breaker_0".to_string(),
        event_name: "Ak_BreakerFlip".to_string(),
    }));

    // 2. Idle tick: per-tick events/effects must drain cleanly (empty), while active_missions persists!
    let rep_idle = link.step_gameplay(&step_req(2, 0.02));
    assert!(rep_idle.mission_events.is_empty());
    assert!(rep_idle.behavior_effects.is_empty());
    assert_eq!(rep_idle.active_missions.len(), 1);

    // 3. Re-invoke cached interactive provider with different ASCII case and provider_path: None!
    let rep_cached = link.step_gameplay_with_commands(
        &step_req(3, 0.02),
        &[GameplayStepCmd::EvaluateInteractiveUse {
            actor_path: "synthmap.breaker_0".to_string(),
            provider_path: None,
        }],
    );
    assert!(rep_cached.diagnostics.is_empty(), "{:?}", rep_cached.diagnostics);
    assert_eq!(rep_cached.behavior_effects.len(), 3, "{:?}", rep_cached.behavior_effects);

    // 4. Advance ObjCells (2/2) -> auto-advances to Set2 (ObjSwitch) -> advance ObjSwitch -> ReadyToTurnIn -> Complete!
    let rep_adv = link.step_gameplay_with_commands(
        &step_req(4, 0.02),
        &[
            GameplayStepCmd::UpdateMissionObjective {
                mission_key: "M_SynthA3".to_string(),
                objective_name: "ObjCells".to_string(),
                bit: 0,
            },
            GameplayStepCmd::UpdateMissionObjective {
                mission_key: "M_SynthA3".to_string(),
                objective_name: "ObjCells".to_string(),
                bit: 0,
            },
            GameplayStepCmd::UpdateMissionObjective {
                mission_key: "M_SynthA3".to_string(),
                objective_name: "ObjSwitch".to_string(),
                bit: 0,
            },
        ],
    );
    assert!(rep_adv.diagnostics.is_empty(), "{:?}", rep_adv.diagnostics);
    assert!(
        rep_adv
            .mission_events
            .iter()
            .any(|e| matches!(e, MissionBridgeEvent::MissionReadyToTurnIn { .. })),
        "{:?}",
        rep_adv.mission_events
    );
    assert_eq!(rep_adv.active_missions.len(), 1);
    assert_eq!(rep_adv.active_missions[0].status, Status::ReadyToTurnIn);

    let rep_done = link.step_gameplay_with_commands(
        &step_req(5, 0.02),
        &[GameplayStepCmd::CompleteMission {
            mission_key: "M_SynthA3".to_string(),
        }],
    );
    assert!(rep_done.diagnostics.is_empty(), "{:?}", rep_done.diagnostics);
    assert!(
        rep_done
            .mission_events
            .iter()
            .any(|e| matches!(e, MissionBridgeEvent::MissionCompleted { .. })),
        "{:?}",
        rep_done.mission_events
    );
    assert!(
        rep_done.active_missions.is_empty(),
        "completed mission must leave active_missions empty: {:?}",
        rep_done.active_missions
    );

    drop(link);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 3: GameplayWorldLink Send boundary & panic/stop cleanup clears mission/behavior queues
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn gameplay_world_link_send_and_panic_cleanup_clears_mission_and_behavior_queues() {
    fn assert_send<T: Send>() {}
    assert_send::<GameplayStepCmd>();
    assert_send::<GameplayStepRequest>();
    assert_send::<GameplayStepReply>();
    assert_send::<GameplayWorldLink>();

    let dir = write_synth_mission_dir("panic-cleanup");
    let dir_for_thread = dir.clone();

    let (mut link, _summary) = GameplayWorldLink::spawn(Box::new(move || {
        let mut gw = build_synth_mission_gameplay_world(&dir_for_thread);
        // Install an Off-only tick hook that panics on tick 2 so we can verify GameplayWorldLink panic cleanup.
        let tick_count = std::cell::Cell::new(0u32);
        ow_world::world::add_tick_hook(
            &mut gw.world_mut().vm,
            "test::panic_on_tick_2",
            Rc::new(move |_vm, _dt| {
                let n = tick_count.get() + 1;
                tick_count.set(n);
                if n >= 2 {
                    panic!("synthetic worker panic on tick 2");
                }
                Ok(())
            }),
        )
        .map_err(|e| e.to_string())?;
        Ok((gw, LoadSummary::default()))
    }))
    .expect("GameplayWorldLink::spawn");

    // Tick 1 populates mission_events, behavior_effects, and active_missions on `link.last`.
    let rep1 = link.step_gameplay_with_commands(
        &step_req(1, 0.02),
        &[
            GameplayStepCmd::StartMission {
                mission_key: "M_SynthA3".to_string(),
            },
            GameplayStepCmd::EvaluateInteractiveUse {
                actor_path: "SynthMap.Breaker_0".to_string(),
                provider_path: Some("Startup.InteractiveSwitchBpd".to_string()),
            },
        ],
    );
    assert!(!rep1.mission_events.is_empty());
    assert!(!rep1.behavior_effects.is_empty());
    assert!(!rep1.active_missions.is_empty());

    // Tick 2 panics inside the worker thread -> GameplayWorldLink reports halted & clears stale mission/behavior queues!
    let rep2 = link.step_gameplay(&step_req(2, 0.02));
    assert!(rep2.world_frame.halted.is_some(), "panic must mark world_frame.halted");
    assert!(
        rep2.diagnostics.iter().any(|d| d.subsystem == "world_thread"),
        "expected world_thread diagnostic: {:?}",
        rep2.diagnostics
    );
    assert!(
        rep2.mission_events.is_empty(),
        "stale mission_events must be cleared on worker panic/stop: {:?}",
        rep2.mission_events
    );
    assert!(
        rep2.behavior_effects.is_empty(),
        "stale behavior_effects must be cleared on worker panic/stop: {:?}",
        rep2.behavior_effects
    );
    assert!(
        rep2.active_missions.is_empty(),
        "stale active_missions must be cleared on worker panic/stop: {:?}",
        rep2.active_missions
    );

    drop(link);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 4: Wave A2-2 polish regression checks (mission_bridge.rs)
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn mission_bridge_wave_a2_polish_dedup_no_double_count_case_insensitive_and_error_sink_clear() {
    let dir = write_synth_mission_dir("polish");
    let store = PackageStore::open(dir.clone()).expect("open store");
    let defs = DefStore::new(store, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_behavior::handlers::Pack
        .register(&mut vm)
        .expect("behavior pack");
    ow_behavior::registry::register(
        &mut vm,
        "GearboxFramework.Behavior_SynthFail",
        ow_behavior::registry::Handler::run(|_vm, _p, _id, _| {
            Err(ow_vm::error::VmError::Script {
                function: "Behavior_SynthFail".into(),
                message: "synthetic mid-dispatch failure".into(),
            }
            .into())
        }),
    )
    .expect("register fail handler");

    let startup_id = vm
        .defs
        .code_mut()
        .1
        .load(&PackageName::parse("Startup").expect("pkg"))
        .expect("load Startup");
    let _dyn_id = vm
        .defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthMap_Dynamic").expect("pkg"))
        .expect("load SynthMap_Dynamic");

    let loaded = LoadedLevelPackages::from_store(
        vm.defs.packages(),
        &["Startup", "SynthMap_Dynamic"],
    );

    // 1. Deduplicate Startup.<path> vs <path> across packages (and avoid re-scanning level_names packages).
    let discovered = WorldMissionBridge::discover_mission_definitions(&loaded);
    assert_eq!(
        discovered.len(),
        1,
        "Startup.GD_SynthA3.M_SynthA3 and GD_SynthA3.M_SynthA3 must deduplicate to 1: {discovered:?}"
    );

    // 2. Calling register_from_loaded_packages twice must not double-count `report.registered`.
    let mut bridge = WorldMissionBridge::new();
    let r1 = bridge.register_from_loaded_packages(&mut vm, &loaded);
    assert_eq!(r1.registered, 1, "{r1:?}");
    assert!(r1.skipped.is_empty(), "{r1:?}");
    let r2 = bridge.register_from_loaded_packages(&mut vm, &loaded);
    assert_eq!(
        r2.registered, 0,
        "already-registered mission must not be double-counted: {r2:?}"
    );
    assert!(r2.skipped.is_empty(), "{r2:?}");

    // 3. behavior_providers cache key must be ASCII case-insensitive.
    let bpd_export = vm
        .defs
        .packages()
        .get(startup_id)
        .find_export("InteractiveSwitchBpd")
        .expect("find export")
        .expect("InteractiveSwitchBpd present");
    let bpd_obj = vm
        .defs
        .load_export(&mut vm.space, startup_id, bpd_export, PropertyPrefix::Ordinary)
        .expect("load InteractiveSwitchBpd");
    bridge
        .register_behavior_provider(&mut vm, "Map.InteractiveSwitch_0", bpd_obj)
        .expect("register mixed case");
    bridge
        .register_behavior_provider(&mut vm, "map.interactiveswitch_0", bpd_obj)
        .expect("re-register lowercase");
    assert_eq!(
        bridge.behavior_provider_count(),
        1,
        "ASCII case-insensitive cache must store only one provider entry"
    );
    assert!(bridge.has_behavior_provider("MAP.INTERACTIVESWITCH_0"));

    // 4. Error path during fire_behavior_event must clear `effect_sink` so partial effects do not leak!
    let _ = bridge.drain_effects();
    let err = bridge
        .fire_behavior_event(&mut vm, "MAP.INTERACTIVESWITCH_0", "FailMidway", &[])
        .expect_err("FailMidway must fail on unhandled Behavior_SynthFail");
    assert!(!err.is_empty());
    assert!(
        bridge.drain_effects().is_empty(),
        "failed behavior dispatch must not push partial effects into pending_effects"
    );
    // Subsequent valid call must emit ONLY its own 3 effects (no leaked GatePower from FailMidway!).
    let ok_effects = bridge
        .evaluate_registered_interactive_use(&mut vm, "map.interactiveswitch_0", None)
        .expect("valid OnUsedBy after error");
    assert_eq!(
        ok_effects.len(),
        3,
        "effect_sink must be cleared on error path so next dispatch sees exactly 3 effects: {ok_effects:?}"
    );
    // Original trimmed casing from first registration is preserved on emitted effects.
    assert!(ok_effects.iter().all(|e| matches!(
        e,
        BehaviorDispatchEffect::InstanceDataSwitch { actor_path, .. }
            | BehaviorDispatchEffect::KismetRemoteEvent { actor_path, .. }
            | BehaviorDispatchEffect::AudioCue { actor_path, .. }
            if actor_path == "Map.InteractiveSwitch_0"
    )));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 5 (Real BL2 Install): MissionDefinition discovery across all 4 first-hour maps
// ---------------------------------------------------------------------------------------------------------------

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_Dynamic.upk").is_file()
            && cooked.join("SouthernShelf_Dynamic.upk").is_file()
            && cooked.join("Ice_Dynamic.upk").is_file()
            && cooked.join("Sanctuary_Dynamic.upk").is_file()
        {
            return Some(cooked);
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_all_four_first_hour_maps_mission_discovery() {
    let cooked = discover_cooked_dir().expect("local Borderlands 2 CookedPCConsole install required");
    let mut store = PackageStore::open(cooked).expect("open PackageStore");

    let first_hour_dynamic_maps = [
        "Glacial_Dynamic",
        "SouthernShelf_Dynamic",
        "Ice_Dynamic",
        "Sanctuary_Dynamic",
    ];

    for map_pkg in first_hour_dynamic_maps {
        let pkg_name = PackageName::parse(map_pkg).expect("parse package name");
        let _pkg_id = store.load(&pkg_name).expect("load map dynamic package");
        let loaded = LoadedLevelPackages::from_store(&store, &[map_pkg]);
        let discovered = WorldMissionBridge::discover_mission_definitions(&loaded);
        println!(
            "[REAL-INSTALL] {map_pkg}: discovered {} cooked MissionDefinition entries",
            discovered.len()
        );
        assert!(
            !discovered.is_empty(),
            "{map_pkg} must yield at least one cooked MissionDefinition entry"
        );
        // Every entry must have a non-empty export_path and full_path with no duplicate canonical keys.
        let mut keys = ow_core::DetSet::new();
        for asset in &discovered {
            assert!(!asset.export_path.is_empty(), "{map_pkg}: empty export_path");
            assert!(!asset.full_path.is_empty(), "{map_pkg}: empty full_path");
            let lower = asset.full_path.to_ascii_lowercase();
            let norm = lower.strip_prefix("startup.").unwrap_or(&lower).to_string();
            assert!(
                keys.insert(norm),
                "{map_pkg}: duplicate canonical mission key in discovery output for {}",
                asset.full_path
            );
        }
    }

    // Combined scan across all 4 first-hour maps + Startup must deduplicate Startup.<path> vs <path> cleanly!
    let startup_name = PackageName::parse("Startup").expect("Startup name");
    let _ = store.load(&startup_name).expect("load Startup.upk");
    let combined = LoadedLevelPackages::from_store(
        &store,
        &[
            "Glacial_Dynamic",
            "SouthernShelf_Dynamic",
            "Ice_Dynamic",
            "Sanctuary_Dynamic",
            "Startup",
        ],
    );
    let all_discovered = WorldMissionBridge::discover_mission_definitions(&combined);
    println!(
        "[REAL-INSTALL] combined (4 first-hour maps + Startup): discovered {} unique MissionDefinition entries (cap={})",
        all_discovered.len(),
        ow_host::world::mission_bridge::MAX_DISCOVERED_MISSIONS
    );
    assert!(!all_discovered.is_empty());
    let mut combined_keys = ow_core::DetSet::new();
    for asset in &all_discovered {
        let lower = asset.full_path.to_ascii_lowercase();
        let norm = lower.strip_prefix("startup.").unwrap_or(&lower).to_string();
        assert!(
            combined_keys.insert(norm),
            "combined discovery must deduplicate Startup.<path> vs <path>: {}",
            asset.full_path
        );
    }
}
