//! Wave 41 pure-CPU synthetic E2E tests for `ow-world` 3D physics `WorldCollisionProvider` hardening,
//! `ParityMode::Reference` invariance, and bounded `Off` service queues.
//! AI-assisted (Antigravity / Gemini 4 Neon). Every host-side physics safety clamp is UNVERIFIED against
//! running `Borderlands2.exe`.

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::ParityMode;
use ow_core::notyet::Missing;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

use ow_world::world::collision_setters::{
    CollisionFilterUpdateKind, CollisionFilterUpdateQueue, HARD_MAX_COLLISION_RECORDS,
    enable_collision_filter_update_queue,
};
use ow_world::world::component_setters::{
    DeferredReattachQueue, DeferredReattachReason, HARD_MAX_REATTACH_RECORDS,
    enable_deferred_reattach_queue,
};
use ow_world::world::mapload::game_info::WriteMark;
use ow_world::world::physics::{
    CapsuleSweepHit, DEFAULT_CAPSULE_HALF_HEIGHT, DEFAULT_CAPSULE_RADIUS, FloorTraceHit,
    MAX_CAPSULE_EXTENT, MAX_PHYSICS_SUBSTEPS, MIN_CAPSULE_EXTENT, WorldCollisionProvider,
    clear_world_collision_provider, install_world_collision_provider, perform_physics_falling,
    perform_physics_nav_mesh_walking, perform_physics_rotating, perform_physics_walking,
    world_collision_provider,
};
use ow_world::world::proxy_natives::{
    CollisionSizeTouchStub, HARD_MAX_TOUCH_STUB_RECORDS, enable_collision_size_touch_stub,
};
use ow_world::world::render_hooks::enable_render_hook_noop_state;
use ow_world::world::{
    BalanceState, GameSequences, MAX_GAME_SEQUENCES, Pack, World, WorldError,
    add_callback_stop_check, add_tick_hook, clear_live_play_tick_diagnostics,
    enable_live_play_tick_policy, live_play_tick_diagnostics, run_tick_hooks,
};

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn synthetic_engine_pkg() -> Vec<u8> {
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
    for axis in ["X", "Y", "Z"] {
        t.prop("Float", vec, axis, 0, 0);
    }
    let rot = toy_struct(&mut t, object, "Rotator", None);
    for axis in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rot, axis, 0, 0);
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
    t.prop("Float", actor, "LifeSpan", 0, 0);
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
    for v in [
        "Location",
        "Velocity",
        "Acceleration",
        "AngularVelocity",
        "RelativeLocation",
    ] {
        t.prop("Struct", actor, v, 0, vec);
    }
    for r in ["Rotation", "RotationRate", "RelativeRotation"] {
        t.prop("Struct", actor, r, 0, rot);
    }
    for o in [
        "Base",
        "BaseSkelComponent",
        "WorldInfo",
        "PhysicsVolume",
        "CollisionComponent",
    ] {
        t.prop("Object", actor, o, 0, object);
    }
    let att_arr = t.p.next_export();
    t.prop("Array", actor, "Attached", 0, att_arr + 1);
    t.prop("Object", att_arr, "Attached", 0, actor);

    let cyl = t.class("CylinderComponent", object);
    t.prop("Float", cyl, "CollisionRadius", 0, 0);
    t.prop("Float", cyl, "CollisionHeight", 0, 0);

    let wi = t.class("WorldInfo", actor);
    t.prop("Byte", wi, "NetMode", 0, 0);
    t.prop("Bool", wi, "bStatusMenuOnly", 0, 0);
    t.prop("Float", wi, "TimeDilation", 0, 0);
    t.prop("Float", wi, "TimeSeconds", 0, 0);
    t.prop("Float", wi, "RealTimeSeconds", 0, 0);
    t.prop("Float", wi, "DeltaSeconds", 0, 0);
    t.prop("Float", wi, "WorldGravityZ", 0, 0);

    let pv = t.class("PhysicsVolume", actor);
    t.prop("Float", pv, "GroundFriction", 0, 0);
    t.prop("Float", pv, "FluidFriction", 0, 0);
    t.prop("Float", pv, "TerminalVelocity", 0, 0);
    t.prop("Bool", pv, "bVelocityAffectsWalking", 0, 0);
    t.prop("Struct", pv, "ZoneVelocity", 0, vec);

    let _interp_actor = t.class("InterpActor", actor);
    let nav_handle = t.class("NavigationHandle", object);

    let controller = t.class("Controller", actor);
    t.prop("Object", controller, "NavigationHandle", 0, nav_handle);
    t.prop("Float", controller, "MoveTimer", 0, 0);

    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.prop("Object", pawn, "CylinderComponent", 0, cyl);
    t.prop("Float", pawn, "GroundSpeed", 0, 0);
    t.prop("Float", pawn, "AccelRate", 0, 0);
    t.prop("Float", pawn, "BrakingDeceleration", 0, 0);
    t.prop("Float", pawn, "MaxStepHeight", 0, 0);
    t.prop("Float", pawn, "WalkableFloorZ", 0, 0);
    t.prop("Float", pawn, "AirControl", 0, 0);
    t.prop("Float", pawn, "GravityScale", 0, 0);
    t.prop("Float", pawn, "CollisionRadius", 0, 0);
    t.prop("Float", pawn, "CollisionHeight", 0, 0);
    t.prop("Float", pawn, "AvgPhysicsTime", 0, 0);
    t.prop("Byte", pawn, "WalkingPhysics", 0, e_physics);
    t.prop("Struct", pawn, "Floor", 0, vec);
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
        "ow-w41-phys-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_pkg();
    let files: [(&str, &[u8]); 1] = [("Engine.upk", &eng)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    Pack.register(&mut vm).unwrap();
    Fx { vm, dir }
}

struct WorldFx {
    world: World,
    dir: std::path::PathBuf,
}

impl Drop for WorldFx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn make_world_fx(mode: ParityMode) -> WorldFx {
    let dir = std::env::temp_dir().join(format!(
        "ow-w41-world-{}-{}",
        std::process::id(),
        NEXT_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let eng = synthetic_engine_pkg();
    let files: [(&str, &[u8]); 1] = [("Engine.upk", &eng)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        mode,
    );
    let snap = BalanceSnapshot::new(
        Playthrough::from_index(0).unwrap(),
        OpLevel::new(0).unwrap(),
        PlayerCount::new(1).unwrap(),
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::from_bits(0).unwrap(),
    )
    .unwrap();
    let world = World::new(vm, BalanceState::new(snap), &[]).unwrap();
    WorldFx { world, dir }
}

fn spawn(vm: &mut Vm, class_path: &str) -> ObjRef {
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
    let old = vm.space.read(o, PropAddr::scalar(p)).unwrap().clone();
    let s = old.as_struct().unwrap();
    let layout = vm.space.classes.struct_layout(s.ty).unwrap();
    let mut fields = s.fields.clone();
    for (axis, val) in ["X", "Y", "Z"].iter().zip(xyz) {
        let id = vm.space.names.find(axis).unwrap();
        let (entry, _) = layout.field(id).unwrap();
        fields[entry as usize] = Value::Float(val);
    }
    let ty = s.ty;
    vm.space
        .write(o, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields })))
        .unwrap();
}

fn get_vec(vm: &Vm, o: ObjRef, name: &str) -> [f32; 3] {
    let v = get(vm, o, name);
    let s = v.as_struct().unwrap();
    let layout = vm.space.classes.struct_layout(s.ty).unwrap();
    let mut out = [0.0f32; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        let id = vm.space.names.find(axis).unwrap();
        let (entry, _) = layout.field(id).unwrap();
        let Value::Float(f) = s.fields[entry as usize] else {
            panic!("expected float");
        };
        *slot = f;
    }
    out
}

fn set_rot(vm: &mut Vm, o: ObjRef, name: &str, r: Rotator) {
    let c = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(c, name).unwrap();
    let old = vm.space.read(o, PropAddr::scalar(p)).unwrap().clone();
    let s = old.as_struct().unwrap();
    let layout = vm.space.classes.struct_layout(s.ty).unwrap();
    let mut fields = s.fields.clone();
    for (axis, val) in ["Pitch", "Yaw", "Roll"].iter().zip([r.pitch, r.yaw, r.roll]) {
        let id = vm.space.names.find(axis).unwrap();
        let (entry, _) = layout.field(id).unwrap();
        fields[entry as usize] = Value::Int(val);
    }
    let ty = s.ty;
    vm.space
        .write(o, PropAddr::scalar(p), Value::Struct(Rc::new(StructValue { ty, fields })))
        .unwrap();
}

fn spawn_controlled_pawn(vm: &mut Vm) -> (ObjRef, ObjRef) {
    let pawn = spawn(vm, "Engine.Pawn");
    let ctrl = spawn(vm, "Engine.Controller");
    set(vm, pawn, "Controller", Value::Object(Some(ctrl)));
    set(vm, pawn, "Physics", Value::Byte(1)); // PHYS_Walking
    set(vm, pawn, "WalkingPhysics", Value::Byte(1));
    set(vm, pawn, "bDesiredRotationSet", Value::Bool(true));
    set(vm, pawn, "WalkableFloorZ", Value::Float(0.7));
    set(vm, pawn, "MaxStepHeight", Value::Float(35.0));
    set(vm, pawn, "GroundSpeed", Value::Float(600.0));
    set(vm, pawn, "AccelRate", Value::Float(2048.0));
    set_vec(vm, pawn, "Location", [0.0, 0.0, 80.0]);
    set_vec(vm, pawn, "Floor", [0.0, 0.0, 1.0]);
    (pawn, ctrl)
}

/// Configurable synthetic 3D collision provider for testing edge cases.
struct ScriptedProvider {
    sweep_fn: Box<dyn Fn([f32; 3], [f32; 3], f32, f32) -> CapsuleSweepHit + Send + Sync>,
    floor_fn: Box<dyn Fn([f32; 3], f32, f32, f32) -> Option<FloorTraceHit> + Send + Sync>,
    encroach: bool,
    sweep_calls: AtomicUsize,
    recorded_capsules: Mutex<Vec<(f32, f32)>>,
}

impl ScriptedProvider {
    fn new(
        sweep_fn: impl Fn([f32; 3], [f32; 3], f32, f32) -> CapsuleSweepHit + Send + Sync + 'static,
        floor_fn: impl Fn([f32; 3], f32, f32, f32) -> Option<FloorTraceHit> + Send + Sync + 'static,
    ) -> Self {
        Self {
            sweep_fn: Box::new(sweep_fn),
            floor_fn: Box::new(floor_fn),
            encroach: false,
            sweep_calls: AtomicUsize::new(0),
            recorded_capsules: Mutex::new(Vec::new()),
        }
    }
}

impl WorldCollisionProvider for ScriptedProvider {
    fn sweep_capsule(&self, start: [f32; 3], delta: [f32; 3], radius: f32, half_height: f32) -> CapsuleSweepHit {
        self.sweep_calls.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.recorded_capsules.lock() {
            guard.push((radius, half_height));
        }
        (self.sweep_fn)(start, delta, radius, half_height)
    }

    fn find_floor(&self, origin: [f32; 3], radius: f32, half_height: f32, max_drop: f32) -> Option<FloorTraceHit> {
        if let Ok(mut guard) = self.recorded_capsules.lock() {
            guard.push((radius, half_height));
        }
        (self.floor_fn)(origin, radius, half_height, max_drop)
    }

    fn encroaches_world(&self, _center: [f32; 3], _radius: f32, _half_height: f32) -> bool {
        self.encroach
    }
}

#[test]
fn reference_mode_invariance_for_physics_and_off_services() {
    let mut fx = make_fx(ParityMode::Reference);
    let actor = spawn(&mut fx.vm, "Engine.InterpActor");
    let (pawn, _ctrl) = spawn_controlled_pawn(&mut fx.vm);
    set(&mut fx.vm, actor, "Physics", Value::Byte(5));

    let provider = Arc::new(ScriptedProvider::new(
        |s, d, _, _| CapsuleSweepHit {
            fraction: 1.0,
            end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, 0.0, 1.0],
                walkable: true,
            })
        },
    ));

    let mark = WriteMark::now(&fx.vm);
    // Installing/clearing provider in Reference is a strict no-op.
    install_world_collision_provider(&mut fx.vm, provider).unwrap();
    assert!(world_collision_provider(&fx.vm).is_none());
    clear_world_collision_provider(&mut fx.vm).unwrap();

    // All physics entry points refuse write-free with NotPorted.
    for res in [
        perform_physics_rotating(&mut fx.vm, actor, 0.05),
        perform_physics_walking(&mut fx.vm, pawn, 0.05),
        perform_physics_falling(&mut fx.vm, pawn, 0.05),
        perform_physics_nav_mesh_walking(&mut fx.vm, pawn, 0.05),
    ] {
        let err = res.unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotPorted),
            "unexpected error in Reference: {err:?}"
        );
    }

    // All opt-in Off services refuse registration in Reference.
    assert!(enable_live_play_tick_policy(&mut fx.vm).is_err());
    assert!(enable_collision_filter_update_queue(&mut fx.vm, 16).is_err());
    assert!(enable_deferred_reattach_queue(&mut fx.vm, 16).is_err());
    assert!(enable_collision_size_touch_stub(&mut fx.vm, 16).is_err());
    assert!(enable_render_hook_noop_state(&mut fx.vm).is_err());

    // Off-only hooks/clear helpers are no-ops in Reference.
    add_tick_hook(&mut fx.vm, "ref-noop", Rc::new(|_, _| panic!("must not run in Reference"))).unwrap();
    add_callback_stop_check(&mut fx.vm, "ref-stop", Rc::new(|_| None)).unwrap();
    run_tick_hooks(&mut fx.vm, -1.0).unwrap();
    clear_live_play_tick_diagnostics(&mut fx.vm).unwrap();

    assert!(mark.still(&fx.vm), "Reference mode checks must be strictly write-free");
}

#[test]
fn provider_out_of_range_fractions_and_non_finite_outputs_handled_safely() {
    let mut fx = make_fx(ParityMode::Off);
    let (pawn, _) = spawn_controlled_pawn(&mut fx.vm);
    set_vec(&mut fx.vm, pawn, "Velocity", [200.0, 0.0, 0.0]);

    // 1. Out-of-range sweep fraction (> 1.0 and < 0.0) clamps to 0.0..=1.0 cleanly.
    let clamped_provider = Arc::new(ScriptedProvider::new(
        |s, _d, _, _| CapsuleSweepHit {
            fraction: 42.0,
            end: [s[0] + 5.0, s[1], s[2]],
            normal: [-1.0, 0.0, 0.0],
            hit: true,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, 0.0, 1.0],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, clamped_provider).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    let loc = get_vec(&fx.vm, pawn, "Location");
    assert!(loc.iter().all(|c| c.is_finite()), "location must stay finite: {loc:?}");

    // 2. Negative sweep fraction (< 0.0) also clamps cleanly without diverging.
    set_vec(&mut fx.vm, pawn, "Velocity", [200.0, 0.0, 0.0]);
    let neg_frac_provider = Arc::new(ScriptedProvider::new(
        |s, _d, _, _| CapsuleSweepHit {
            fraction: -9.5,
            end: s,
            normal: [-1.0, 0.0, 0.0],
            hit: true,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, 0.0, 1.0],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, neg_frac_provider).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    let vel = get_vec(&fx.vm, pawn, "Velocity");
    assert!(vel.iter().all(|c| c.is_finite()), "velocity must stay finite: {vel:?}");

    // 3. NaN sweep fraction rejects write-free with VmError::Script.
    set_vec(&mut fx.vm, pawn, "Velocity", [200.0, 0.0, 0.0]);
    let nan_frac_provider = Arc::new(ScriptedProvider::new(
        |s, _, _, _| CapsuleSweepHit {
            fraction: f32::NAN,
            end: s,
            normal: [0.0, 0.0, 1.0],
            hit: true,
            start_penetrating: false,
        },
        |_, _, _, _| None,
    ));
    install_world_collision_provider(&mut fx.vm, nan_frac_provider).unwrap();
    let mark = WriteMark::now(&fx.vm);
    let err = perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(matches!(err, VmError::Script { .. }), "{err:?}");
    assert!(mark.still(&fx.vm), "NaN sweep fraction must fail write-free");

    // 4. NaN floor normal rejects write-free with VmError::Script.
    set_vec(&mut fx.vm, pawn, "Velocity", [0.0, 0.0, 0.0]);
    let nan_floor_provider = Arc::new(ScriptedProvider::new(
        |s, d, _, _| CapsuleSweepHit {
            fraction: 1.0,
            end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, f32::NAN, 1.0],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, nan_floor_provider).unwrap();
    let mark2 = WriteMark::now(&fx.vm);
    let err2 = perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap_err();
    assert!(matches!(err2, VmError::Script { .. }), "{err2:?}");
    assert!(mark2.still(&fx.vm), "NaN floor normal must fail write-free");
}

#[test]
fn degenerate_and_non_unit_normals_never_qualify_as_walkable() {
    let mut fx = make_fx(ParityMode::Off);
    let (pawn, _) = spawn_controlled_pawn(&mut fx.vm);
    // Even with WalkableFloorZ == 0.0, a degenerate zero normal must NOT count as walkable.
    set(&mut fx.vm, pawn, "WalkableFloorZ", Value::Float(0.0));
    set_vec(&mut fx.vm, pawn, "Velocity", [0.0, 0.0, 0.0]);

    let zero_floor_provider = Arc::new(ScriptedProvider::new(
        |s, d, _, _| CapsuleSweepHit {
            fraction: 1.0,
            end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, 0.0, 0.0],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, zero_floor_provider).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(
        get(&fx.vm, pawn, "Physics"),
        Value::Byte(2),
        "degenerate zero floor normal must transition walking pawn to PHYS_Falling"
    );

    // Non-unit nearly-vertical normal [100, 0, 1] has true unit Z ~ 0.01 < 0.7 -> must NOT qualify as walkable.
    set(&mut fx.vm, pawn, "Physics", Value::Byte(1));
    set(&mut fx.vm, pawn, "WalkableFloorZ", Value::Float(0.7));
    let unnorm_floor_provider = Arc::new(ScriptedProvider::new(
        |s, d, _, _| CapsuleSweepHit {
            fraction: 1.0,
            end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [100.0, 0.0, 1.0],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, unnorm_floor_provider).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(
        get(&fx.vm, pawn, "Physics"),
        Value::Byte(2),
        "non-unit vertical normal [100, 0, 1] must normalize to steep non-walkable and transition to PHYS_Falling"
    );

    // Falling into a degenerate zero normal with WalkableFloorZ == 0.0 must NOT land.
    set(&mut fx.vm, pawn, "Physics", Value::Byte(2));
    set(&mut fx.vm, pawn, "WalkableFloorZ", Value::Float(0.0));
    set_vec(&mut fx.vm, pawn, "Velocity", [0.0, 0.0, -300.0]);
    let zero_sweep_provider = Arc::new(ScriptedProvider::new(
        |s, _, _, _| CapsuleSweepHit {
            fraction: 0.5,
            end: s,
            normal: [0.0, 0.0, 0.0],
            hit: true,
            start_penetrating: true,
        },
        |_, _, _, _| None,
    ));
    install_world_collision_provider(&mut fx.vm, zero_sweep_provider).unwrap();
    perform_physics_falling(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(
        get(&fx.vm, pawn, "Physics"),
        Value::Byte(2),
        "falling onto degenerate zero normal must remain PHYS_Falling"
    );
}

#[test]
fn steep_ramp_vs_walkable_ramp_and_ledge_drop_to_landing() {
    let mut fx = make_fx(ParityMode::Off);
    let (pawn, _) = spawn_controlled_pawn(&mut fx.vm);
    let base_actor = spawn(&mut fx.vm, "Engine.Actor");
    set(&mut fx.vm, pawn, "Base", Value::Object(Some(base_actor)));

    // 1. Walkable ramp (normal [ -0.6, 0, 0.8 ], Z = 0.8 >= 0.7): pawn climbs along the ramp plane.
    set_vec(&mut fx.vm, pawn, "Location", [0.0, 0.0, 80.0]);
    set_vec(&mut fx.vm, pawn, "Velocity", [200.0, 0.0, 0.0]);
    let ramp_calls = Arc::new(AtomicUsize::new(0));
    let ramp_calls_c = Arc::clone(&ramp_calls);
    let walkable_ramp = Arc::new(ScriptedProvider::new(
        move |s, d, _, _| {
            let n = ramp_calls_c.fetch_add(1, Ordering::Relaxed);
            if n == 0 {
                CapsuleSweepHit {
                    fraction: 0.5,
                    end: [s[0] + d[0] * 0.5, s[1], s[2]],
                    normal: [-0.6, 0.0, 0.8],
                    hit: true,
                    start_penetrating: false,
                }
            } else {
                CapsuleSweepHit {
                    fraction: 1.0,
                    end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
                    normal: [0.0, 0.0, 0.0],
                    hit: false,
                    start_penetrating: false,
                }
            }
        },
        |origin, _, half_h, _| {
            Some(FloorTraceHit {
                floor_z: origin[2] - half_h,
                normal: [-0.6, 0.0, 0.8],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, walkable_ramp).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(get(&fx.vm, pawn, "Physics"), Value::Byte(1));
    let ramp_loc = get_vec(&fx.vm, pawn, "Location");
    assert!(ramp_loc[2] > 80.5, "walkable ramp should elevate pawn Z, got {ramp_loc:?}");

    // 2. Steep ramp (normal [-0.8, 0, 0.6], Z = 0.6 < 0.7): treated as wall, strips forward X velocity.
    set_vec(&mut fx.vm, pawn, "Location", [0.0, 0.0, 80.0]);
    set_vec(&mut fx.vm, pawn, "Velocity", [200.0, 100.0, 0.0]);
    set(&mut fx.vm, pawn, "MaxStepHeight", Value::Float(0.0));
    let steep_ramp = Arc::new(ScriptedProvider::new(
        |s, d, _, _| {
            if d[0] > 0.01 {
                CapsuleSweepHit {
                    fraction: 0.0,
                    end: s,
                    normal: [-0.8, 0.0, 0.6],
                    hit: true,
                    start_penetrating: false,
                }
            } else {
                CapsuleSweepHit {
                    fraction: 1.0,
                    end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
                    normal: [0.0, 0.0, 0.0],
                    hit: false,
                    start_penetrating: false,
                }
            }
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, 0.0, 1.0],
                walkable: true,
            })
        },
    ));
    install_world_collision_provider(&mut fx.vm, steep_ramp).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    let steep_vel = get_vec(&fx.vm, pawn, "Velocity");
    assert!(steep_vel[0].abs() < 1e-3, "steep ramp must strip forward X velocity: {steep_vel:?}");
    assert!(steep_vel[1] > 50.0, "steep ramp must preserve tangential Y slide velocity: {steep_vel:?}");

    // 3. Ledge drop: find_floor returns None -> PHYS_Falling + Base cleared.
    let ledge_provider = Arc::new(ScriptedProvider::new(
        |s, d, _, _| CapsuleSweepHit {
            fraction: 1.0,
            end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        },
        |_, _, _, _| None,
    ));
    install_world_collision_provider(&mut fx.vm, ledge_provider).unwrap();
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(get(&fx.vm, pawn, "Physics"), Value::Byte(2));
    assert_eq!(get(&fx.vm, pawn, "Base"), Value::Object(None));

    // 4. Falling onto a walkable floor transitions back to PHYS_Walking with unit Floor normal.
    set_vec(&mut fx.vm, pawn, "Velocity", [0.0, 0.0, -200.0]);
    let landing_provider = Arc::new(ScriptedProvider::new(
        |s, _, _, _| CapsuleSweepHit {
            fraction: 0.5,
            end: [s[0], s[1], 80.0],
            normal: [0.0, 0.0, 5.0], // non-unit upward normal -> must normalize to [0, 0, 1]
            hit: true,
            start_penetrating: false,
        },
        |_, _, _, _| None,
    ));
    install_world_collision_provider(&mut fx.vm, landing_provider).unwrap();
    perform_physics_falling(&mut fx.vm, pawn, 0.05).unwrap();
    assert_eq!(get(&fx.vm, pawn, "Physics"), Value::Byte(1));
    assert_eq!(get_vec(&fx.vm, pawn, "Velocity")[2], 0.0);
    let fl = get_vec(&fx.vm, pawn, "Floor");
    let fl_len = sqrt_f64(
        f64::from(fl[0]) * f64::from(fl[0])
            + f64::from(fl[1]) * f64::from(fl[1])
            + f64::from(fl[2]) * f64::from(fl[2]),
    );
    assert!((fl_len - 1.0).abs() < 1e-4 && (fl[2] - 1.0).abs() < 1e-4, "Floor must be unit normal: {fl:?}");
}

#[test]
fn huge_dt_negative_dt_extreme_capsule_and_fixed_turn_i32_min_resilience() {
    let mut fx = make_fx(ParityMode::Off);
    let (pawn, ctrl) = spawn_controlled_pawn(&mut fx.vm);

    // 1. Negative, NaN, and Inf dt are rejected write-free.
    let provider = Arc::new(ScriptedProvider::new(
        |s, d, _, _| CapsuleSweepHit {
            fraction: 1.0,
            end: [s[0] + d[0], s[1] + d[1], s[2] + d[2]],
            normal: [0.0, 0.0, 0.0],
            hit: false,
            start_penetrating: false,
        },
        |_, _, _, _| {
            Some(FloorTraceHit {
                floor_z: 0.0,
                normal: [0.0, 0.0, 1.0],
                walkable: true,
            })
        },
    ));
    let provider_dyn: Arc<dyn WorldCollisionProvider> = provider.clone();
    install_world_collision_provider(&mut fx.vm, provider_dyn).unwrap();

    for bad_dt in [-0.01f32, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mark = WriteMark::now(&fx.vm);
        assert!(matches!(perform_physics_walking(&mut fx.vm, pawn, bad_dt), Err(VmError::Script { .. })));
        assert!(matches!(perform_physics_falling(&mut fx.vm, pawn, bad_dt), Err(VmError::Script { .. })));
        assert!(mark.still(&fx.vm));
    }

    // 2. Zero/negative capsule dimensions fall back to defaults; extreme positive values clamp to safe bounds.
    set(&mut fx.vm, pawn, "CollisionRadius", Value::Float(-10.0));
    set(&mut fx.vm, pawn, "CollisionHeight", Value::Float(0.0));
    set(&mut fx.vm, pawn, "MaxStepHeight", Value::Float(f32::MAX));
    set_vec(&mut fx.vm, pawn, "Velocity", [100.0, 0.0, 0.0]);
    perform_physics_walking(&mut fx.vm, pawn, 100.0).unwrap(); // huge dt bounded by MAX_PHYSICS_SUBSTEPS
    assert!(
        provider.sweep_calls.load(Ordering::Relaxed) <= MAX_PHYSICS_SUBSTEPS,
        "huge dt must cap sweep calls at MAX_PHYSICS_SUBSTEPS"
    );
    {
        let caps = provider.recorded_capsules.lock().unwrap();
        assert!(!caps.is_empty());
        for &(r, h) in caps.iter() {
            assert_eq!(r, DEFAULT_CAPSULE_RADIUS);
            assert_eq!(h, DEFAULT_CAPSULE_HALF_HEIGHT);
        }
    }

    // Tiny and huge positive capsules clamp to MIN_CAPSULE_EXTENT..=MAX_CAPSULE_EXTENT.
    provider.recorded_capsules.lock().unwrap().clear();
    set(&mut fx.vm, pawn, "CollisionRadius", Value::Float(1e-12));
    set(&mut fx.vm, pawn, "CollisionHeight", Value::Float(1e20));
    perform_physics_walking(&mut fx.vm, pawn, 0.05).unwrap();
    {
        let caps = provider.recorded_capsules.lock().unwrap();
        assert!(!caps.is_empty());
        for &(r, h) in caps.iter() {
            assert_eq!(r, MIN_CAPSULE_EXTENT);
            assert_eq!(h, MAX_CAPSULE_EXTENT);
        }
    }

    // 3. Huge dt + negative RotationRate exercises fixed_turn with i32::MIN without panicking!
    set_rot(&mut fx.vm, pawn, "Rotation", Rotator::new(0, 100, 0));
    set_rot(&mut fx.vm, pawn, "DesiredRotation", Rotator::new(0, 16384, 0));
    set_rot(&mut fx.vm, pawn, "RotationRate", Rotator::new(0, -100_000, 0));
    perform_physics_walking(&mut fx.vm, pawn, 1e20).unwrap();

    // 4. Controller.MoveTimer overflow (-f32::MAX - f32::MAX = -Inf) is rejected write-free.
    set(&mut fx.vm, ctrl, "MoveTimer", Value::Float(-f32::MAX));
    let mark_mt = WriteMark::now(&fx.vm);
    let err_mt = perform_physics_walking(&mut fx.vm, pawn, f32::MAX).unwrap_err();
    assert!(matches!(err_mt, VmError::Script { .. }), "{err_mt:?}");
    assert!(mark_mt.still(&fx.vm), "MoveTimer non-finite overflow must fail write-free");
}

#[test]
fn bounded_off_service_queues_caps_and_clear_reset() {
    let mut fx = make_fx(ParityMode::Off);
    let obj = spawn(&mut fx.vm, "Engine.Actor");

    // 1. CollisionFilterUpdateQueue: hard cap clamp, overflow drops, snapshot/drain/clear.
    let cfq = enable_collision_filter_update_queue(&mut fx.vm, usize::MAX).unwrap();
    assert_eq!(cfq.borrow().max_records(), HARD_MAX_COLLISION_RECORDS);
    let mut small_cfq = CollisionFilterUpdateQueue::new(2);
    assert!(small_cfq.record(obj, None, CollisionFilterUpdateKind::RbChannel(1)));
    assert!(small_cfq.record(obj, Some(obj), CollisionFilterUpdateKind::BlockRigidBody(true)));
    assert!(!small_cfq.record(obj, None, CollisionFilterUpdateKind::NotifyRigidBodyCollision(false)));
    assert_eq!(small_cfq.len(), 2);
    assert_eq!(small_cfq.dropped_records(), 1);
    assert_eq!(small_cfq.snapshot().len(), 2);
    assert_eq!(small_cfq.drain().len(), 2);
    assert!(small_cfq.is_empty());
    assert!(small_cfq.record(obj, None, CollisionFilterUpdateKind::RbChannel(2)));
    small_cfq.clear();
    assert!(small_cfq.is_empty());

    // 2. DeferredReattachQueue: hard cap clamp, overflow drops, label truncation, clear.
    let drq = enable_deferred_reattach_queue(&mut fx.vm, usize::MAX).unwrap();
    assert_eq!(drq.borrow().max_records(), HARD_MAX_REATTACH_RECORDS);
    let mut small_drq = DeferredReattachQueue::new(1);
    let long_label = "x".repeat(300);
    assert!(small_drq.record(obj, None, DeferredReattachReason::NonZeroScene, &long_label));
    assert!(!small_drq.record(obj, None, DeferredReattachReason::UnownedComponent, "overflow"));
    assert_eq!(small_drq.dropped_records(), 1);
    let snap = small_drq.snapshot();
    assert_eq!(snap.len(), 1);
    assert!(snap[0].label.len() <= 128);
    small_drq.clear();
    assert!(small_drq.is_empty());

    // 3. CollisionSizeTouchStub: hard cap clamp, overflow drops, drain/clear.
    let csts = enable_collision_size_touch_stub(&mut fx.vm, usize::MAX).unwrap();
    assert_eq!(csts.borrow().max_records(), HARD_MAX_TOUCH_STUB_RECORDS);
    let mut small_csts = CollisionSizeTouchStub::new(2);
    assert!(small_csts.record(obj, 42.0, 80.0));
    assert!(small_csts.record(obj, 50.0, 90.0));
    assert!(!small_csts.record(obj, 60.0, 100.0));
    assert_eq!(small_csts.dropped_records(), 1);
    assert_eq!(small_csts.drain().len(), 2);
    small_csts.clear();
    assert!(small_csts.is_empty());

    // 4. RenderHookNoOpState: enables once in Off, refuses duplicate.
    enable_render_hook_noop_state(&mut fx.vm).unwrap();
    assert!(matches!(
        enable_render_hook_noop_state(&mut fx.vm),
        Err(VmError::Registration { .. })
    ));

    // 5. LivePlayTickPolicy: clear_live_play_tick_diagnostics clears recorded diagnostics.
    let policy = enable_live_play_tick_policy(&mut fx.vm).unwrap();
    policy.borrow_mut().deferred_actor_ticks.insert("Test:diag".to_string(), 3);
    assert_eq!(live_play_tick_diagnostics(&fx.vm).get("Test:diag"), Some(&3));
    clear_live_play_tick_diagnostics(&mut fx.vm).unwrap();
    assert!(live_play_tick_diagnostics(&fx.vm).is_empty());

    // 6. GameSequences: deduplicates and respects MAX_GAME_SEQUENCES.
    let mut gs = GameSequences::default();
    gs.push_unique(obj);
    gs.push_unique(obj);
    assert_eq!(gs.list().len(), 1);
    assert!(MAX_GAME_SEQUENCES >= 1);

    // 7. run_tick_hooks rejects negative/NaN dt in Off.
    assert!(matches!(run_tick_hooks(&mut fx.vm, -0.5), Err(VmError::Script { .. })));
    assert!(matches!(run_tick_hooks(&mut fx.vm, f32::NAN), Err(VmError::Script { .. })));
}

#[test]
fn world_tick_off_guards_non_finite_lifespan_and_dilated_dt() {
    let mut wfx = make_world_fx(ParityMode::Off);
    let wi = spawn(&mut wfx.world.vm, "Engine.WorldInfo");
    set(&mut wfx.world.vm, wi, "TimeDilation", Value::Float(2.0));
    wfx.world.actors().borrow_mut().place_world_info(wi).unwrap();

    // Dilated dt overflow: real_dt = f32::MAX, TimeDilation = 2.0 -> step.dt = Inf -> BadDelta.
    let err = wfx.world.tick(f32::MAX).unwrap_err();
    assert!(matches!(err, WorldError::BadDelta(d) if !d.is_finite()), "{err:?}");

    // Non-finite LifeSpan in Off returns typed Script error instead of propagating NaN.
    set(&mut wfx.world.vm, wi, "TimeDilation", Value::Float(1.0));
    let actor = spawn(&mut wfx.world.vm, "Engine.Actor");
    set(&mut wfx.world.vm, actor, "Role", Value::Byte(3));
    set(&mut wfx.world.vm, actor, "LifeSpan", Value::Float(f32::NAN));
    wfx.world.actors().borrow_mut().place(actor).unwrap();
    let err_ls = wfx.world.tick(0.05).unwrap_err();
    assert!(matches!(err_ls, WorldError::Vm(VmError::Script { .. })), "{err_ls:?}");
}
