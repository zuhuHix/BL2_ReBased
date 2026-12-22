//! Wave A2-2 E2E Verification: `ow-world` 3D Physics Collision Backend (`physWalking`, `physFalling`,
//! `physNavMeshWalking`), `ow-host` `LevelCollisionProvider` adapter, and `WorldMissionBridge`
//! (`MissionScript` / `MissionSystem` + `BehaviorProviderDefinition` dispatch).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! - Synthetic tests use invented packages and geometry only (`AGENTS.md` Rule 9).
//! - The `#[ignore = "requires local BL2 install"]` test reads the user's local `Glacial_P.upk` and
//!   `Glacial_Dynamic.upk` at runtime with zero game payloads stored in the repository (`AGENTS.md` Rule 1).
//! - All host 3D physics and mission-bridge tunings remain `UNVERIFIED` against the running game.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_mission::tracker::Status;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::{StructValue, Value};
use ow_package::package::Package;
use ow_package::store::PackageStore;
use ow_package::testkit::PackageBuilder;
use ow_package::testkit::reflect::{Declarations, PropSpec, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;
use ow_world::world::mapload::game_info::WriteMark;
use ow_world::world::physics::{
    WorldCollisionProvider, clear_world_collision_provider, perform_physics_falling,
    perform_physics_nav_mesh_walking, perform_physics_walking, world_collision_provider,
};
use ow_world::world::{World, install_world_collision_provider};

use ow_host::world::{
    BehaviorDispatchEffect, LevelCollisionProvider, LoadedLevelPackages, MissionBridgeEvent,
    WorldMissionBridge, install_level_collision_provider, play_balance,
};

static NEXT_TMP: AtomicU32 = AtomicU32::new(1);

const PHYS_WALKING: u8 = 1;
const PHYS_FALLING: u8 = 2;
const PHYS_NAV_MESH_WALKING: u8 = 12;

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
// Synthetic physics package fixture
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
    for b in [
        "bDeleteMe",
        "bStatic",
        "bMovable",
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

    let pv = t.class("PhysicsVolume", actor);
    t.prop("Float", pv, "GroundFriction", 0, 0);
    t.prop("Float", pv, "FluidFriction", 0, 0);
    t.prop("Float", pv, "TerminalVelocity", 0, 0);
    t.prop("Bool", pv, "bVelocityAffectsWalking", 0, 0);
    t.prop("Struct", pv, "ZoneVelocity", 0, vec);

    let nav_handle = t.class("NavigationHandle", object);
    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "NavigationHandle", 0, nav_handle);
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

fn synthetic_gearbox_and_willow_physics_pkgs() -> (Vec<u8>, Vec<u8>) {
    let mut g = ScriptToy::with_imports(&[
        "Class",
        "ScriptStruct",
        "IntProperty",
        "BoolProperty",
        "ByteProperty",
        "ObjectProperty",
        "StructProperty",
    ]);
    let eng = g.p.add_import("Core", "Package", 0, "Engine");
    let eng_obj = g.p.add_import("Core", "Class", eng, "Object");
    let eng_pawn = g.p.add_import("Core", "Class", eng, "Pawn");
    let eng_nav = g.p.add_import("Core", "Class", eng, "NavigationHandle");

    let poly_ref = toy_struct(&mut g, eng_obj, "PolyReference", None);
    g.prop("Object", poly_ref, "NavMesh", 0, eng_obj);
    g.prop("Int", poly_ref, "PolyIdx", 0, 0);

    let gbx_nav = g.class("GearboxNavigationHandle", eng_nav);
    g.prop("Struct", gbx_nav, "Anchor", 0, poly_ref);
    g.prop("Byte", gbx_nav, "ActiveSpecialNavMeshMove", 0, 0);

    let gbx_pawn = g.class("GearboxPawn", eng_pawn);
    g.prop("Bool", gbx_pawn, "bIsDead", 0, 0);

    let mut w = ScriptToy::with_imports(&["Class", "ByteProperty"]);
    let gbx = w.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gbx_pawn_imp = w.p.add_import("Core", "Class", gbx, "GearboxPawn");
    let gbx_nav_imp = w.p.add_import("Core", "Class", gbx, "GearboxNavigationHandle");
    let wp = w.class("WillowPawn", gbx_pawn_imp);
    let _ai = w.class("WillowAIPawn", wp);
    let wnav = w.class("WillowNavigationHandle", gbx_nav_imp);
    w.prop("Byte", wnav, "FixMode", 0, 0);

    (g.p.build(), w.p.build())
}

struct PhysicsFx {
    world: World,
    dir: PathBuf,
}

impl Drop for PhysicsFx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn make_physics_fx(mode: ParityMode) -> PhysicsFx {
    let dir = std::env::temp_dir().join(format!(
        "ow-a2-phys-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_physics_pkg();
    let (gbx, wil) = synthetic_gearbox_and_willow_physics_pkgs();
    let files: [(&str, &[u8]); 3] = [
        ("Engine.upk", &eng),
        ("GearboxFramework.upk", &gbx),
        ("WillowGame.upk", &wil),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).expect("defs");
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let world = World::new(vm, play_balance().expect("balance"), &[]).expect("world");
    PhysicsFx { world, dir }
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

fn configure_test_pawn(vm: &mut Vm, class_path: &str, loc: [f32; 3], wi: ObjRef) -> ObjRef {
    let pawn = spawn_obj(vm, class_path);
    let cyl = spawn_obj(vm, "Engine.CylinderComponent");
    set_prop(vm, cyl, "CollisionRadius", Value::Float(42.0));
    set_prop(vm, cyl, "CollisionHeight", Value::Float(80.0));
    set_prop(vm, pawn, "CylinderComponent", Value::Object(Some(cyl)));
    set_prop(vm, pawn, "WorldInfo", Value::Object(Some(wi)));
    set_prop(vm, pawn, "Physics", Value::Byte(PHYS_WALKING));
    set_prop(vm, pawn, "WalkingPhysics", Value::Byte(PHYS_WALKING));
    set_prop(vm, pawn, "bRunPhysicsWithNoController", Value::Bool(true));
    set_prop(vm, pawn, "GroundSpeed", Value::Float(440.0));
    set_prop(vm, pawn, "AccelRate", Value::Float(2048.0));
    set_prop(vm, pawn, "MaxStepHeight", Value::Float(35.0));
    set_prop(vm, pawn, "WalkableFloorZ", Value::Float(0.7));
    set_prop(vm, pawn, "GravityScale", Value::Float(1.0));
    set_prop(vm, pawn, "AirControl", Value::Float(0.11));
    set_vec3(vm, pawn, "Location", loc);
    set_vec3(vm, pawn, "Velocity", [0.0, 0.0, 0.0]);
    set_vec3(vm, pawn, "Acceleration", [0.0, 0.0, 0.0]);
    pawn
}

// ---------------------------------------------------------------------------------------------------------------
// Test 1: Full 3D physWalking -> step-up -> wall-slide -> ledge -> physFalling -> landing + physNavMeshWalking
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn phys_walking_floor_wall_slide_step_up_ledge_fall_and_landing() {
    let mut fx = make_physics_fx(ParityMode::Off);
    let wi = spawn_obj(&mut fx.world.vm, "Engine.WorldInfo");
    set_prop(&mut fx.world.vm, wi, "WorldGravityZ", Value::Float(-980.0));

    // Geometry:
    // - Upper floor: X in [-500..400], Y in [-500..500], Z in [-100..0] (top at Z = 0, ledge at X = 400)
    // - Climbable step: X in [120..260], Y in [-200..200], Z in [0..24] (height 24 <= MaxStepHeight 35)
    // - Tall wall along Y = 220: X in [-500..400], Y in [220..280], Z in [0..300]
    // - Lower floor: X in [300..1200], Y in [-500..500], Z in [-300..-200] (top at Z = -200)
    let collision_world = CollisionWorld::new(vec![
        make_box_brush([-500.0, -500.0, -100.0], [400.0, 500.0, 0.0], 1),
        make_box_brush([120.0, -200.0, 0.0], [260.0, 200.0, 24.0], 2),
        make_box_brush([-500.0, 220.0, 0.0], [400.0, 280.0, 300.0], 3),
        make_box_brush([300.0, -500.0, -300.0], [1200.0, 500.0, -200.0], 4),
    ]);
    let provider = Arc::new(LevelCollisionProvider::from_collision_world(collision_world));
    install_world_collision_provider(&mut fx.world.vm, provider).expect("install provider");

    // 1. Walk along flat floor and climb the 24-uu step.
    let pawn = configure_test_pawn(&mut fx.world.vm, "Engine.Pawn", [0.0, 0.0, 80.1], wi);
    set_vec3(&mut fx.world.vm, pawn, "Acceleration", [1500.0, 0.0, 0.0]);
    for _ in 0..24 {
        perform_physics_walking(&mut fx.world.vm, pawn, 0.025).expect("walk step");
    }
    let loc_on_step = get_vec3(&fx.world.vm, pawn, "Location");
    assert_eq!(get_prop(&fx.world.vm, pawn, "Physics"), Value::Byte(PHYS_WALKING));
    assert!(
        loc_on_step[0] > 140.0 && loc_on_step[0] < 260.0,
        "expected pawn to climb onto step X=[120..260], got {:?}",
        loc_on_step
    );
    assert!(
        (loc_on_step[2] - 104.03125).abs() < 0.5,
        "expected pawn center Z ~104.03 on Z=24 step, got {}",
        loc_on_step[2]
    );

    // 2. Wall-slide along tall wall at Y = 220 (capsule radius 42 => center Y <= 178).
    let wall_pawn = configure_test_pawn(&mut fx.world.vm, "Engine.Pawn", [0.0, 165.0, 80.1], wi);
    set_vec3(&mut fx.world.vm, wall_pawn, "Acceleration", [1200.0, 1200.0, 0.0]);
    for _ in 0..15 {
        perform_physics_walking(&mut fx.world.vm, wall_pawn, 0.02).expect("wall slide");
    }
    let loc_wall = get_vec3(&fx.world.vm, wall_pawn, "Location");
    assert_eq!(get_prop(&fx.world.vm, wall_pawn, "Physics"), Value::Byte(PHYS_WALKING));
    assert!(
        loc_wall[0] > 20.0,
        "expected pawn to slide along +X against wall, got {:?}",
        loc_wall
    );
    assert!(
        loc_wall[1] <= 178.5,
        "pawn must not penetrate wall at Y=220 (radius 42 => max center Y ~178), got {}",
        loc_wall[1]
    );

    // 3. Walk off the X = 400 ledge -> transition to PHYS_Falling -> fall under gravity -> land on Z = -200 floor!
    let ledge_pawn = configure_test_pawn(&mut fx.world.vm, "Engine.Pawn", [370.0, 0.0, 80.1], wi);
    set_vec3(&mut fx.world.vm, ledge_pawn, "Velocity", [400.0, 0.0, 0.0]);
    set_vec3(&mut fx.world.vm, ledge_pawn, "Acceleration", [1500.0, 0.0, 0.0]);
    let mut entered_falling = false;
    for _ in 0..30 {
        perform_physics_walking(&mut fx.world.vm, ledge_pawn, 0.02).expect("walk off ledge");
        if get_prop(&fx.world.vm, ledge_pawn, "Physics") == Value::Byte(PHYS_FALLING) {
            entered_falling = true;
            break;
        }
    }
    assert!(entered_falling, "walking off X=400 ledge must transition to PHYS_Falling");

    // Fall under gravity (-980 uu/s^2) until landing on lower Z = -200 floor (center Z ~ -120).
    set_vec3(&mut fx.world.vm, ledge_pawn, "Acceleration", [0.0, 0.0, 0.0]);
    let mut landed = false;
    for _ in 0..80 {
        perform_physics_falling(&mut fx.world.vm, ledge_pawn, 0.02).expect("fall tick");
        if get_prop(&fx.world.vm, ledge_pawn, "Physics") == Value::Byte(PHYS_WALKING) {
            landed = true;
            break;
        }
    }
    assert!(landed, "falling pawn must land on lower Z=-200 floor and return to PHYS_Walking");
    let loc_landed = get_vec3(&fx.world.vm, ledge_pawn, "Location");
    let vel_landed = get_vec3(&fx.world.vm, ledge_pawn, "Velocity");
    assert!(
        (loc_landed[2] - (-119.96875)).abs() < 1.0,
        "expected landed pawn center Z ~-120.0 on Z=-200 floor, got {:?}",
        loc_landed
    );
    assert!(
        vel_landed[2].abs() < 1e-4,
        "landing must zero downward Velocity.Z, got {:?}",
        vel_landed
    );

    // 4. GearboxPawn.physNavMeshWalking routes cleanly through 3D walking and preserves PHYS_NavMeshWalking!
    let nav_pawn = configure_test_pawn(&mut fx.world.vm, "GearboxFramework.GearboxPawn", [-100.0, 0.0, 80.1], wi);
    let ctrl = spawn_obj(&mut fx.world.vm, "Engine.Controller");
    let nav = spawn_obj(&mut fx.world.vm, "WillowGame.WillowNavigationHandle");
    set_prop(&mut fx.world.vm, nav, "FixMode", Value::Byte(0));
    set_prop(&mut fx.world.vm, ctrl, "NavigationHandle", Value::Object(Some(nav)));
    set_prop(&mut fx.world.vm, nav_pawn, "Controller", Value::Object(Some(ctrl)));
    set_prop(&mut fx.world.vm, nav_pawn, "bDesiredRotationSet", Value::Bool(true));
    set_prop(&mut fx.world.vm, nav_pawn, "Physics", Value::Byte(PHYS_NAV_MESH_WALKING));
    set_prop(&mut fx.world.vm, nav_pawn, "WalkingPhysics", Value::Byte(PHYS_NAV_MESH_WALKING));
    set_vec3(&mut fx.world.vm, nav_pawn, "Acceleration", [1000.0, 0.0, 0.0]);
    for _ in 0..10 {
        perform_physics_nav_mesh_walking(&mut fx.world.vm, nav_pawn, 0.02).expect("navmesh walk");
    }
    let nav_loc = get_vec3(&fx.world.vm, nav_pawn, "Location");
    assert_eq!(
        get_prop(&fx.world.vm, nav_pawn, "Physics"),
        Value::Byte(PHYS_NAV_MESH_WALKING),
        "grounded GearboxPawn must preserve PHYS_NavMeshWalking"
    );
    assert!(nav_loc[0] > -95.0, "navmesh walking pawn must advance along +X, got {:?}", nav_loc);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 2: Reference mode and no-provider Off mode preserve identical NotYet / preflight behavior
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn reference_and_no_provider_preserve_exact_not_yet_preflight() {
    // A. ParityMode::Reference refuses installing provider (no-op) and all 3 physics entries refuse write-free NotPorted.
    let mut ref_fx = make_physics_fx(ParityMode::Reference);
    let wi_ref = spawn_obj(&mut ref_fx.world.vm, "Engine.WorldInfo");
    let pawn_ref = configure_test_pawn(&mut ref_fx.world.vm, "GearboxFramework.GearboxPawn", [0.0, 0.0, 80.1], wi_ref);
    let col = Arc::new(RwLock::new(ow_assets::movement::level::LevelCollision::from_world(
        CollisionWorld::new(vec![make_box_brush([-500.0, -500.0, -50.0], [500.0, 500.0, 0.0], 1)]),
        ow_core::DetMap::new(),
    )));
    install_level_collision_provider(&mut ref_fx.world, col).expect("noop in reference");
    assert!(world_collision_provider(&ref_fx.world.vm).is_none());

    let mark_ref = WriteMark::now(&ref_fx.world.vm);
    for res in [
        perform_physics_walking(&mut ref_fx.world.vm, pawn_ref, 0.05),
        perform_physics_falling(&mut ref_fx.world.vm, pawn_ref, 0.05),
        perform_physics_nav_mesh_walking(&mut ref_fx.world.vm, pawn_ref, 0.05),
    ] {
        let err = res.expect_err("Reference mode must refuse");
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    }
    assert!(mark_ref.still(&ref_fx.world.vm), "Reference refusals must be write-free");

    // B. ParityMode::Off without a collision provider preserves exact LayerAbsent refusals.
    let mut off_fx = make_physics_fx(ParityMode::Off);
    clear_world_collision_provider(&mut off_fx.world.vm).expect("clear");
    let wi_off = spawn_obj(&mut off_fx.world.vm, "Engine.WorldInfo");
    let pawn_off = configure_test_pawn(&mut off_fx.world.vm, "GearboxFramework.GearboxPawn", [0.0, 0.0, 80.1], wi_off);
    let ctrl = spawn_obj(&mut off_fx.world.vm, "Engine.Controller");
    let nav = spawn_obj(&mut off_fx.world.vm, "WillowGame.WillowNavigationHandle");
    set_prop(&mut off_fx.world.vm, ctrl, "NavigationHandle", Value::Object(Some(nav)));
    set_prop(&mut off_fx.world.vm, pawn_off, "Controller", Value::Object(Some(ctrl)));
    set_prop(&mut off_fx.world.vm, pawn_off, "bDesiredRotationSet", Value::Bool(true));
    set_vec3(&mut off_fx.world.vm, pawn_off, "Velocity", [200.0, 0.0, 0.0]);

    let mark_off = WriteMark::now(&off_fx.world.vm);
    let err_walk = perform_physics_walking(&mut off_fx.world.vm, pawn_off, 0.05).expect_err("no provider walk");
    assert!(matches!(err_walk, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))));
    let err_fall = perform_physics_falling(&mut off_fx.world.vm, pawn_off, 0.05).expect_err("no provider fall");
    assert!(matches!(err_fall, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))));
    let err_nav = perform_physics_nav_mesh_walking(&mut off_fx.world.vm, pawn_off, 0.05).expect_err("no provider nav");
    assert!(matches!(err_nav, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))));
    assert!(mark_off.still(&off_fx.world.vm), "no-provider Off refusals must be write-free");
}

// ---------------------------------------------------------------------------------------------------------------
// Test 3: LevelCollisionProvider direct sweep_capsule, find_floor, encroaches_world, dynamic toggle
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn level_collision_provider_box_floor_wall_and_dynamic_source_toggle() {
    let cw = CollisionWorld::new(vec![
        make_box_brush([-500.0, -500.0, -100.0], [500.0, 500.0, 0.0], 10),
        make_box_brush([100.0, -500.0, 0.0], [150.0, 500.0, 300.0], 20),
    ]);
    let provider = LevelCollisionProvider::from_collision_world(cw);

    // find_floor finds Z = 0 surface with walkable normal [0, 0, 1].
    let floor = provider
        .find_floor([0.0, 0.0, 120.0], 42.0, 80.0, 100.0)
        .expect("floor hit");
    assert!(floor.walkable);
    assert!((floor.floor_z - 0.03125).abs() < 0.05, "floor_z {}", floor.floor_z);
    assert!((floor.normal[2] - 1.0).abs() < 1e-4, "normal {:?}", floor.normal);

    // encroaches_world detects penetration inside floor/wall vs open space.
    assert!(provider.encroaches_world([125.0, 0.0, 100.0], 42.0, 80.0));
    assert!(!provider.encroaches_world([0.0, 0.0, 120.0], 42.0, 80.0));

    // sweep_capsule stops against the wall at X = 100 (radius 42 => center X ~ 58).
    let blocked = provider.sweep_capsule([0.0, 0.0, 100.0], [200.0, 0.0, 0.0], 42.0, 80.0);
    assert!(blocked.hit);
    assert!(blocked.fraction < 0.5);
    assert!((blocked.end[0] - 58.0).abs() < 0.5, "blocked end {:?}", blocked.end);
    assert!(blocked.normal[0] < -0.9, "wall normal {:?}", blocked.normal);

    // Disable dynamic source 20 -> same sweep passes cleanly through X = 200!
    provider.set_source_enabled(20, false);
    let clear = provider.sweep_capsule([0.0, 0.0, 100.0], [200.0, 0.0, 0.0], 42.0, 80.0);
    assert!(!clear.hit);
    assert!((clear.fraction - 1.0).abs() < 1e-5);
    assert!((clear.end[0] - 200.0).abs() < 1e-3);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 4: WorldMissionBridge synthetic mission lifecycle + BehaviorProviderDefinition dispatch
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
    let mut d = Declarations::new(&[]);
    let object = obj_imp(&mut d.p);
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

fn synth_mission_and_interactive_pkg() -> Vec<u8> {
    let mut p = PackageBuilder::new_empty();
    let none = p.none();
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
    let c_vfx = p.add_import("Core", "Class", gearbox, "Behavior_SpawnParticleSystem");

    // 1. MissionDefinition: M_SynthTest
    let mission = p.add_export(c_mission, "M_SynthTest", Vec::new());

    let mut obj1_pl = 0i32.to_le_bytes().to_vec();
    obj1_pl.extend(p.int_tag("ObjectiveCount", 2));
    obj1_pl.extend(p.str_tag("ProgressMessage", "Collect cores"));
    obj1_pl.extend_from_slice(&none);
    let obj1 = p.add_export(c_obj, "ObjCollect", obj1_pl);
    p.set_outer(obj1, mission);

    let mut obj2_pl = 0i32.to_le_bytes().to_vec();
    obj2_pl.extend(p.int_tag("ObjectiveCount", 1));
    obj2_pl.extend(p.str_tag("ProgressMessage", "Flip breaker"));
    obj2_pl.extend_from_slice(&none);
    let obj2 = p.add_export(c_obj, "ObjActivate", obj2_pl);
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

    // Mission behavior provider firing a RemoteEvent on mission activation (Default link id 7).
    let m_bpd = p.add_export(c_bpd, "M_SynthTestBpd", Vec::new());
    p.set_outer(m_bpd, mission);
    let mut rem_pl = 0i32.to_le_bytes().to_vec();
    rem_pl.extend(p.name_tag("EventName", "RE_MissionStarted"));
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
    m_tags.extend(p.str_tag("MissionName", "Synthetic Test Mission"));
    m_tags.extend(p.str_tag("MissionSummary", "Test summary"));
    m_tags.extend(p.bool_tag("bPlotCritical", true));
    m_tags.extend_from_slice(&none);
    p.set_payload(mission, m_tags);

    // 2. Interactive Actor BehaviorProviderDefinition: InteractiveBpd
    let i_bpd = p.add_export(c_bpd, "InteractiveBpd", Vec::new());

    let mut sw_pl = 0i32.to_le_bytes().to_vec();
    sw_pl.extend(p.name_tag("SwitchName", "PowerSwitch"));
    sw_pl.extend(p.int_tag("NewValue", 1));
    sw_pl.extend_from_slice(&none);
    let beh_sw = p.add_export(c_switch, "BehSwitch", sw_pl);
    p.set_outer(beh_sw, i_bpd);

    let mut k_pl = 0i32.to_le_bytes().to_vec();
    k_pl.extend(p.name_tag("EventName", "RE_GateOpened"));
    k_pl.extend_from_slice(&none);
    let beh_k = p.add_export(c_kismet, "BehKismet", k_pl);
    p.set_outer(beh_k, i_bpd);

    let mut ak_pl = 0i32.to_le_bytes().to_vec();
    ak_pl.extend(p.name_tag("EventName", "Ak_SwitchClick"));
    ak_pl.extend_from_slice(&none);
    let beh_ak = p.add_export(c_ak, "BehAk", ak_pl);
    p.set_outer(beh_ak, i_bpd);

    let mut vfx_pl = 0i32.to_le_bytes().to_vec();
    vfx_pl.extend(p.name_tag("TemplateName", "FX_Sparks"));
    vfx_pl.extend_from_slice(&none);
    let beh_vfx = p.add_export(c_vfx, "BehVfx", vfx_pl);
    p.set_outer(beh_vfx, i_bpd);

    {
        let mut user = p.name_tag("EventName", "OnUsedBy");
        user.extend_from_slice(&none);
        let mut ev = p.struct_tag("UserData", "BehaviorEventUserData", &user);
        ev.extend(sub_tag(&mut p, "OutputVariables", 0, 0));
        ev.extend(sub_tag(&mut p, "OutputLinks", 0, 4));
        ev.extend_from_slice(&none);

        let mut bdata = Vec::new();
        for &b in &[beh_sw, beh_k, beh_ak, beh_vfx] {
            bdata.extend(p.object_tag("Behavior", b));
            bdata.extend(sub_tag(&mut p, "LinkedVariables", 0, 0));
            bdata.extend(sub_tag(&mut p, "OutputLinks", 0, 0));
            bdata.extend_from_slice(&none);
        }

        let mut ldata = Vec::new();
        for idx in 0..4i32 {
            // Link id -1 (0xFF in top byte) so fire_event with link_id = -1 takes all 4 links.
            ldata.extend(p.int_tag("LinkIdAndLinkedBehavior", idx | (-1i32 << 24)));
            ldata.extend(p.float_tag("ActivateDelay", 0.0));
            ldata.extend_from_slice(&none);
        }

        let mut seq = p.name_tag("BehaviorSequenceName", "UseSequence");
        seq.extend(p.bool_tag("bEnabledOnSpawn", true));
        seq.extend(p.array_tag("EventData2", 1, &ev));
        seq.extend(p.array_tag("BehaviorData2", 4, &bdata));
        seq.extend(p.array_tag("ConsolidatedOutputLinkData", 4, &ldata));
        seq.extend_from_slice(&none);

        let mut pl = 0i32.to_le_bytes().to_vec();
        pl.extend(p.array_tag("BehaviorSequences", 1, &seq));
        pl.extend_from_slice(&none);
        p.set_payload(i_bpd, pl);
    }

    p.build()
}

#[test]
fn world_mission_bridge_synthetic_mission_and_interactive_behaviors() {
    let dir = std::env::temp_dir().join(format!(
        "ow-a2-mission-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let core = synth_core_pkg();
    let eng = synth_engine_mission_pkg();
    let gbx = synth_gearbox_mission_pkg();
    let wil = synth_willow_mission_pkg();
    let syn = synth_mission_and_interactive_pkg();
    let files: [(&str, &[u8]); 5] = [
        ("Core.upk", &core),
        ("Engine.upk", &eng),
        ("GearboxFramework.upk", &gbx),
        ("WillowGame.upk", &wil),
        ("SynthMission.upk", &syn),
    ];

    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("synthetic defs");
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    ow_behavior::handlers::Pack.register(&mut vm).expect("behavior pack");

    // Preload SynthMission package into the store so LoadedLevelPackages captures it cleanly.
    let pkg_name = PackageName::parse("SynthMission").expect("pkg name");
    let pkg_id = vm.defs.code_mut().1.load(&pkg_name).expect("load SynthMission");
    let loaded = LoadedLevelPackages::from_store(vm.defs.packages(), &["SynthMission"]);

    let mut bridge = WorldMissionBridge::new();
    let report = bridge.register_from_loaded_packages(&mut vm, &loaded);
    assert_eq!(report.discovered.len(), 1, "{report:?}");
    assert_eq!(report.registered, 1, "{report:?}");
    assert!(report.skipped.is_empty(), "{report:?}");
    assert_eq!(report.discovered[0].full_path, "SynthMission.M_SynthTest");

    // Start mission -> Active + initial objective set activated + RemoteEvent fired!
    assert!(bridge.start_mission(&mut vm, "M_SynthTest").expect("start"));
    let start_events = bridge.drain_events();
    assert!(start_events.iter().any(|e| matches!(e, MissionBridgeEvent::MissionStarted { .. })), "{start_events:?}");
    assert!(start_events.iter().any(|e| matches!(e, MissionBridgeEvent::ObjectiveSetActivated { .. })), "{start_events:?}");
    assert!(
        start_events.iter().any(|e| matches!(e, MissionBridgeEvent::RemoteEvent { event_name, .. } if event_name == "RE_MissionStarted")),
        "{start_events:?}"
    );

    let snap1 = bridge.active_mission_snapshot().expect("active snapshot");
    assert_eq!(snap1.status, Status::Active);
    assert_eq!(snap1.objectives.len(), 1);
    assert_eq!(snap1.objectives[0].name, "ObjCollect");
    assert_eq!(snap1.objectives[0].progress, 0);
    assert_eq!(snap1.objectives[0].required, 2);

    // Objective increment 1/2 -> still Active.
    assert!(bridge.update_objective(&mut vm, "M_SynthTest", "ObjCollect", 0).expect("inc 1"));
    let snap2 = bridge.active_mission_snapshot().expect("snap 2");
    assert_eq!(snap2.objectives[0].progress, 1);
    assert!(!snap2.objectives[0].complete);

    // Objective increment 2/2 -> completes ObjCollect & auto-advances to Set2 (ObjActivate)!
    assert!(bridge.update_objective(&mut vm, "M_SynthTest", "ObjCollect", 0).expect("inc 2"));
    let inc_events = bridge.drain_events();
    assert!(
        inc_events.iter().any(|e| matches!(e, MissionBridgeEvent::ObjectiveCompleted { objective_name, .. } if objective_name == "ObjCollect")),
        "{inc_events:?}"
    );
    let snap3 = bridge.active_mission_snapshot().expect("snap 3");
    assert_eq!(snap3.status, Status::Active);
    assert_eq!(snap3.objectives[0].name, "ObjActivate");

    // Objective increment on ObjActivate -> ReadyToTurnIn!
    assert!(bridge.update_objective(&mut vm, "M_SynthTest", "ObjActivate", 0).expect("inc 3"));
    let ready_events = bridge.drain_events();
    assert!(
        ready_events.iter().any(|e| matches!(e, MissionBridgeEvent::MissionReadyToTurnIn { .. })),
        "{ready_events:?}"
    );
    assert_eq!(
        bridge.mission_snapshot("M_SynthTest").expect("snap ready").status,
        Status::ReadyToTurnIn
    );

    // Turn in -> Complete!
    assert!(bridge.complete_mission(&mut vm, "M_SynthTest").expect("complete"));
    let done_events = bridge.drain_events();
    assert!(
        done_events.iter().any(|e| matches!(e, MissionBridgeEvent::MissionCompleted { .. })),
        "{done_events:?}"
    );
    assert_eq!(
        bridge.mission_snapshot("M_SynthTest").expect("snap done").status,
        Status::Complete
    );

    // Evaluate interactive actor BehaviorProviderDefinition (`OnUsedBy`) -> switch + Kismet + audio + VFX!
    let bpd_export = vm
        .defs
        .packages()
        .get(pkg_id)
        .find_export("InteractiveBpd")
        .expect("find export")
        .expect("InteractiveBpd present");
    let bpd_obj = vm
        .defs
        .load_export(&mut vm.space, pkg_id, bpd_export, PropertyPrefix::Ordinary)
        .expect("load InteractiveBpd");
    let effects = bridge
        .evaluate_interactive_use(&mut vm, "Synth.InteractiveBreaker_0", bpd_obj, None)
        .expect("evaluate interactive use");
    assert_eq!(effects.len(), 4, "{effects:?}");
    assert!(effects.contains(&BehaviorDispatchEffect::InstanceDataSwitch {
        actor_path: "Synth.InteractiveBreaker_0".to_string(),
        switch_name: "PowerSwitch".to_string(),
        new_value: 1,
    }));
    assert!(effects.contains(&BehaviorDispatchEffect::KismetRemoteEvent {
        actor_path: "Synth.InteractiveBreaker_0".to_string(),
        event_name: "RE_GateOpened".to_string(),
    }));
    assert!(effects.contains(&BehaviorDispatchEffect::AudioCue {
        actor_path: "Synth.InteractiveBreaker_0".to_string(),
        event_name: "Ak_SwitchClick".to_string(),
    }));
    assert!(effects.contains(&BehaviorDispatchEffect::VfxCue {
        actor_path: "Synth.InteractiveBreaker_0".to_string(),
        template_path: "FX_Sparks".to_string(),
    }));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------------------------------------------
// Test 5 (Real BL2 Install): Glacial_P 3D LevelCollision + Glacial_Dynamic MissionDefinition discovery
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
        if cooked.join("Glacial_P.upk").is_file() && cooked.join("Glacial_Dynamic.upk").is_file() {
            return Some(cooked);
        }
    }
    None
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_glacial_p_level_collision_and_mission_discovery() {
    let cooked = discover_cooked_dir().expect("local Borderlands 2 CookedPCConsole install required");

    // 1. Load real Glacial_P LevelCollision (terrain + BSP + hulls + per-poly) and wrap in LevelCollisionProvider.
    let (map_name, map_file) =
        ow_assets::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
    let loaded = ow_assets::movement::sanctuary::load_for_play_at(&cooked, &map_name, map_file.as_deref())
        .expect("load Glacial_P scene & collision");
    let brush_count = loaded.collision.world.brushes().len();
    assert!(brush_count > 0, "Glacial_P must have collision brushes");

    let provider = Arc::new(LevelCollisionProvider::from_level_collision(loaded.collision));
    let claptrap_probe = [44000.0_f32, 31200.0_f32, 7750.0_f32];
    let floor = provider
        .find_floor(claptrap_probe, 42.0, 80.0, 2000.0)
        .expect("Glacial_P LevelCollisionProvider must find real snow ground under Claptrap spawn");
    println!(
        "[REAL-INSTALL] Glacial_P brushes={brush_count}, floor under Claptrap spawn {:?}: z={}, normal={:?}, walkable={}",
        claptrap_probe, floor.floor_z, floor.normal, floor.walkable
    );
    assert!(floor.walkable, "ground under Claptrap spawn must be walkable: {floor:?}");
    assert!(floor.floor_z.is_finite() && floor.floor_z <= claptrap_probe[2]);

    // 2. Run real ow-world perform_physics_falling -> landing -> perform_physics_walking on Glacial_P's snow!
    let mut fx = make_physics_fx(ParityMode::Off);
    install_world_collision_provider(&mut fx.world.vm, Arc::clone(&provider) as Arc<dyn WorldCollisionProvider>)
        .expect("install Glacial_P collision provider");
    let wi = spawn_obj(&mut fx.world.vm, "Engine.WorldInfo");
    set_prop(&mut fx.world.vm, wi, "WorldGravityZ", Value::Float(-980.0));
    let drop_start = [claptrap_probe[0], claptrap_probe[1], floor.floor_z + 180.0];
    let pawn = configure_test_pawn(&mut fx.world.vm, "Engine.Pawn", drop_start, wi);
    set_prop(&mut fx.world.vm, pawn, "Physics", Value::Byte(PHYS_FALLING));

    let mut landed = false;
    for _ in 0..80 {
        perform_physics_falling(&mut fx.world.vm, pawn, 0.02).expect("Glacial_P fall tick");
        if get_prop(&fx.world.vm, pawn, "Physics") == Value::Byte(PHYS_WALKING) {
            landed = true;
            break;
        }
    }
    assert!(landed, "pawn dropped over Glacial_P snow must land cleanly in PHYS_Walking");
    let landed_loc = get_vec3(&fx.world.vm, pawn, "Location");
    assert!(
        landed_loc[2] >= floor.floor_z + 75.0 && landed_loc[2] <= floor.floor_z + 95.0,
        "landed pawn must rest on real Glacial_P snow (floor_z={}), got {:?}",
        floor.floor_z,
        landed_loc
    );

    // Walk 30 ticks across the snow without falling through!
    set_vec3(&mut fx.world.vm, pawn, "Acceleration", [800.0, 0.0, 0.0]);
    for _ in 0..30 {
        let mode = get_prop(&fx.world.vm, pawn, "Physics");
        if mode == Value::Byte(PHYS_WALKING) {
            perform_physics_walking(&mut fx.world.vm, pawn, 0.02).expect("Glacial_P walk tick");
        } else {
            perform_physics_falling(&mut fx.world.vm, pawn, 0.02).expect("Glacial_P slope fall tick");
        }
    }
    let walked_loc = get_vec3(&fx.world.vm, pawn, "Location");
    println!(
        "[REAL-INSTALL] Glacial_P pawn landed={:?}, walked={:?}, mode={:?}",
        landed_loc,
        walked_loc,
        get_prop(&fx.world.vm, pawn, "Physics")
    );
    assert!(
        walked_loc[2] > floor.floor_z - 500.0 && walked_loc[2].is_finite(),
        "pawn must not fall through Glacial_P snow: {:?}",
        walked_loc
    );

    // 3. Discover real cooked MissionDefinition references in Glacial_Dynamic.upk via WorldMissionBridge!
    let mut store = PackageStore::open(cooked.clone()).expect("open PackageStore");
    let dyn_name = PackageName::parse("Glacial_Dynamic").expect("pkg name");
    let _dyn_id = store.load(&dyn_name).expect("load Glacial_Dynamic.upk");
    let loaded_pkgs = LoadedLevelPackages::from_store(&store, &["Glacial_Dynamic"]);
    let discovered = WorldMissionBridge::discover_mission_definitions(&loaded_pkgs);
    let paths: Vec<&str> = discovered.iter().map(|m| m.full_path.as_str()).collect();
    println!(
        "[REAL-INSTALL] Glacial_Dynamic.upk discovered {} MissionDefinition entries (first 8): {:?}",
        discovered.len(),
        &paths[..paths.len().min(8)]
    );
    assert!(
        !discovered.is_empty(),
        "Glacial_Dynamic.upk must yield real cooked MissionDefinition entries"
    );
    assert!(
        discovered.iter().any(|m| m.export_path.contains("M_Ep1_Champion")),
        "expected Glacial_Dynamic.upk to reference GD_Episode01.M_Ep1_Champion, got {paths:?}"
    );
    assert!(
        discovered
            .iter()
            .any(|m| m.export_path.contains("M_Ep2_Henchman") || m.export_path.contains("M_Ep2")),
        "expected Glacial_Dynamic.upk to reference Episode 02 MissionDefinition, got {paths:?}"
    );
    // Also verify single-package direct scan matches.
    let pkg = Package::load(&cooked.join("Glacial_Dynamic.upk")).expect("load Glacial_Dynamic.upk direct");
    let direct = WorldMissionBridge::discover_mission_definitions_in_package(&pkg);
    assert_eq!(direct.len(), discovered.len());
}
