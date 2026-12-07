//! Synthetic tests for `PHYS_Rotating` (`Actor.performPhysics` / `Actor.physicsRotation`),
//! `Pawn.physWalking`, and `GearboxPawn.physNavMeshWalking`
//! (`docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` sections 2 and 4, UNVERIFIED in game).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::world::mapload::game_info::WriteMark;

static NEXT: AtomicU32 = AtomicU32::new(1);

fn engine_physics_pkg() -> Vec<u8> {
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
        "bCollideAsEncroacher",
        "bNoEncroachCheck",
        "bHardAttach",
        "bBlockActors",
        "bIgnoreBaseRotation",
        "bWorldGeometry",
        "bForceFloorCheck",
        "bSimulateGravity",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    for v in ["Location", "Velocity", "Acceleration", "AngularVelocity", "RelativeLocation"] {
        t.prop("Struct", actor, v, 0, vec);
    }
    for r in ["Rotation", "RotationRate", "RelativeRotation"] {
        t.prop("Struct", actor, r, 0, rot);
    }
    for o in ["Base", "BaseSkelComponent", "WorldInfo", "PhysicsVolume", "CollisionComponent"] {
        t.prop("Object", actor, o, 0, object);
    }
    let att_arr = t.p.next_export();
    t.prop("Array", actor, "Attached", 0, att_arr + 1);
    t.prop("Object", att_arr, "Attached", 0, actor);

    let wi = t.class("WorldInfo", actor);
    t.prop("Byte", wi, "NetMode", 0, 0);
    t.prop("Bool", wi, "bStatusMenuOnly", 0, 0);

    let pv = t.class("PhysicsVolume", actor);
    t.prop("Float", pv, "GroundFriction", 0, 0);
    t.prop("Bool", pv, "bVelocityAffectsWalking", 0, 0);
    t.prop("Struct", pv, "ZoneVelocity", 0, vec);

    let interp_actor = t.class("InterpActor", actor);
    let _ = interp_actor;

    let nav_handle = t.class("NavigationHandle", object);
    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "NavigationHandle", 0, nav_handle);
    t.prop("Float", controller, "MoveTimer", 0, 0);

    let mesh_comp = t.class("SkeletalMeshComponent", object);
    t.prop("Byte", mesh_comp, "RootMotionMode", 0, 0);

    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.prop("Object", pawn, "Mesh", 0, mesh_comp);
    t.prop("Float", pawn, "GroundSpeed", 0, 0);
    t.prop("Float", pawn, "AvgPhysicsTime", 0, 0);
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

fn gearbox_and_willow_pkgs() -> (Vec<u8>, Vec<u8>) {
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

    let mut w = ScriptToy::with_imports(&["Class", "ByteProperty", "ObjectProperty"]);
    let gbx = w.p.add_import("Core", "Package", 0, "GearboxFramework");
    let gbx_pawn_imp = w.p.add_import("Core", "Class", gbx, "GearboxPawn");
    let gbx_nav_imp = w.p.add_import("Core", "Class", gbx, "GearboxNavigationHandle");
    let wp = w.class("WillowPawn", gbx_pawn_imp);
    let _ai_pawn = w.class("WillowAIPawn", wp);
    let wnav = w.class("WillowNavigationHandle", gbx_nav_imp);
    w.prop("Byte", wnav, "FixMode", 0, 0);

    (g.p.build(), w.p.build())
}

struct Fx {
    vm: Vm,
    dir: std::path::PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn make_fx(mode: ParityMode) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-physics-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = engine_physics_pkg();
    let (gbx, wil) = gearbox_and_willow_pkgs();
    let files: [(&str, &[u8]); 3] = [
        ("Engine.upk", &eng),
        ("GearboxFramework.upk", &gbx),
        ("WillowGame.upk", &wil),
    ];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    crate::world::Pack.register(&mut vm).unwrap();
    Fx { vm, dir }
}

fn spawn_obj(vm: &mut Vm, class_path: &str) -> ObjRef {
    let c = vm.find_class(class_path).unwrap();
    vm.instantiate(c, "").unwrap()
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn set_vec(vm: &mut Vm, o: ObjRef, name: &str, xyz: [f32; 3]) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    write_vec3_prop(&mut vm.space, o, p, xyz, "test").unwrap();
}

fn get_vec(vm: &Vm, o: ObjRef, name: &str) -> [f32; 3] {
    read_vec3_prop(vm, o, name, "test").unwrap().1
}

fn set_rot(vm: &mut Vm, o: ObjRef, name: &str, r: Rotator) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    write_rotator_prop(&mut vm.space, o, p, r, "test").unwrap();
}

fn get_rot(vm: &Vm, o: ObjRef, name: &str) -> Rotator {
    read_rotator_prop(vm, o, name, "test").unwrap().1
}

#[test]
fn phys_rotating_accumulates_unmasked_rotation_and_updates_angular_velocity() {
    let mut fx = make_fx(ParityMode::Off);
    let actor = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    set(&mut fx.vm, actor, "Physics", Value::Byte(5)); // PHYS_Rotating
    set(&mut fx.vm, actor, "bMovable", Value::Bool(true));
    set(&mut fx.vm, actor, "bCollideActors", Value::Bool(true)); // non-encroacher: must NOT block
    set_rot(&mut fx.vm, actor, "Rotation", Rotator::new(0, 65500, 0));
    set_rot(&mut fx.vm, actor, "RotationRate", Rotator::new(0, 1820, 0));

    perform_physics_rotating(&mut fx.vm, actor, 0.25).unwrap();
    // 65500 + trunc(1820 * 0.25 = 455) = 65955 (kept unmasked, not wrapped to 419).
    assert_eq!(get_rot(&fx.vm, actor, "Rotation"), Rotator::new(0, 65955, 0));
    let av = get_vec(&fx.vm, actor, "AngularVelocity");
    let expected_z = (455.0 * std::f64::consts::PI / 32768.0 / 0.25) as f32;
    assert!(av[0].abs() < 1e-4 && av[1].abs() < 1e-4, "{av:?}");
    assert!((av[2] - expected_z).abs() < 1e-3, "got {}, want {}", av[2], expected_z);
}

#[test]
fn phys_rotating_low_16_bit_or_gate_skips_multiples_of_65536() {
    let mut fx = make_fx(ParityMode::Off);
    let actor = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    set(&mut fx.vm, actor, "Physics", Value::Byte(5));
    set(&mut fx.vm, actor, "bMovable", Value::Bool(true));
    set_rot(&mut fx.vm, actor, "Rotation", Rotator::new(100, 200, 300));
    set_rot(&mut fx.vm, actor, "RotationRate", Rotator::new(0, 65536, 0));
    set_vec(&mut fx.vm, actor, "AngularVelocity", [9.0, 8.0, 7.0]);

    let mark = WriteMark::now(&fx.vm);
    perform_physics_rotating(&mut fx.vm, actor, 0.25).unwrap();
    assert!(mark.still(&fx.vm), "multiple-of-65536 RotationRate must skip physicsRotation completely");
    assert_eq!(get_rot(&fx.vm, actor, "Rotation"), Rotator::new(100, 200, 300));
    assert_eq!(get_vec(&fx.vm, actor, "AngularVelocity"), [9.0, 8.0, 7.0]);
}

#[test]
fn phys_rotating_static_actor_skips_move_actor_but_still_updates_angular_velocity() {
    let mut fx = make_fx(ParityMode::Off);
    let actor = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    set(&mut fx.vm, actor, "Physics", Value::Byte(5));
    set(&mut fx.vm, actor, "bStatic", Value::Bool(true));
    set(&mut fx.vm, actor, "bMovable", Value::Bool(true));
    set_rot(&mut fx.vm, actor, "Rotation", Rotator::new(0, 1000, 0));
    set_rot(&mut fx.vm, actor, "RotationRate", Rotator::new(0, 400, 0));
    set_vec(&mut fx.vm, actor, "AngularVelocity", [5.0, 5.0, 5.0]);

    perform_physics_rotating(&mut fx.vm, actor, 0.5).unwrap();
    // MoveActor refused due to bStatic -> Rotation stays 1000, while AngularVelocity STILL updates.
    assert_eq!(get_rot(&fx.vm, actor, "Rotation"), Rotator::new(0, 1000, 0));
    let av = get_vec(&fx.vm, actor, "AngularVelocity");
    let expected_z = (200.0 * std::f64::consts::PI / 32768.0 / 0.5) as f32;
    assert!((av[2] - expected_z).abs() < 1e-3, "{av:?}");
}

#[test]
fn phys_rotating_encroacher_refuses_write_free_with_layer_absent() {
    let mut fx = make_fx(ParityMode::Off);
    let actor = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    set(&mut fx.vm, actor, "Physics", Value::Byte(5));
    set(&mut fx.vm, actor, "bMovable", Value::Bool(true));
    set(&mut fx.vm, actor, "bCollideActors", Value::Bool(true));
    set(&mut fx.vm, actor, "bCollideAsEncroacher", Value::Bool(true));
    set(&mut fx.vm, actor, "bNoEncroachCheck", Value::Bool(false));
    set_rot(&mut fx.vm, actor, "Rotation", Rotator::new(0, 0, 0));
    set_rot(&mut fx.vm, actor, "RotationRate", Rotator::new(0, 1000, 0));

    let mark = WriteMark::now(&fx.vm);
    let err = perform_physics_rotating(&mut fx.vm, actor, 0.5).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err:?}");
    assert!(mark.still(&fx.vm), "encroacher refusal must be write-free");
}

#[test]
fn phys_rotating_updates_rigid_attached_child_and_skips_skel_attached_child() {
    let mut fx = make_fx(ParityMode::Off);
    let parent = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    let rigid_child = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    let skel_child = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    let skel_comp = spawn_obj(&mut fx.vm, "Engine.SkeletalMeshComponent");

    set(&mut fx.vm, parent, "Physics", Value::Byte(5));
    set(&mut fx.vm, parent, "bMovable", Value::Bool(true));
    set_vec(&mut fx.vm, parent, "Location", [10.0, 20.0, 30.0]);
    set_rot(&mut fx.vm, parent, "Rotation", Rotator::new(0, 0, 0));
    // Rotate 90 degrees (+16384 yaw) in 1.0s.
    set_rot(&mut fx.vm, parent, "RotationRate", Rotator::new(0, 16384, 0));
    set(
        &mut fx.vm,
        parent,
        "Attached",
        Value::array(vec![Value::Object(Some(rigid_child)), Value::Object(Some(skel_child))]),
    );

    set(&mut fx.vm, rigid_child, "bHardAttach", Value::Bool(true));
    set(&mut fx.vm, rigid_child, "bBlockActors", Value::Bool(false));
    set_vec(&mut fx.vm, rigid_child, "RelativeLocation", [100.0, 0.0, 0.0]);
    set_rot(&mut fx.vm, rigid_child, "RelativeRotation", Rotator::new(0, 0, 0));

    set(&mut fx.vm, skel_child, "BaseSkelComponent", Value::Object(Some(skel_comp)));
    set_vec(&mut fx.vm, skel_child, "Location", [1.0, 2.0, 3.0]);

    perform_physics_rotating(&mut fx.vm, parent, 1.0).unwrap();
    // +100 X rotated by +90 deg yaw lands at +100 Y -> (10, 120, 30).
    let child_loc = get_vec(&fx.vm, rigid_child, "Location");
    assert!((child_loc[0] - 10.0).abs() < 1e-2 && (child_loc[1] - 120.0).abs() < 1e-2, "{child_loc:?}");
    assert_eq!(get_rot(&fx.vm, rigid_child, "Rotation"), Rotator::new(0, 16384, 0));
    // Skeletal-attached child untouched.
    assert_eq!(get_vec(&fx.vm, skel_child, "Location"), [1.0, 2.0, 3.0]);
}

#[test]
fn phys_walking_controllerless_fast_path_and_stationary_floor_skip() {
    let mut fx = make_fx(ParityMode::Off);
    let ai_pawn = spawn_obj(&mut fx.vm, "WillowGame.WillowAIPawn");
    set(&mut fx.vm, ai_pawn, "Physics", Value::Byte(1)); // PHYS_Walking
    set_vec(&mut fx.vm, ai_pawn, "Velocity", [50.0, -20.0, 10.0]);
    set_vec(&mut fx.vm, ai_pawn, "Acceleration", [100.0, 0.0, 0.0]);

    // 1. Controller == None && !bRunPhysicsWithNoController -> zeroes Velocity & Acceleration cleanly.
    perform_physics_walking(&mut fx.vm, ai_pawn, 0.05).unwrap();
    assert_eq!(get_vec(&fx.vm, ai_pawn, "Velocity"), [0.0, 0.0, 0.0]);
    assert_eq!(get_vec(&fx.vm, ai_pawn, "Acceleration"), [0.0, 0.0, 0.0]);
    assert_eq!(get(&fx.vm, ai_pawn, "bSimulateGravity"), Value::Bool(true));

    // Shared stationary bWorldGeometry floor setup.
    let ctrl = spawn_obj(&mut fx.vm, "Engine.Controller");
    set(&mut fx.vm, ctrl, "MoveTimer", Value::Float(1.0));
    let floor = spawn_obj(&mut fx.vm, "Engine.Actor");
    set(&mut fx.vm, floor, "bWorldGeometry", Value::Bool(true));
    set(&mut fx.vm, floor, "bCollideActors", Value::Bool(true));
    set_vec(&mut fx.vm, floor, "Location", [100.0, 200.0, 0.0]);

    // 2. Controlled non-AI Pawn with bDesiredRotationSet == true, stationary on bWorldGeometry base -> skips FindFloor.
    let pawn = spawn_obj(&mut fx.vm, "Engine.Pawn");
    set(&mut fx.vm, pawn, "Physics", Value::Byte(1));
    set_vec(&mut fx.vm, pawn, "Location", [110.0, 220.0, 50.0]);
    set_vec(&mut fx.vm, pawn, "RelativeLocation", [10.0, 20.0, 50.0]);
    set(&mut fx.vm, pawn, "Controller", Value::Object(Some(ctrl)));
    set(&mut fx.vm, pawn, "Base", Value::Object(Some(floor)));
    set(&mut fx.vm, pawn, "bDesiredRotationSet", Value::Bool(true));

    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    let Value::Float(mt) = get(&fx.vm, ctrl, "MoveTimer") else { panic!() };
    assert!((mt - 0.95).abs() < 1e-5, "{mt}");

    // 3. Controlled non-AI Pawn with bDesiredRotationSet == false -> write-free NotRead (unread Controller query).
    set(&mut fx.vm, pawn, "bDesiredRotationSet", Value::Bool(false));
    let mark_rot = WriteMark::now(&fx.vm);
    let err_rot = perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(matches!(err_rot, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_rot:?}");
    assert!(mark_rot.still(&fx.vm), "controlled Pawn !bDesiredRotationSet NotRead must be write-free");
    set(&mut fx.vm, pawn, "bDesiredRotationSet", Value::Bool(true));

    // 4. Controlled WillowAIPawn refuses write-free with NotRead regardless of bDesiredRotationSet (override check first).
    set_vec(&mut fx.vm, ai_pawn, "Location", [110.0, 220.0, 50.0]);
    set_vec(&mut fx.vm, ai_pawn, "RelativeLocation", [10.0, 20.0, 50.0]);
    set(&mut fx.vm, ai_pawn, "Controller", Value::Object(Some(ctrl)));
    set(&mut fx.vm, ai_pawn, "Base", Value::Object(Some(floor)));
    for desired_set in [false, true] {
        set(&mut fx.vm, ai_pawn, "bDesiredRotationSet", Value::Bool(desired_set));
        let mark_ai = WriteMark::now(&fx.vm);
        let err_ai = perform_physics_walking(&mut fx.vm, ai_pawn, 0.05).unwrap_err();
        assert!(matches!(err_ai, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "{err_ai:?}");
        assert!(mark_ai.still(&fx.vm), "controlled WillowAIPawn physicsRotation NotRead must be write-free");
    }

    // 5. Base == None -> FindFloor refuses write-free with LayerAbsent.
    set(&mut fx.vm, pawn, "Base", Value::Object(None));
    let mark = WriteMark::now(&fx.vm);
    let err = perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err:?}");
    assert!(mark.still(&fx.vm), "FindFloor LayerAbsent must be write-free");

    // 6. Non-zero horizontal move -> MoveActor refuses write-free with LayerAbsent.
    set(&mut fx.vm, pawn, "Base", Value::Object(Some(floor)));
    set_vec(&mut fx.vm, pawn, "Velocity", [200.0, 0.0, 0.0]);
    let mark2 = WriteMark::now(&fx.vm);
    let err2 = perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(matches!(err2, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err2:?}");
    assert!(mark2.still(&fx.vm), "MoveActor LayerAbsent must be write-free");
}

#[test]
fn phys_nav_mesh_walking_dead_guard_update_anchor_fallback_and_valid_anchor_layer_absent() {
    let mut fx = make_fx(ParityMode::Off);
    let ai_pawn = spawn_obj(&mut fx.vm, "WillowGame.WillowAIPawn");
    set(&mut fx.vm, ai_pawn, "Physics", Value::Byte(12)); // PHYS_NavMeshWalking
    set(&mut fx.vm, ai_pawn, "WalkingPhysics", Value::Byte(12));

    // 1. bIsDead == true -> returns immediately without touching Velocity.
    set(&mut fx.vm, ai_pawn, "bIsDead", Value::Bool(true));
    set_vec(&mut fx.vm, ai_pawn, "Velocity", [10.0, 20.0, 0.0]);
    perform_physics_nav_mesh_walking(&mut fx.vm, ai_pawn, 0.05).unwrap();
    assert_eq!(get_vec(&fx.vm, ai_pawn, "Velocity"), [10.0, 20.0, 0.0]);
    set(&mut fx.vm, ai_pawn, "bIsDead", Value::Bool(false));

    // 2. Controller == None -> falls back to PHYS_Walking, zeroes Velocity, restores PHYS_NavMeshWalking.
    perform_physics_nav_mesh_walking(&mut fx.vm, ai_pawn, 0.05).unwrap();
    assert_eq!(get_vec(&fx.vm, ai_pawn, "Velocity"), [0.0, 0.0, 0.0]);
    assert_eq!(get(&fx.vm, ai_pawn, "Physics"), Value::Byte(12));
    assert_eq!(get(&fx.vm, ai_pawn, "WalkingPhysics"), Value::Byte(12));

    // Controlled GearboxPawn on stationary bWorldGeometry floor with bDesiredRotationSet == true.
    let pawn = spawn_obj(&mut fx.vm, "GearboxFramework.GearboxPawn");
    set(&mut fx.vm, pawn, "Physics", Value::Byte(12));
    set(&mut fx.vm, pawn, "WalkingPhysics", Value::Byte(12));
    set(&mut fx.vm, pawn, "bDesiredRotationSet", Value::Bool(true));
    let ctrl = spawn_obj(&mut fx.vm, "Engine.Controller");
    let nav = spawn_obj(&mut fx.vm, "WillowGame.WillowNavigationHandle");
    set(&mut fx.vm, ctrl, "NavigationHandle", Value::Object(Some(nav)));
    set(&mut fx.vm, pawn, "Controller", Value::Object(Some(ctrl)));
    let floor = spawn_obj(&mut fx.vm, "Engine.Actor");
    set(&mut fx.vm, floor, "bWorldGeometry", Value::Bool(true));
    set(&mut fx.vm, floor, "bCollideActors", Value::Bool(true));
    set(&mut fx.vm, pawn, "Base", Value::Object(Some(floor)));

    // 3. FixMode != 4 (default 0) -> UpdateAnchor(false) refuses write-free with LayerAbsent before Anchor/fallback.
    set(&mut fx.vm, nav, "FixMode", Value::Byte(0));
    let mark_ua = WriteMark::now(&fx.vm);
    let err_ua = perform_physics_nav_mesh_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(
        matches!(err_ua, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_)) && n.what.contains("UpdateAnchor")),
        "{err_ua:?}"
    );
    assert!(mark_ua.still(&fx.vm), "FixMode != 4 UpdateAnchor LayerAbsent must be write-free");

    // 4. FixMode == 4 skips UpdateAnchor(false): invalid Anchor (NavMesh == None) falls back to PHYS_Walking.
    set(&mut fx.vm, nav, "FixMode", Value::Byte(4));
    perform_physics_nav_mesh_walking(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(get(&fx.vm, pawn, "Physics"), Value::Byte(12));
    assert_eq!(get(&fx.vm, pawn, "WalkingPhysics"), Value::Byte(12));

    // 5. FixMode == 4 with valid-looking Anchor (NavMesh != None && PolyIdx >= 0) -> write-free LayerAbsent.
    let fake_mesh = spawn_obj(&mut fx.vm, "Engine.Object");
    let mut anchor = get(&fx.vm, nav, "Anchor");
    {
        let s = anchor.struct_mut().unwrap();
        let layout = fx.vm.space.classes.struct_layout(s.ty).unwrap();
        let nm_idx = layout.field(fx.vm.space.names.find("NavMesh").unwrap()).unwrap().0 as usize;
        let pi_idx = layout.field(fx.vm.space.names.find("PolyIdx").unwrap()).unwrap().0 as usize;
        s.fields[nm_idx] = Value::Object(Some(fake_mesh));
        s.fields[pi_idx] = Value::Int(0);
    }
    set(&mut fx.vm, nav, "Anchor", anchor);
    let mark = WriteMark::now(&fx.vm);
    let err = perform_physics_nav_mesh_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if matches!(n.missing, Missing::LayerAbsent(_))), "{err:?}");
    assert!(mark.still(&fx.vm), "valid anchor LayerAbsent must be write-free");

    // 6. NeedsRegularWalkingPhysics (ActiveSpecialNavMeshMove == 2) bypasses UpdateAnchor (even with FixMode == 0)
    //    and Anchor check, falling back to PHYS_Walking cleanly!
    set(&mut fx.vm, nav, "FixMode", Value::Byte(0));
    set(&mut fx.vm, nav, "ActiveSpecialNavMeshMove", Value::Byte(2));
    perform_physics_nav_mesh_walking(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(get(&fx.vm, pawn, "Physics"), Value::Byte(12));
}

#[test]
fn physics_entry_points_refuse_write_free_in_reference_mode() {
    let mut fx = make_fx(ParityMode::Reference);
    let actor = spawn_obj(&mut fx.vm, "Engine.InterpActor");
    let pawn = spawn_obj(&mut fx.vm, "WillowGame.WillowAIPawn");
    set(&mut fx.vm, actor, "Physics", Value::Byte(5));
    set(&mut fx.vm, pawn, "Physics", Value::Byte(1));

    let mark = WriteMark::now(&fx.vm);
    for res in [
        perform_physics_rotating(&mut fx.vm, actor, 0.1),
        perform_physics_walking(&mut fx.vm, pawn, 0.1),
        perform_physics_nav_mesh_walking(&mut fx.vm, pawn, 0.1),
    ] {
        let err = res.unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted), "{err:?}");
    }
    assert!(mark.still(&fx.vm), "all Reference refusals must be write-free");
}
