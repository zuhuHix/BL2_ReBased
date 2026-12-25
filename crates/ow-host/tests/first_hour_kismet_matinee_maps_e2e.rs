//! Wave 4 (`w4-vm-ai-world`) E2E verification suite:
//! 1. All 4 Wave A2-2 `ow-world/src/world/physics.rs` polish fixes (synthetic):
//!    - Zero-length impact normal early break in `preflight_falling_3d` (no wasted slide iterations on
//!      `solid_block_brush`);
//!    - 3D acute-corner `slide_normals` crease guard in `preflight_falling_3d`;
//!    - `WalkingPhysics` preservation when a `PHYS_NavMeshWalking` pawn falls off a ledge and lands;
//!    - `Base` property `PropKind::Object` preflight before `commit_walk_plan` writes `Value::Object(None)`.
//! 2. Multi-sequence Kismet + Matinee visibility, remote-event, switch, and trigger chaining (synthetic).
//! 3. Real-install `#[ignore = "requires local BL2 install"]` proof loading and stepping real cooked
//!    Kismet & Matinee sequences across ALL FOUR first-hour maps: `Glacial_P`, `SouthernShelf_P`,
//!    `Ice_P`, and `Sanctuary_P`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).
//! - Non-ignored tests use 100% synthetic fixtures (`AGENTS.md` Rule 9).
//! - Ignored tests read the user's local BL2 install at runtime with zero game payloads stored in the
//!   repository (`AGENTS.md` Rule 1).
//! - All host 3D physics and Kismet/Matinee runtime behaviors remain `UNVERIFIED` against `Borderlands2.exe`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_attr::AttributeSystem;
use ow_core::{DetSet, ParityMode};
use ow_defs::identity::IdentityPolicy;
use ow_defs::DefStore;
use ow_host::world::kismet_runtime::{
    KismetRuntime, install_kismet_runtime, kismet_runtime_of, take_frame_outputs,
};
use ow_host::world::matinee::{Input as MatineeInput, MatineeRuntime, Start};
use ow_host::world::{
    LevelCollisionProvider, build_installed, play_balance, take_kismet_frame_outputs,
};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::world::mapload::game_info::WriteMark;
use ow_world::world::physics::{
    CapsuleSweepHit, FloorTraceHit, WorldCollisionProvider, perform_physics_falling,
    perform_physics_nav_mesh_walking, perform_physics_walking,
};
use ow_world::world::{World, install_world_collision_provider};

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

fn synthetic_engine_physics_pkg(bad_base_prop: bool) -> Vec<u8> {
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
    if bad_base_prop {
        t.prop("Int", actor, "Base", 0, 0);
    } else {
        t.prop("Object", actor, "Base", 0, object);
    }
    for o in ["WorldInfo", "PhysicsVolume", "CollisionComponent"] {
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

fn synthetic_gearbox_and_willow_pkgs() -> (Vec<u8>, Vec<u8>) {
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

fn make_physics_fx(bad_base_prop: bool) -> PhysicsFx {
    let dir = std::env::temp_dir().join(format!(
        "ow-w4-phys-{}-{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_physics_pkg(bad_base_prop);
    let (gbx, wil) = synthetic_gearbox_and_willow_pkgs();
    let files: [(&str, &[u8]); 3] = [
        ("Engine.upk", &eng),
        ("GearboxFramework.upk", &gbx),
        ("WillowGame.upk", &wil),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("defs");
    let vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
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

fn configure_pawn(vm: &mut Vm, class_path: &str, loc: [f32; 3], wi: ObjRef) -> ObjRef {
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

// =================================================================================================
// 1. Physics Polish Tests (All 4 Wave A2-2 Helium Fixes)
// =================================================================================================

struct ZeroNormalProvider {
    sweep_calls: Arc<AtomicUsize>,
}

impl WorldCollisionProvider for ZeroNormalProvider {
    fn sweep_capsule(&self, start: [f32; 3], _delta: [f32; 3], _r: f32, _h: f32) -> CapsuleSweepHit {
        self.sweep_calls.fetch_add(1, Ordering::SeqCst);
        CapsuleSweepHit {
            fraction: 0.0,
            end: start,
            normal: [0.0, 0.0, 0.0],
            hit: true,
            start_penetrating: true,
        }
    }

    fn find_floor(&self, _origin: [f32; 3], _r: f32, _h: f32, _max_drop: f32) -> Option<FloorTraceHit> {
        None
    }

    fn encroaches_world(&self, _center: [f32; 3], _r: f32, _h: f32) -> bool {
        true
    }
}

#[test]
fn physics_falling_zero_normal_breaks_immediately_without_wasting_slide_iters() {
    let mut fx = make_physics_fx(false);
    let wi = spawn_obj(&mut fx.world.vm, "Engine.WorldInfo");
    set_prop(&mut fx.world.vm, wi, "WorldGravityZ", Value::Float(-980.0));

    let calls = Arc::new(AtomicUsize::new(0));
    let provider = Arc::new(ZeroNormalProvider {
        sweep_calls: Arc::clone(&calls),
    });
    install_world_collision_provider(&mut fx.world.vm, provider).expect("install");

    let pawn = configure_pawn(&mut fx.world.vm, "Engine.Pawn", [0.0, 0.0, 100.0], wi);
    set_prop(&mut fx.world.vm, pawn, "Physics", Value::Byte(PHYS_FALLING));
    set_vec3(&mut fx.world.vm, pawn, "Velocity", [200.0, 0.0, -150.0]);

    // Single substep (dt = 0.02 <= MAX_FALLING_SUBSTEP = 0.05): must invoke sweep_capsule EXACTLY ONCE,
    // not MAX_SLIDE_ITERS (4) times!
    perform_physics_falling(&mut fx.world.vm, pawn, 0.02).expect("falling tick");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "zero-length impact normal must break out of slide loop immediately on iteration 1"
    );
}

struct AcuteCornerFallingProvider {
    sweep_calls: Arc<AtomicUsize>,
}

impl WorldCollisionProvider for AcuteCornerFallingProvider {
    fn sweep_capsule(&self, start: [f32; 3], delta: [f32; 3], _r: f32, _h: f32) -> CapsuleSweepHit {
        let idx = self.sweep_calls.fetch_add(1, Ordering::SeqCst);
        // Acute 60-degree 3D corner: wall 1 has normal (-1, 0, 0), wall 2 has normal (0.5, -0.8660254, 0).
        // Sliding along wall 1 then projecting onto wall 2 yields a slide vector with negative dot product
        // against wall 1 -> must trigger the acute-corner crease guard on iteration 2!
        let normal = if idx % 2 == 0 {
            [-1.0, 0.0, 0.0]
        } else {
            [0.5, -0.866_025_4, 0.0]
        };
        CapsuleSweepHit {
            fraction: 0.25,
            end: [
                start[0] + delta[0] * 0.25,
                start[1] + delta[1] * 0.25,
                start[2] + delta[2] * 0.25,
            ],
            normal,
            hit: true,
            start_penetrating: false,
        }
    }

    fn find_floor(&self, _origin: [f32; 3], _r: f32, _h: f32, _max_drop: f32) -> Option<FloorTraceHit> {
        None
    }

    fn encroaches_world(&self, _center: [f32; 3], _r: f32, _h: f32) -> bool {
        false
    }
}

#[test]
fn physics_falling_acute_corner_crease_guard_stops_oscillation_and_zeroes_velocity() {
    let mut fx = make_physics_fx(false);
    let wi = spawn_obj(&mut fx.world.vm, "Engine.WorldInfo");
    set_prop(&mut fx.world.vm, wi, "WorldGravityZ", Value::Float(-980.0));

    let calls = Arc::new(AtomicUsize::new(0));
    let provider = Arc::new(AcuteCornerFallingProvider {
        sweep_calls: Arc::clone(&calls),
    });
    install_world_collision_provider(&mut fx.world.vm, provider).expect("install");

    let pawn = configure_pawn(&mut fx.world.vm, "Engine.Pawn", [0.0, 0.0, 200.0], wi);
    set_prop(&mut fx.world.vm, pawn, "Physics", Value::Byte(PHYS_FALLING));
    set_vec3(&mut fx.world.vm, pawn, "Velocity", [300.0, 300.0, -100.0]);

    perform_physics_falling(&mut fx.world.vm, pawn, 0.02).expect("falling corner tick");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "acute-corner crease guard must break on iteration 2 instead of oscillating for MAX_SLIDE_ITERS"
    );
    let vel = get_vec3(&fx.world.vm, pawn, "Velocity");
    assert_eq!(vel, [0.0, 0.0, 0.0], "acute-corner crease guard must zero velocity");
}

#[test]
fn physics_nav_mesh_walking_falling_off_ledge_restores_walking_physics_on_landing() {
    let mut fx = make_physics_fx(false);
    let wi = spawn_obj(&mut fx.world.vm, "Engine.WorldInfo");
    set_prop(&mut fx.world.vm, wi, "WorldGravityZ", Value::Float(-980.0));

    // Upper ledge ending at X = 200 (top Z = 0); lower floor at Z = -150.
    let cw = CollisionWorld::new(vec![
        make_box_brush([-500.0, -500.0, -100.0], [200.0, 500.0, 0.0], 1),
        make_box_brush([100.0, -500.0, -250.0], [800.0, 500.0, -150.0], 2),
    ]);
    let provider = Arc::new(LevelCollisionProvider::from_collision_world(cw));
    install_world_collision_provider(&mut fx.world.vm, provider).expect("install");

    let nav_pawn = configure_pawn(&mut fx.world.vm, "GearboxFramework.GearboxPawn", [180.0, 0.0, 80.1], wi);
    let ctrl = spawn_obj(&mut fx.world.vm, "Engine.Controller");
    set_prop(&mut fx.world.vm, nav_pawn, "Controller", Value::Object(Some(ctrl)));
    set_prop(&mut fx.world.vm, nav_pawn, "bDesiredRotationSet", Value::Bool(true));
    set_prop(&mut fx.world.vm, nav_pawn, "Physics", Value::Byte(PHYS_NAV_MESH_WALKING));
    set_prop(&mut fx.world.vm, nav_pawn, "WalkingPhysics", Value::Byte(PHYS_NAV_MESH_WALKING));
    set_vec3(&mut fx.world.vm, nav_pawn, "Velocity", [400.0, 0.0, 0.0]);
    set_vec3(&mut fx.world.vm, nav_pawn, "Acceleration", [1500.0, 0.0, 0.0]);

    // Walk off ledge until PHYS_Falling.
    let mut fell = false;
    for _ in 0..30 {
        perform_physics_nav_mesh_walking(&mut fx.world.vm, nav_pawn, 0.02).expect("nav walk");
        if get_prop(&fx.world.vm, nav_pawn, "Physics") == Value::Byte(PHYS_FALLING) {
            fell = true;
            break;
        }
    }
    assert!(fell, "PHYS_NavMeshWalking pawn walking off ledge must enter PHYS_Falling");
    assert_eq!(
        get_prop(&fx.world.vm, nav_pawn, "WalkingPhysics"),
        Value::Byte(PHYS_NAV_MESH_WALKING),
        "WalkingPhysics must remain PHYS_NavMeshWalking while falling"
    );

    // Fall under gravity until landing: must restore PHYS_NavMeshWalking (NOT hardcoded PHYS_Walking)!
    set_vec3(&mut fx.world.vm, nav_pawn, "Acceleration", [0.0, 0.0, 0.0]);
    let mut landed = false;
    for _ in 0..80 {
        perform_physics_falling(&mut fx.world.vm, nav_pawn, 0.02).expect("fall tick");
        let phys = get_prop(&fx.world.vm, nav_pawn, "Physics");
        if phys != Value::Byte(PHYS_FALLING) {
            assert_eq!(
                phys,
                Value::Byte(PHYS_NAV_MESH_WALKING),
                "landing must restore WalkingPhysics (PHYS_NavMeshWalking), got {phys:?}"
            );
            landed = true;
            break;
        }
    }
    assert!(landed, "falling GearboxPawn must land on lower floor");
}

#[test]
fn physics_base_prop_wrong_kind_fails_in_preflight_write_free() {
    let mut fx = make_physics_fx(true);
    let wi = spawn_obj(&mut fx.world.vm, "Engine.WorldInfo");
    set_prop(&mut fx.world.vm, wi, "WorldGravityZ", Value::Float(-980.0));

    let cw = CollisionWorld::new(vec![
        make_box_brush([-500.0, -500.0, -100.0], [500.0, 500.0, 0.0], 1),
    ]);
    let provider = Arc::new(LevelCollisionProvider::from_collision_world(cw));
    install_world_collision_provider(&mut fx.world.vm, provider).expect("install");

    let pawn = configure_pawn(&mut fx.world.vm, "Engine.Pawn", [0.0, 0.0, 200.0], wi);
    set_vec3(&mut fx.world.vm, pawn, "Velocity", [100.0, 0.0, -50.0]);

    // Both walking and falling must reject non-Object `Base` in preflight BEFORE any heap write!
    let mark_walk = WriteMark::now(&fx.world.vm);
    let err_w = perform_physics_walking(&mut fx.world.vm, pawn, 0.02).expect_err("bad Base walk");
    assert!(
        matches!(err_w, VmError::Script { ref message, .. } if message.contains("Base") && message.contains("expected object")),
        "unexpected error: {err_w:?}"
    );
    assert!(mark_walk.still(&fx.world.vm), "preflight failure on Base must be write-free");

    set_prop(&mut fx.world.vm, pawn, "Physics", Value::Byte(PHYS_FALLING));
    let mark_fall = WriteMark::now(&fx.world.vm);
    let err_f = perform_physics_falling(&mut fx.world.vm, pawn, 0.02).expect_err("bad Base fall");
    assert!(
        matches!(err_f, VmError::Script { ref message, .. } if message.contains("Base") && message.contains("expected object")),
        "unexpected error: {err_f:?}"
    );
    assert!(mark_fall.still(&fx.world.vm), "preflight failure on Base must be write-free");
}

// =================================================================================================
// 2. Synthetic Multi-Sequence Kismet + Matinee Visibility & Trigger Chaining
// =================================================================================================

fn add_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> StructId {
    let decls: Vec<PropertyDecl> = fields
        .iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind.clone()))
        .collect();
    space.classes.define_struct(path, None, decls).unwrap()
}

fn add_class(
    space: &mut ObjectSpace,
    path: &str,
    super_class: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls: Vec<PropertyDecl> = props
        .iter()
        .map(|(name, kind)| PropertyDecl::new(space.names.intern(name), kind.clone()))
        .collect();
    space.classes.define(path, super_class, decls).unwrap()
}

#[test]
fn kismet_matinee_multi_sequence_visibility_remote_event_and_delay_chaining() {
    let mut space = ObjectSpace::new();
    let obj_cls = add_class(&mut space, "Core.Object", None, &[]);
    let physics_enum = space
        .classes
        .define_enum(
            "Engine.Actor.EPhysics",
            ["PHYS_None", "PHYS_Walking", "PHYS_Falling", "PHYS_Rotating", "PHYS_Interpolating"]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
        )
        .unwrap();
    let actor_cls = add_class(
        &mut space,
        "Engine.Actor",
        Some(obj_cls),
        &[
            ("bHidden", PropKind::Bool),
            ("bNetDirty", PropKind::Bool),
            ("bDeleteMe", PropKind::Bool),
            ("LifeSpan", PropKind::Float),
            ("TickGroup", PropKind::Byte { enum_: None }),
            ("Physics", PropKind::Byte { enum_: Some(physics_enum) }),
            ("Role", PropKind::Byte { enum_: None }),
            ("RemoteRole", PropKind::Byte { enum_: None }),
        ],
    );
    let world_info_cls = add_class(
        &mut space,
        "Engine.WorldInfo",
        Some(actor_cls),
        &[
            ("TimeSeconds", PropKind::Float),
            ("RealTimeSeconds", PropKind::Float),
            ("DeltaSeconds", PropKind::Float),
            ("TimeDilation", PropKind::Float),
        ],
    );
    let seq_obj_cls = add_class(&mut space, "Engine.SequenceObject", Some(obj_cls), &[]);
    let out_target_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputInputLink",
        &[
            ("LinkedOp", PropKind::Object { class: obj_cls }),
            ("InputLinkIdx", PropKind::Int),
        ],
    );
    let out_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpOutputLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("Links", PropKind::Array(Box::new(PropKind::Struct(out_target_ty)))),
            ("bDisabled", PropKind::Bool),
            ("ActivateDelay", PropKind::Float),
        ],
    );
    let in_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqOpInputLink",
        &[("LinkDesc", PropKind::Str), ("bDisabled", PropKind::Bool)],
    );
    let var_link_ty = add_struct(
        &mut space,
        "Engine.SequenceOp.SeqVarLink",
        &[
            ("LinkDesc", PropKind::Str),
            ("LinkedVariables", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let seq_op_cls = add_class(
        &mut space,
        "Engine.SequenceOp",
        Some(seq_obj_cls),
        &[
            ("InputLinks", PropKind::Array(Box::new(PropKind::Struct(in_link_ty)))),
            ("OutputLinks", PropKind::Array(Box::new(PropKind::Struct(out_link_ty)))),
            ("VariableLinks", PropKind::Array(Box::new(PropKind::Struct(var_link_ty)))),
        ],
    );
    let seq_cls = add_class(
        &mut space,
        "Engine.Sequence",
        Some(seq_op_cls),
        &[(
            "SequenceObjects",
            PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
        )],
    );
    let seq_event_cls = add_class(
        &mut space,
        "Engine.SequenceEvent",
        Some(seq_op_cls),
        &[
            ("bEnabled", PropKind::Bool),
            ("MaxTriggerCount", PropKind::Int),
            ("TriggerCount", PropKind::Int),
        ],
    );
    let remote_event_cls = add_class(
        &mut space,
        "Engine.SeqEvent_RemoteEvent",
        Some(seq_event_cls),
        &[("EventName", PropKind::Name)],
    );
    let act_remote_cls = add_class(
        &mut space,
        "Engine.SeqAct_ActivateRemoteEvent",
        Some(seq_op_cls),
        &[("EventName", PropKind::Name)],
    );
    let delay_cls = add_class(
        &mut space,
        "Engine.SeqAct_Delay",
        Some(seq_op_cls),
        &[("Duration", PropKind::Float)],
    );
    let toggle_hidden_cls = add_class(&mut space, "Engine.SeqAct_ToggleHidden", Some(seq_op_cls), &[]);
    let var_obj_cls = add_class(
        &mut space,
        "Engine.SeqVar_Object",
        Some(seq_obj_cls),
        &[("ObjValue", PropKind::Object { class: obj_cls })],
    );
    let vis_key_ty = add_struct(
        &mut space,
        "Engine.InterpTrackVisibility.VisibilityTrackKey",
        &[
            ("Time", PropKind::Float),
            ("Action", PropKind::Byte { enum_: None }),
            ("ActiveCondition", PropKind::Byte { enum_: None }),
        ],
    );
    let vis_track_cls = add_class(
        &mut space,
        "Engine.InterpTrackVisibility",
        Some(obj_cls),
        &[
            ("VisibilityTrack", PropKind::Array(Box::new(PropKind::Struct(vis_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
        ],
    );
    let ev_key_ty = add_struct(
        &mut space,
        "Engine.InterpTrackEvent.EventTrackKey",
        &[("Time", PropKind::Float), ("EventName", PropKind::Name)],
    );
    let ev_track_cls = add_class(
        &mut space,
        "Engine.InterpTrackEvent",
        Some(obj_cls),
        &[
            ("EventTrack", PropKind::Array(Box::new(PropKind::Struct(ev_key_ty)))),
            ("bFireEventsWhenForwards", PropKind::Bool),
        ],
    );
    let interp_group_cls = add_class(
        &mut space,
        "Engine.InterpGroup",
        Some(obj_cls),
        &[
            ("GroupName", PropKind::Name),
            ("InterpTracks", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let interp_data_cls = add_class(
        &mut space,
        "Engine.InterpData",
        Some(obj_cls),
        &[
            ("InterpLength", PropKind::Float),
            ("InterpGroups", PropKind::Array(Box::new(PropKind::Object { class: obj_cls }))),
        ],
    );
    let matinee_cls = add_class(
        &mut space,
        "Engine.SeqAct_Interp",
        Some(seq_op_cls),
        &[
            ("PlayRate", PropKind::Float),
            ("bRewindOnPlay", PropKind::Bool),
            ("Position", PropKind::Float),
            ("bIsPlaying", PropKind::Bool),
        ],
    );

    let vm = Vm::new(
        space,
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let mut world = World::new(vm, play_balance().expect("balance"), &[]).unwrap();
    let wi = world.vm.space.alloc(world_info_cls, "WorldInfo_0", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, wi, "TimeDilation", Value::Float(1.0));
    world.actors().borrow_mut().place_world_info(wi).unwrap();

    // Two root sequences: SeqA triggers Matinee -> InterpTrackVisibility(Show) + InterpTrackEvent("OpenGate")
    // -> SeqAct_ActivateRemoteEvent("RE_GateOpened") -> SeqB's SeqEvent_RemoteEvent("RE_GateOpened")
    // -> SeqAct_Delay(0.10) -> SeqAct_ToggleHidden(Hide) on GateBlocker!
    let seq_a = world.vm.space.alloc(seq_cls, "SeqA", None, Origin::Runtime).unwrap();
    let seq_b = world.vm.space.alloc(seq_cls, "SeqB", None, Origin::Runtime).unwrap();
    let gate_actor = world.vm.space.alloc(actor_cls, "InterpActor_Gate", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, gate_actor, "bHidden", Value::Bool(true));
    let blocker_actor = world.vm.space.alloc(actor_cls, "InterpActor_Blocker", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, blocker_actor, "bHidden", Value::Bool(false));

    let gate_var = world.vm.space.alloc(var_obj_cls, "VarGate", Some(seq_a), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, gate_var, "ObjValue", Value::Object(Some(gate_actor)));
    let blocker_var = world.vm.space.alloc(var_obj_cls, "VarBlocker", Some(seq_b), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, blocker_var, "ObjValue", Value::Object(Some(blocker_actor)));

    // SeqB: RemoteEvent("RE_GateOpened") -> Delay(0.10) -> ToggleHidden(Hide blocker)
    let hide_blocker = world.vm.space.alloc(toggle_hidden_cls, "HideBlocker", Some(seq_b), Origin::Runtime).unwrap();
    set_prop(
        &mut world.vm,
        hide_blocker,
        "InputLinks",
        Value::array(vec![
            Value::structure(in_link_ty, vec![Value::Str("Hide".into()), Value::Bool(false)]),
            Value::structure(in_link_ty, vec![Value::Str("UnHide".into()), Value::Bool(false)]),
        ]),
    );
    set_prop(
        &mut world.vm,
        hide_blocker,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![Value::Str("Target".into()), Value::array(vec![Value::Object(Some(blocker_var))])],
        )]),
    );
    let delay_op = world.vm.space.alloc(delay_cls, "DelayGate", Some(seq_b), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, delay_op, "Duration", Value::Float(0.10));
    set_prop(
        &mut world.vm,
        delay_op,
        "OutputLinks",
        Value::array(vec![Value::structure(
            out_link_ty,
            vec![
                Value::Str("Finished".into()),
                Value::array(vec![Value::structure(
                    out_target_ty,
                    vec![Value::Object(Some(hide_blocker)), Value::Int(0)],
                )]),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        )]),
    );
    let remote_ev = world.vm.space.alloc(remote_event_cls, "RE_GateOpened_Ev", Some(seq_b), Origin::Runtime).unwrap();
    let re_name = world.vm.space.names.intern("RE_GateOpened");
    set_prop(&mut world.vm, remote_ev, "EventName", Value::Name(re_name));
    set_prop(&mut world.vm, remote_ev, "bEnabled", Value::Bool(true));
    set_prop(
        &mut world.vm,
        remote_ev,
        "OutputLinks",
        Value::array(vec![Value::structure(
            out_link_ty,
            vec![
                Value::Str("Out".into()),
                Value::array(vec![Value::structure(
                    out_target_ty,
                    vec![Value::Object(Some(delay_op)), Value::Int(0)],
                )]),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        )]),
    );
    set_prop(
        &mut world.vm,
        seq_b,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(remote_ev)),
            Value::Object(Some(delay_op)),
            Value::Object(Some(hide_blocker)),
            Value::Object(Some(blocker_var)),
        ]),
    );

    // SeqA: Matinee(Show gate at t=0.05, Event "OpenGate" at t=0.05) -> ActivateRemoteEvent("RE_GateOpened")
    let act_remote = world.vm.space.alloc(act_remote_cls, "FireGateOpened", Some(seq_a), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, act_remote, "EventName", Value::Name(re_name));
    let vis_track = world.vm.space.alloc(vis_track_cls, "GateVis", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, vis_track, "bFireEventsWhenForwards", Value::Bool(true));
    set_prop(
        &mut world.vm,
        vis_track,
        "VisibilityTrack",
        Value::array(vec![Value::structure(
            vis_key_ty,
            vec![Value::Float(0.05), Value::Byte(1), Value::Byte(0)], // EVTA_Show
        )]),
    );
    let ev_track = world.vm.space.alloc(ev_track_cls, "GateEv", None, Origin::Runtime).unwrap();
    set_prop(&mut world.vm, ev_track, "bFireEventsWhenForwards", Value::Bool(true));
    let open_ev_name = world.vm.space.names.intern("OpenGate");
    set_prop(
        &mut world.vm,
        ev_track,
        "EventTrack",
        Value::array(vec![Value::structure(
            ev_key_ty,
            vec![Value::Float(0.05), Value::Name(open_ev_name)],
        )]),
    );
    let grp = world.vm.space.alloc(interp_group_cls, "GateGrp", None, Origin::Runtime).unwrap();
    let grp_name = world.vm.space.names.intern("GateActor");
    set_prop(&mut world.vm, grp, "GroupName", Value::Name(grp_name));
    set_prop(
        &mut world.vm,
        grp,
        "InterpTracks",
        Value::array(vec![Value::Object(Some(vis_track)), Value::Object(Some(ev_track))]),
    );
    let idata = world.vm.space.alloc(interp_data_cls, "GateIData", Some(seq_a), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, idata, "InterpLength", Value::Float(0.5));
    set_prop(&mut world.vm, idata, "InterpGroups", Value::array(vec![Value::Object(Some(grp))]));
    let matinee_op = world.vm.space.alloc(matinee_cls, "SeqAct_Interp_Gate", Some(seq_a), Origin::Runtime).unwrap();
    set_prop(&mut world.vm, matinee_op, "PlayRate", Value::Float(1.0));
    set_prop(&mut world.vm, matinee_op, "bRewindOnPlay", Value::Bool(true));
    set_prop(
        &mut world.vm,
        matinee_op,
        "OutputLinks",
        Value::array(vec![Value::structure(
            out_link_ty,
            vec![
                Value::Str("OpenGate".into()),
                Value::array(vec![Value::structure(
                    out_target_ty,
                    vec![Value::Object(Some(act_remote)), Value::Int(0)],
                )]),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        )]),
    );
    set_prop(
        &mut world.vm,
        matinee_op,
        "VariableLinks",
        Value::array(vec![
            Value::structure(
                var_link_ty,
                vec![Value::Str("Data".into()), Value::array(vec![Value::Object(Some(idata))])],
            ),
            Value::structure(
                var_link_ty,
                vec![Value::Str("GateActor".into()), Value::array(vec![Value::Object(Some(gate_var))])],
            ),
        ]),
    );
    set_prop(
        &mut world.vm,
        seq_a,
        "SequenceObjects",
        Value::array(vec![
            Value::Object(Some(matinee_op)),
            Value::Object(Some(act_remote)),
            Value::Object(Some(idata)),
            Value::Object(Some(gate_var)),
        ]),
    );

    world.record_game_sequences([seq_a, seq_b]).unwrap();
    let mut matinee_inner = MatineeRuntime::default().with_kismet_driven(true);
    matinee_inner.register_op(matinee_op, Start::StartupUnknown { touch: false }, 0);
    let matinee = Rc::new(RefCell::new(matinee_inner));
    let kismet = Rc::new(RefCell::new(KismetRuntime::new(Rc::clone(&matinee), None)));
    kismet.borrow_mut().index_world_sequences(&mut world.vm, &[]);
    install_kismet_runtime(&mut world, Rc::clone(&kismet)).unwrap();

    // Activate SeqA Matinee and step 0.08 s -> Gate unhidden, remote event fired, Delay started (0.10 s).
    kismet.borrow_mut().activate_op(&mut world.vm, matinee_op, 0);
    world.tick(0.08).unwrap();
    let out1 = take_frame_outputs(&world.vm);
    assert!(
        out1.visibility_overrides.iter().any(|(p, v)| p.ends_with("InterpActor_Gate") && *v),
        "expected Gate to become visible at t=0.05, got {:?}",
        out1.visibility_overrides
    );
    assert_eq!(get_prop(&world.vm, gate_actor, "bHidden"), Value::Bool(false));
    assert_eq!(get_prop(&world.vm, blocker_actor, "bHidden"), Value::Bool(false));

    // Step another 0.12 s -> SeqB's 0.10 s Delay finishes -> HideBlocker hides InterpActor_Blocker!
    world.tick(0.12).unwrap();
    let out2 = take_frame_outputs(&world.vm);
    assert!(
        out2.visibility_overrides.iter().any(|(p, v)| p.ends_with("InterpActor_Blocker") && !*v),
        "expected Blocker to become hidden after remote-event Delay, got {:?}",
        out2.visibility_overrides
    );
    assert_eq!(get_prop(&world.vm, blocker_actor, "bHidden"), Value::Bool(true));

    // Also verify SeqVar_RandomFloat drives SeqAct_Delay cleanly (preventing Ice_P's 0-duration loop).
    let rand_float_cls = add_class(
        &mut world.vm.space,
        "Engine.SeqVar_RandomFloat",
        Some(seq_obj_cls),
        &[
            ("FloatValue", PropKind::Float),
            ("Min", PropKind::Float),
            ("Max", PropKind::Float),
        ],
    );
    let rand_dur = world
        .vm
        .space
        .alloc(rand_float_cls, "RandDur", Some(seq_b), Origin::Runtime)
        .unwrap();
    set_prop(&mut world.vm, rand_dur, "FloatValue", Value::Float(0.0));
    set_prop(&mut world.vm, rand_dur, "Min", Value::Float(0.20));
    set_prop(&mut world.vm, rand_dur, "Max", Value::Float(0.30));

    let loop_delay = world
        .vm
        .space
        .alloc(delay_cls, "LoopDelay", Some(seq_b), Origin::Runtime)
        .unwrap();
    set_prop(&mut world.vm, loop_delay, "Duration", Value::Float(0.0));
    set_prop(
        &mut world.vm,
        loop_delay,
        "VariableLinks",
        Value::array(vec![Value::structure(
            var_link_ty,
            vec![
                Value::Str("Duration".into()),
                Value::array(vec![Value::Object(Some(rand_dur))]),
            ],
        )]),
    );
    set_prop(
        &mut world.vm,
        loop_delay,
        "OutputLinks",
        Value::array(vec![Value::structure(
            out_link_ty,
            vec![
                Value::Str("Finished".into()),
                Value::array(vec![Value::structure(
                    out_target_ty,
                    vec![Value::Object(Some(loop_delay)), Value::Int(0)],
                )]),
                Value::Bool(false),
                Value::Float(0.0),
            ],
        )]),
    );
    kismet.borrow_mut().activate_op(&mut world.vm, loop_delay, 0);
    for _ in 0..10 {
        world.tick(0.05).unwrap();
    }
    assert_eq!(
        kismet.borrow().diagnostics().budget_exceeded_ticks,
        0,
        "SeqVar_RandomFloat [0.20..0.30] must prevent 0-duration self-loop budget overflow"
    );
}

// =================================================================================================
// 3. Real-Install 4-Map First-Hour Kismet & Matinee Parity Proof (`#[ignore]`)
// =================================================================================================

fn discover_cooked_dir() -> PathBuf {
    let env_candidates = [
        std::env::var_os("BL2_COOKED").map(PathBuf::from),
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
    ];
    let mut candidates: Vec<PathBuf> = env_candidates.into_iter().flatten().collect();
    // Windows default Steam locations
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    // Linux default Steam locations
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
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("Glacial_P.upk").is_file() {
            return cooked;
        }
    }
    panic!("local BL2 CookedPCConsole install required (set BL2_COOKED / OW_GAME_DIR / OPENWILLOW_BL2 / OW_BL2_ROOT)");
}

fn obj_full_path(vm: &Vm, o: ObjRef) -> String {
    match vm.space.heap.get(o).map(|obj| obj.origin) {
        Ok(Origin::Export { package, index }) => vm
            .defs
            .packages()
            .get(package)
            .path_of(index)
            .unwrap_or_default(),
        _ => {
            let mut parts = Vec::new();
            let mut cur = Some(o);
            for _ in 0..32 {
                let Some(r) = cur else { break };
                let Ok(obj) = vm.space.heap.get(r) else { break };
                parts.push(vm.space.names.text(obj.name).into_owned());
                cur = obj.outer;
            }
            parts.reverse();
            parts.join(".")
        }
    }
}

fn find_matinee_ops_matching(vm: &Vm, kismet: &KismetRuntime, needles: &[&str]) -> Vec<(ObjRef, String)> {
    let mut hits = Vec::new();
    let matinee_rc = kismet.matinee();
    let matinee = matinee_rc.borrow();
    for &op in matinee.op_order() {
        let path = obj_full_path(vm, op);
        let lower = path.to_ascii_lowercase();
        if needles.iter().any(|n| lower.contains(&n.to_ascii_lowercase())) {
            hits.push((op, path));
        }
    }
    hits
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_four_maps_kismet_and_matinee_parity() {
    let cooked = discover_cooked_dir();

    // ---------------------------------------------------------------------------------------------
    // Map 1: Glacial_P (`ClaptrapIntro`, ShovelSwitch 1->0, InterpActor_30 UnHide, live-play startup)
    // ---------------------------------------------------------------------------------------------
    {
        let (mut world, summary) =
            build_installed(cooked.clone(), "Glacial_P".to_string(), ParityMode::Off)
                .expect("Glacial_P build_installed");
        let kismet_rc = kismet_runtime_of(&world.vm).expect("Glacial_P KismetRuntime");
        let (seqs_n, ops_n, matinees_n) = {
            let k = kismet_rc.borrow();
            (k.indexed_sequences().len(), k.indexed_ops().len(), k.matinee().borrow().op_count())
        };

        // First: step natural startup (LevelLoaded + LevelStartup as live `--play` runs) for 6 s
        // and check whether ClaptrapIntro or any op before SeqAct_Delay_1 stalls.
        let mut startup_switches = Vec::new();
        let mut startup_vis = Vec::new();
        let mut startup_dialogs = 0usize;
        for _ in 0..120 {
            world.tick(0.05).expect("Glacial_P startup tick");
            let out = take_kismet_frame_outputs(&world.vm);
            startup_dialogs += out.dialogs.len();
            startup_switches.extend(out.switch_cmds);
            startup_vis.extend(out.visibility_overrides);
        }
        let startup_trace_sample: Vec<String> = kismet_rc.borrow().trace().iter().take(25).cloned().collect();
        let startup_unhandled = kismet_rc.borrow().diagnostics().unhandled_op_classes.clone();

        // Also explicitly activate ClaptrapIntro and step 30 s to prove ShovelSwitch 1->0 & InterpActor_30 UnHide.
        let intro_seqs = kismet_rc.borrow().find_subsequences_by_name("ClaptrapIntro");
        assert!(!intro_seqs.is_empty(), "Glacial_P must index ClaptrapIntro");
        for &seq in &intro_seqs {
            kismet_rc.borrow_mut().activate_subsequence(&mut world.vm, seq, "");
        }
        let mut intro_switches = startup_switches;
        let mut intro_vis = startup_vis;
        let mut intro_dialogs = startup_dialogs;
        for _ in 0..600 {
            world.tick(0.05).expect("Glacial_P intro tick");
            let out = take_kismet_frame_outputs(&world.vm);
            intro_dialogs += out.dialogs.len();
            intro_switches.extend(out.switch_cmds);
            intro_vis.extend(out.visibility_overrides);
        }
        let diag = kismet_rc.borrow().diagnostics().clone();
        println!(
            "[4-MAP Glacial_P] loaded_levels={} seqs={} ops={} matinees={} impulses={} matinee_acts={} dialogs={} switches={} vis={} errors={}",
            summary.levels.len(),
            seqs_n,
            ops_n,
            matinees_n,
            diag.impulses_executed,
            diag.matinee_activations,
            intro_dialogs,
            intro_switches.len(),
            intro_vis.len(),
            diag.error_counts.values().sum::<usize>(),
        );
        println!("  startup_trace(first 25): {startup_trace_sample:?}");
        println!("  startup_unhandled: {startup_unhandled:?}");
        assert!(seqs_n > 0 && ops_n > 0 && matinees_n > 0);
        assert_eq!(diag.budget_exceeded_ticks, 0, "Glacial_P must not exceed impulse budget");
        assert!(diag.error_counts.is_empty(), "Glacial_P errors: {:?}", diag.error_counts);
        assert!(
            intro_switches.iter().any(|s| s.switch_name.eq_ignore_ascii_case("ShovelSwitch") && s.new_value == 1),
            "Glacial_P ClaptrapIntro must emit ShovelSwitch=1"
        );
        assert!(
            intro_switches.iter().any(|s| s.switch_name.eq_ignore_ascii_case("ShovelSwitch") && s.new_value == 0),
            "Glacial_P ClaptrapIntro must emit ShovelSwitch=0"
        );
        assert!(
            intro_vis.iter().any(|(p, v)| p.to_ascii_lowercase().ends_with("interpactor_30") && *v),
            "Glacial_P ClaptrapIntro must unhide InterpActor_30"
        );
    }

    // ---------------------------------------------------------------------------------------------
    // Map 2: SouthernShelf_P (`GATE_SEQUENCE.SeqAct_Interp_14`, `SeqAct_Interp_5/6/8/15`)
    // ---------------------------------------------------------------------------------------------
    {
        let (mut world, summary) =
            build_installed(cooked.clone(), "SouthernShelf_P".to_string(), ParityMode::Off)
                .expect("SouthernShelf_P build_installed");
        let kismet_rc = kismet_runtime_of(&world.vm).expect("SouthernShelf_P KismetRuntime");
        let (seqs_n, ops_n, matinees_n) = {
            let k = kismet_rc.borrow();
            (k.indexed_sequences().len(), k.indexed_ops().len(), k.matinee().borrow().op_count())
        };
        let target_matinees = find_matinee_ops_matching(
            &world.vm,
            &kismet_rc.borrow(),
            &[
                "GATE_SEQUENCE.SeqAct_Interp_14",
                "SeqAct_Interp_5",
                "SeqAct_Interp_6",
                "SeqAct_Interp_8",
                "SeqAct_Interp_15",
            ],
        );
        let gate_seqs = kismet_rc.borrow().find_subsequences_by_name("GATE_SEQUENCE");
        println!(
            "[4-MAP SouthernShelf_P] loaded_levels={} seqs={} ops={} matinees={} gate_seqs={} matched_matinees={:?}",
            summary.levels.len(),
            seqs_n,
            ops_n,
            matinees_n,
            gate_seqs.len(),
            target_matinees.iter().map(|(_, p)| p.as_str()).collect::<Vec<_>>()
        );

        // Step startup + activate matched Matinee ops cleanly.
        for _ in 0..40 {
            world.tick(0.05).expect("SouthernShelf_P startup tick");
            let _ = take_kismet_frame_outputs(&world.vm);
        }
        let mut activated_paths = DetSet::new();
        for (op, path) in target_matinees.iter().take(6) {
            kismet_rc.borrow_mut().activate_op(&mut world.vm, *op, MatineeInput::Play as i32);
            activated_paths.insert(path.clone());
        }
        let mut vis_count = 0usize;
        let mut door_count = 0usize;
        for _ in 0..100 {
            world.tick(0.05).expect("SouthernShelf_P matinee tick");
            let out = take_kismet_frame_outputs(&world.vm);
            vis_count += out.visibility_overrides.len();
            door_count += out.door_cmds.len();
        }
        let diag = kismet_rc.borrow().diagnostics().clone();
        println!(
            "  [SouthernShelf_P result] impulses={} matinee_acts={} vis={} doors={} errors={:?}",
            diag.impulses_executed,
            diag.matinee_activations,
            vis_count,
            door_count,
            diag.error_counts
        );
        assert!(seqs_n > 0 && ops_n > 0 && matinees_n > 0);
        assert_eq!(diag.budget_exceeded_ticks, 0, "SouthernShelf_P must not exceed impulse budget");
        assert!(diag.error_counts.is_empty(), "SouthernShelf_P errors: {:?}", diag.error_counts);
        assert!(
            !target_matinees.is_empty(),
            "SouthernShelf_P must contain GATE_SEQUENCE / SeqAct_Interp_5/6/8/14/15 matinees"
        );
        assert!(diag.matinee_activations > 0, "SouthernShelf_P must execute Matinee activations cleanly");
    }

    // ---------------------------------------------------------------------------------------------
    // Map 3: Ice_P (`Episode03.SeqAct_Interp_0`, `Episode03.SeqAct_Interp_5`)
    // ---------------------------------------------------------------------------------------------
    {
        let (mut world, summary) =
            build_installed(cooked.clone(), "Ice_P".to_string(), ParityMode::Off)
                .expect("Ice_P build_installed");
        let kismet_rc = kismet_runtime_of(&world.vm).expect("Ice_P KismetRuntime");
        let (seqs_n, ops_n, matinees_n) = {
            let k = kismet_rc.borrow();
            (k.indexed_sequences().len(), k.indexed_ops().len(), k.matinee().borrow().op_count())
        };
        let ep3_matinees = find_matinee_ops_matching(
            &world.vm,
            &kismet_rc.borrow(),
            &["Episode03.SeqAct_Interp_0", "Episode03.SeqAct_Interp_5"],
        );
        println!(
            "[4-MAP Ice_P] loaded_levels={} seqs={} ops={} matinees={} matched_ep3={:?}",
            summary.levels.len(),
            seqs_n,
            ops_n,
            matinees_n,
            ep3_matinees.iter().map(|(_, p)| p.as_str()).collect::<Vec<_>>()
        );
        for _ in 0..40 {
            world.tick(0.05).expect("Ice_P startup tick");
            let _ = take_kismet_frame_outputs(&world.vm);
        }
        for (op, _) in ep3_matinees.iter().take(4) {
            kismet_rc.borrow_mut().activate_op(&mut world.vm, *op, MatineeInput::Play as i32);
        }
        let mut vis_count = 0usize;
        let mut dialogs_count = 0usize;
        for _ in 0..100 {
            world.tick(0.05).expect("Ice_P matinee tick");
            let out = take_kismet_frame_outputs(&world.vm);
            vis_count += out.visibility_overrides.len();
            dialogs_count += out.dialogs.len();
        }
        let diag = kismet_rc.borrow().diagnostics().clone();
        println!(
            "  [Ice_P result] impulses={} matinee_acts={} vis={} dialogs={} errors={:?}",
            diag.impulses_executed,
            diag.matinee_activations,
            vis_count,
            dialogs_count,
            diag.error_counts
        );
        if diag.budget_exceeded_ticks > 0 {
            let tail: Vec<String> = kismet_rc.borrow().trace().iter().rev().take(20).cloned().collect();
            println!("  [Ice_P budget tail]: {tail:?}");
        }
        assert!(seqs_n > 0 && ops_n > 0 && matinees_n > 0);
        assert_eq!(diag.budget_exceeded_ticks, 0, "Ice_P must not exceed impulse budget");
        assert!(diag.error_counts.is_empty(), "Ice_P errors: {:?}", diag.error_counts);
        assert!(
            !ep3_matinees.is_empty(),
            "Ice_P must contain Episode03.SeqAct_Interp_0/5 matinees"
        );
        assert!(diag.matinee_activations > 0, "Ice_P must execute Episode03 Matinee activations cleanly");
    }

    // ---------------------------------------------------------------------------------------------
    // Map 4: Sanctuary_P (`Sanctuary_Dynamic` arrival triggers & Matinees)
    // ---------------------------------------------------------------------------------------------
    {
        let (mut world, summary) =
            build_installed(cooked.clone(), "Sanctuary_P".to_string(), ParityMode::Off)
                .expect("Sanctuary_P build_installed");
        let kismet_rc = kismet_runtime_of(&world.vm).expect("Sanctuary_P KismetRuntime");
        let (seqs_n, ops_n, matinees_n) = {
            let k = kismet_rc.borrow();
            (k.indexed_sequences().len(), k.indexed_ops().len(), k.matinee().borrow().op_count())
        };
        let sanct_matinees: Vec<(ObjRef, String)> = {
            let k = kismet_rc.borrow();
            let m = k.matinee();
            let mb = m.borrow();
            mb.op_order()
                .iter()
                .take(4)
                .map(|&op| (op, obj_full_path(&world.vm, op)))
                .collect()
        };
        println!(
            "[4-MAP Sanctuary_P] loaded_levels={} seqs={} ops={} matinees={} sample_matinees={:?}",
            summary.levels.len(),
            seqs_n,
            ops_n,
            matinees_n,
            sanct_matinees.iter().map(|(_, p)| p.as_str()).collect::<Vec<_>>()
        );
        let mut vis_count = 0usize;
        let mut dialogs_count = 0usize;
        for _ in 0..40 {
            world.tick(0.05).expect("Sanctuary_P startup tick");
            let out = take_kismet_frame_outputs(&world.vm);
            vis_count += out.visibility_overrides.len();
            dialogs_count += out.dialogs.len();
        }
        for (op, _) in sanct_matinees.iter().take(2) {
            kismet_rc.borrow_mut().activate_op(&mut world.vm, *op, MatineeInput::Play as i32);
        }
        for _ in 0..60 {
            world.tick(0.05).expect("Sanctuary_P matinee tick");
            let out = take_kismet_frame_outputs(&world.vm);
            vis_count += out.visibility_overrides.len();
            dialogs_count += out.dialogs.len();
        }
        let diag = kismet_rc.borrow().diagnostics().clone();
        println!(
            "  [Sanctuary_P result] impulses={} matinee_acts={} vis={} dialogs={} errors={:?}",
            diag.impulses_executed,
            diag.matinee_activations,
            vis_count,
            dialogs_count,
            diag.error_counts
        );
        assert!(seqs_n > 0 && ops_n > 0 && matinees_n > 0);
        assert_eq!(diag.budget_exceeded_ticks, 0, "Sanctuary_P must not exceed impulse budget");
        assert!(diag.error_counts.is_empty(), "Sanctuary_P errors: {:?}", diag.error_counts);
        assert!(diag.impulses_executed > 0, "Sanctuary_P must execute Kismet startup impulses");
        assert!(diag.matinee_activations > 0, "Sanctuary_P must execute Matinee activations cleanly");
    }
}
