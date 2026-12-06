//! Unit tests for `placement_encroachment.rs` (`NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` §§5–8,
//! decision `2026-12-05-75`). Synthetic fixtures only (AGENTS.md rule 9). AI-assisted (Antigravity).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;
use crate::actors::Actors;
use crate::placement::{Bounds, Mode, SpawnCollision, Sweep, Test, install_collision};

static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 10] = [
    "Class",
    "Enum",
    "ScriptStruct",
    "BoolProperty",
    "ByteProperty",
    "IntProperty",
    "FloatProperty",
    "ObjectProperty",
    "ArrayProperty",
    "StructProperty",
];

fn synth_engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let vector = toy_struct(&mut t, object, "Vector", None);
    for f in ["X", "Y", "Z"] {
        t.prop("Float", vector, f, 0, 0);
    }
    let rotator = toy_struct(&mut t, object, "Rotator", None);
    for f in ["Pitch", "Yaw", "Roll"] {
        t.prop("Int", rotator, f, 0, 0);
    }

    let comp = t.class("ActorComponent", object);
    t.prop("Bool", comp, "bAttached", 0, 0);
    t.class("AudioComponent", comp);
    let light_env = t.class("LightEnvironmentComponent", comp);
    let dyn_light_env = t.class("DynamicLightEnvironmentComponent", light_env);
    t.class("ParticleLightEnvironmentComponent", dyn_light_env);

    let prim = t.class("PrimitiveComponent", comp);
    for b in [
        "CollideActors",
        "AlwaysCheckCollision",
        "BulletListener",
        "BlockActors",
        "BlockZeroExtent",
        "BlockNonZeroExtent",
    ] {
        t.prop("Bool", prim, b, 0, 0);
    }
    let cyl = t.class("CylinderComponent", prim);
    t.prop("Float", cyl, "CollisionRadius", 0, 0);
    t.prop("Float", cyl, "CollisionHeight", 0, 0);
    t.class("StaticMeshComponent", prim);
    t.class("ParticleSystemComponent", prim);
    t.class("DecalComponent", prim);
    let mesh_comp = t.class("MeshComponent", prim);
    let skel_comp = t.class("SkeletalMeshComponent", mesh_comp);
    t.class("GearboxSkeletalMeshComponent", skel_comp);

    let actor = t.class("Actor", object);
    let mut payload = ints(&[0]);
    payload.extend_from_slice(&t.none);
    let physics_vals = [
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
    ];
    payload.extend(ints(&[0, physics_vals.len() as i32]));
    for v in physics_vals {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = ow_package::testkit::Export::new(t.import("Enum"), "EPhysics", payload);
    e.outer = actor;
    let physics_enum = t.p.add_export_with(e);
    t.prop("Byte", actor, "Physics", 0, physics_enum);
    for b in [
        "bStatic",
        "bDeleteMe",
        "bPendingDelete",
        "bCollideActors",
        "bCollideWorld",
        "bCollideAsEncroacher",
        "bBlockActors",
        "bWorldGeometry",
        "bIsBlockingMesh",
        "bIgnoreEncroachers",
    ] {
        t.prop("Bool", actor, b, 0, 0);
    }
    t.prop("Struct", actor, "Location", 0, vector);
    t.prop("Struct", actor, "Rotation", 0, rotator);
    t.prop("Object", actor, "Base", 0, actor);
    t.prop("Object", actor, "CollisionComponent", 0, prim);
    toy_array_of(&mut t, actor, "Components", "Object", comp);
    t.class("WorldInfo", actor);
    t.class("Brush", actor);
    let pawn = t.class("Pawn", actor);
    t.prop("Object", pawn, "CylinderComponent", 0, cyl);

    // Lazy handles holder: an unloaded AudioComponent and an unloaded Actor.
    let holder = t.class("ToyHolder", object);
    t.prop("Object", holder, "LazyComp", 0, comp);
    t.prop("Object", holder, "LazyActor", 0, actor);
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let stored_comp = t.p.add_export(cyl, "ToyLazyCyl", empty.clone());
    let stored_actor = t.p.add_export(actor, "ToyLazyActor", empty);
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("LazyComp", stored_comp));
    h.extend(t.p.object_tag("LazyActor", stored_actor));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolderObj", h);

    t.build()
}

struct MockCollision {
    box_tests_called: RefCell<usize>,
    bounds: Option<Bounds>,
}

impl SpawnCollision for MockCollision {
    fn box_test(&self, _: [f32; 3], _: [f32; 3], _: Mode) -> Result<Test, VmError> {
        *self.box_tests_called.borrow_mut() += 1;
        Ok(Test::Blocked)
    }

    fn box_sweep(&self, _: [f32; 3], _: [f32; 3], _: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }

    fn point_sweep(&self, _: [f32; 3], _: [f32; 3]) -> Result<Sweep, VmError> {
        Ok(Sweep::Clear)
    }

    fn actor_bounds(&self, _: &ObjectSpace, _: ObjRef) -> Result<Option<Bounds>, VmError> {
        Ok(self.bounds)
    }
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    collision: Rc<MockCollision>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fx {
    fn new(bounds: Option<Bounds>) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "ow-world-enc-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let bytes = synth_engine();
        let files: Vec<(&str, &[u8])> = vec![("Engine.upk", &bytes)];
        let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        for c in [
            "Engine.ActorComponent",
            "Engine.AudioComponent",
            "Engine.DynamicLightEnvironmentComponent",
            "Engine.ParticleLightEnvironmentComponent",
            "Engine.PrimitiveComponent",
            "Engine.CylinderComponent",
            "Engine.StaticMeshComponent",
            "Engine.ParticleSystemComponent",
            "Engine.DecalComponent",
            "Engine.SkeletalMeshComponent",
            "Engine.GearboxSkeletalMeshComponent",
            "Engine.Actor",
            "Engine.WorldInfo",
            "Engine.Brush",
            "Engine.Pawn",
        ] {
            vm.find_class(c).unwrap();
        }
        let actor_cls = vm.space.classes.by_path("Engine.Actor").unwrap();
        let wi_cls = vm.space.classes.by_path("Engine.WorldInfo").unwrap();
        let wi = vm.instantiate(wi_cls, "WorldInfo").unwrap();
        let mut actors = Actors::new(actor_cls);
        actors.place_world_info(wi).unwrap();
        vm.add_service(actors).unwrap();
        let collision = Rc::new(MockCollision { box_tests_called: RefCell::new(0), bounds });
        install_collision(&mut vm, collision.clone()).unwrap();
        Self { vm, dir, collision }
    }

    fn cls(&self, name: &str) -> ClassId {
        self.vm.space.classes.by_path(name).unwrap()
    }

    fn make(&mut self, class: &str, name: &str) -> ObjRef {
        let c = self.cls(class);
        self.vm.instantiate(c, name).unwrap()
    }

    fn add_actor(&mut self, class: &str, name: &str) -> ObjRef {
        let a = self.make(class, name);
        let actors = actors_of(&self.vm).unwrap();
        actors.borrow_mut().place(a).unwrap();
        a
    }

    fn add_cand(&mut self, class: &str, name: &str) -> (ObjRef, ObjRef) {
        let o = self.add_actor(class, name);
        let p = self.make("Engine.CylinderComponent", &format!("{name}Cyl"));
        self.set(o, "bCollideActors", Value::Bool(true));
        self.set(o, "CollisionComponent", Value::Object(Some(p)));
        self.set(p, "CollideActors", Value::Bool(true));
        self.set(p, "BlockNonZeroExtent", Value::Bool(true));
        (o, p)
    }

    fn set(&mut self, o: ObjRef, prop: &str, val: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, prop).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), val).unwrap();
    }

    fn lazy_handle(&mut self, field_name: &str) -> ObjRef {
        let path = ObjectPath::parse("Engine.ToyHolderObj").unwrap();
        let holder = self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap();
        match field(&self.vm.space, holder, field_name).unwrap() {
            Value::Object(Some(o)) => {
                assert!(self.vm.defs.is_unloaded(&self.vm.space, o));
                o
            }
            other => panic!("{other:?}"),
        }
    }

    fn vec3(&self, x: f32, y: f32, z: f32) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Engine.Object.Vector").unwrap();
        let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
        v.struct_mut().unwrap().fields = vec![Value::Float(x), Value::Float(y), Value::Float(z)];
        v
    }

    fn rot(&self, p: i32, y: i32, r: i32) -> Value {
        let ty = self.vm.space.classes.struct_by_path("Engine.Object.Rotator").unwrap();
        let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
        v.struct_mut().unwrap().fields = vec![Value::Int(p), Value::Int(y), Value::Int(r)];
        v
    }
}

fn expect_not_ported(r: Result<(), VmError>, prefix: &str) {
    match r.unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert_eq!(n.record, RECORD_GAPS, "{n}");
            assert!(n.what.starts_with(prefix), "got '{}', expected prefix '{prefix}'", n.what);
        }
        other => panic!("expected NotPorted({prefix}), got {other:?}"),
    }
}

#[test]
fn conditional_begin_play_no_op_and_four_override_families() {
    let mut fx = Fx::new(Some(Bounds { min: [100.0; 3], max: [101.0; 3] }));
    let actor = fx.add_actor("Engine.Actor", "A");
    fx.set(actor, "bCollideActors", Value::Bool(true));
    let loc = fx.vec3(0.0, 0.0, 0.0);
    let rot = fx.rot(0, 0, 0);

    // Non-overriding component classes are exact no-ops even when bAttached == true.
    for cls in [
        "Engine.ActorComponent",
        "Engine.PrimitiveComponent",
        "Engine.CylinderComponent",
        "Engine.StaticMeshComponent",
        "Engine.ParticleSystemComponent",
    ] {
        let c = fx.make(cls, "NoOpComp");
        fx.set(c, "bAttached", Value::Bool(true));
        fx.set(actor, "Components", Value::array(vec![Value::Object(Some(c))]));
        check(&fx.vm, actor, &loc, &rot).unwrap();
    }

    // All 4 override families (+ SkeletalMeshComponent subclass): detached -> no-op, attached -> NotPorted.
    for cls in [
        "Engine.SkeletalMeshComponent",
        "Engine.GearboxSkeletalMeshComponent",
        "Engine.DynamicLightEnvironmentComponent",
        "Engine.ParticleLightEnvironmentComponent",
        "Engine.AudioComponent",
        "Engine.DecalComponent",
    ] {
        let c = fx.make(cls, "OvComp");
        fx.set(c, "bAttached", Value::Bool(false));
        fx.set(actor, "Components", Value::array(vec![Value::Object(Some(c))]));
        check(&fx.vm, actor, &loc, &rot).unwrap();

        fx.set(c, "bAttached", Value::Bool(true));
        expect_not_ported(check(&fx.vm, actor, &loc, &rot), ATTACH_STEP);
    }

    // Unloaded component in Components -> NotPorted (residency guard), remains unloaded.
    let lazy_comp = fx.lazy_handle("LazyComp");
    fx.set(actor, "Components", Value::array(vec![Value::Object(Some(lazy_comp))]));
    expect_not_ported(check(&fx.vm, actor, &loc, &rot), ATTACH_STEP);
    assert!(fx.vm.defs.is_unloaded(&fx.vm.space, lazy_comp));
}

#[test]
fn move_step_gated_by_is_encroacher_and_never_queries_bsp() {
    let mut fx = Fx::new(None);
    let actor = fx.add_actor("Engine.Actor", "A");
    fx.set(actor, "bCollideActors", Value::Bool(true));
    let loc0 = fx.vec3(0.0, 0.0, 0.0);
    let loc1 = fx.vec3(10.0, 0.0, 0.0);
    let rot0 = fx.rot(0, 0, 0);
    let rot1 = fx.rot(0, 100, 0);

    // Non-encroacher (PHYS_Walking = 1, !bCollideAsEncroacher): skips MOVE_STEP cleanly even when moved.
    fx.set(actor, "Physics", Value::Byte(1));
    assert!(!is_encroacher(&fx.vm, actor).unwrap());
    check(&fx.vm, actor, &loc1, &rot1).unwrap();

    // Encroacher via PHYS_Interpolating (7), PHYS_RigidBody (10), or bCollideAsEncroacher:
    for (phys, flag_enc) in [(7u8, false), (10u8, false), (1u8, true)] {
        fx.set(actor, "Physics", Value::Byte(phys));
        fx.set(actor, "bCollideAsEncroacher", Value::Bool(flag_enc));
        assert!(is_encroacher(&fx.vm, actor).unwrap());
        check(&fx.vm, actor, &loc0, &rot0).unwrap();
        expect_not_ported(check(&fx.vm, actor, &loc1, &rot0), MOVE_STEP);
        expect_not_ported(check(&fx.vm, actor, &loc0, &rot1), MOVE_STEP);
    }

    // !bCollideActors disables IsEncroacher even with PHYS_Interpolating & bCollideAsEncroacher.
    fx.set(actor, "bCollideActors", Value::Bool(false));
    assert!(!is_encroacher(&fx.vm, actor).unwrap());

    // §7: box_test was NEVER called across any of those checks.
    assert_eq!(*fx.collision.box_tests_called.borrow(), 0);
}

#[test]
fn walk_pre_filters_and_unloaded_base_link() {
    let mut fx = Fx::new(Some(Bounds { min: [-2.0; 3], max: [2.0; 3] }));
    let actor = fx.add_actor("Engine.Actor", "A");
    fx.set(actor, "bCollideActors", Value::Bool(true));
    let cyl = fx.make("Engine.CylinderComponent", "ACyl");
    fx.set(cyl, "CollisionRadius", Value::Float(10.0));
    fx.set(cyl, "CollisionHeight", Value::Float(20.0));
    fx.set(cyl, "bAttached", Value::Bool(true));
    fx.set(cyl, "CollideActors", Value::Bool(true));
    fx.set(actor, "CollisionComponent", Value::Object(Some(cyl)));
    let region = Bounds { min: [-10.0, -10.0, -20.0], max: [10.0, 10.0, 20.0] };

    // 1. WorldInfo, bPendingDelete, !bCollideActors, bWorldGeometry, BulletListener, wrong extent block flag,
    //    and mutual Base are all skipped cleanly.
    let (_wi, _) = fx.add_cand("Engine.WorldInfo", "WI");
    let (pending, _) = fx.add_cand("Engine.Actor", "Pend");
    fx.set(pending, "bPendingDelete", Value::Bool(true));
    let (nocoll, _) = fx.add_cand("Engine.Actor", "NoColl");
    fx.set(nocoll, "bCollideActors", Value::Bool(false));
    let (wg, _) = fx.add_cand("Engine.Actor", "WG");
    fx.set(wg, "bWorldGeometry", Value::Bool(true));
    let (_, bullet_p) = fx.add_cand("Engine.Actor", "Bullet");
    fx.set(bullet_p, "BulletListener", Value::Bool(true));
    let (_, zero_only_p) = fx.add_cand("Engine.Actor", "ZeroOnly");
    fx.set(zero_only_p, "BlockNonZeroExtent", Value::Bool(false));
    fx.set(zero_only_p, "BlockZeroExtent", Value::Bool(true));
    let (rider, _) = fx.add_cand("Engine.Actor", "Rider");
    fx.set(rider, "Base", Value::Object(Some(actor)));
    walk(&fx.vm, fx.collision.as_ref(), actor, region).unwrap();

    // 2. Two encroachers are skipped by default IsOverlapping.
    fx.set(actor, "bCollideAsEncroacher", Value::Bool(true));
    let (other_enc, _) = fx.add_cand("Engine.Actor", "OtherEnc");
    fx.set(other_enc, "bCollideAsEncroacher", Value::Bool(true));
    walk(&fx.vm, fx.collision.as_ref(), actor, region).unwrap();
    fx.set(actor, "bCollideAsEncroacher", Value::Bool(false));
    fx.set(other_enc, "bCollideActors", Value::Bool(false));

    // 3. Surviving candidate meeting region refuses with NotPorted(PER_CLASS_TEST).
    let (solid, _) = fx.add_cand("Engine.Actor", "Solid");
    expect_not_ported(walk(&fx.vm, fx.collision.as_ref(), actor, region), PER_CLASS_TEST);

    // 4. Unloaded Base link on a candidate refuses with NotPorted(OVERLAP_QUERY).
    let lazy_actor = fx.lazy_handle("LazyActor");
    fx.set(solid, "Base", Value::Object(Some(lazy_actor)));
    expect_not_ported(walk(&fx.vm, fx.collision.as_ref(), actor, region), OVERLAP_QUERY);
    assert!(fx.vm.defs.is_unloaded(&fx.vm.space, lazy_actor));
}

#[test]
fn default_is_blocked_by_matches_spec_matrix() {
    let mut fx = Fx::new(None);
    let a = fx.add_actor("Engine.Actor", "A");
    let b = fx.add_actor("Engine.Actor", "B");
    let comp = fx.make("Engine.CylinderComponent", "BCyl");
    fx.set(a, "bCollideActors", Value::Bool(true));
    fx.set(b, "bCollideActors", Value::Bool(true));
    fx.set(a, "bBlockActors", Value::Bool(true));
    fx.set(b, "bBlockActors", Value::Bool(true));
    fx.set(comp, "BlockActors", Value::Bool(true));

    // Normal pair, HitComp.BlockActors == true -> blocked; BlockActors == false -> not blocked.
    assert!(default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
    fx.set(comp, "BlockActors", Value::Bool(false));
    assert!(!default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
    fx.set(comp, "BlockActors", Value::Bool(true));

    // None or bIsBlockingMesh -> false.
    assert!(!default_is_blocked_by(&fx.vm, a, None, Some(comp)).unwrap());
    fx.set(b, "bIsBlockingMesh", Value::Bool(true));
    assert!(!default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
    fx.set(b, "bIsBlockingMesh", Value::Bool(false));

    // bIgnoreEncroachers suppresses blocking against an encroacher.
    fx.set(a, "bCollideAsEncroacher", Value::Bool(true));
    fx.set(b, "bCollideWorld", Value::Bool(true));
    assert!(default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
    fx.set(b, "bIgnoreEncroachers", Value::Bool(true));
    assert!(!default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
    fx.set(b, "bIgnoreEncroachers", Value::Bool(false));
    fx.set(b, "bCollideWorld", Value::Bool(false));
    assert!(!default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());

    // Other.bWorldGeometry -> Actor.bCollideWorld && Other.bBlockActors.
    fx.set(a, "bCollideAsEncroacher", Value::Bool(false));
    fx.set(b, "bWorldGeometry", Value::Bool(true));
    fx.set(a, "bCollideWorld", Value::Bool(false));
    assert!(!default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
    fx.set(a, "bCollideWorld", Value::Bool(true));
    assert!(default_is_blocked_by(&fx.vm, a, Some(b), Some(comp)).unwrap());
}

/// Pre-Sol audit regressions (#947):
/// 1. Unsound (NaN or inverted) candidate bounds or overlap region refuse with `NotPorted(OVERLAP_QUERY)` instead of
///    silently skipping as non-overlapping.
/// 2. Cyclic `Base` chains return `VmError::Script` instead of silently returning `Ok(false)`.
/// 3. `BulletListener` on `actor`'s own `CollisionComponent` does not suppress the overlap walk (spec §8.1 filters
///    `BulletListener` on `otherComp`, not `myComp`).
#[test]
fn audit_unsound_bounds_cyclic_base_and_actor_bullet_listener() {
    // 1a. NaN candidate bounds refuse with NotPorted(OVERLAP_QUERY).
    let mut fx = Fx::new(Some(Bounds { min: [f32::NAN, 0.0, 0.0], max: [1.0, 1.0, 1.0] }));
    let actor = fx.add_actor("Engine.Actor", "A");
    fx.set(actor, "bCollideActors", Value::Bool(true));
    let cyl = fx.make("Engine.CylinderComponent", "ACyl");
    fx.set(cyl, "CollisionRadius", Value::Float(10.0));
    fx.set(cyl, "CollisionHeight", Value::Float(20.0));
    fx.set(cyl, "bAttached", Value::Bool(true));
    fx.set(cyl, "CollideActors", Value::Bool(true));
    fx.set(cyl, "BulletListener", Value::Bool(true));
    fx.set(actor, "CollisionComponent", Value::Object(Some(cyl)));
    let (_cand, _) = fx.add_cand("Engine.Actor", "Cand");
    let region = Bounds { min: [-10.0, -10.0, -20.0], max: [10.0, 10.0, 20.0] };
    expect_not_ported(walk(&fx.vm, fx.collision.as_ref(), actor, region), OVERLAP_QUERY);

    // 1b. Inverted candidate bounds refuse with NotPorted(OVERLAP_QUERY).
    let mut fx_inv = Fx::new(Some(Bounds { min: [5.0, 0.0, 0.0], max: [1.0, 1.0, 1.0] }));
    let a_inv = fx_inv.add_actor("Engine.Actor", "AInv");
    fx_inv.set(a_inv, "bCollideActors", Value::Bool(true));
    let (_cand_inv, _) = fx_inv.add_cand("Engine.Actor", "CandInv");
    expect_not_ported(walk(&fx_inv.vm, fx_inv.collision.as_ref(), a_inv, region), OVERLAP_QUERY);

    // 1c. Unsound overlap region refuses with NotPorted(OVERLAP_QUERY).
    let bad_region = Bounds { min: [f32::NAN; 3], max: [1.0; 3] };
    expect_not_ported(walk(&fx_inv.vm, fx_inv.collision.as_ref(), a_inv, bad_region), OVERLAP_QUERY);

    // 2. Cyclic Base chain returns VmError::Script.
    let mut fx_cyc = Fx::new(Some(Bounds { min: [-2.0; 3], max: [2.0; 3] }));
    let a_cyc = fx_cyc.add_actor("Engine.Actor", "ACyc");
    fx_cyc.set(a_cyc, "bCollideActors", Value::Bool(true));
    let (c1, _) = fx_cyc.add_cand("Engine.Actor", "Cyc1");
    let (c2, _) = fx_cyc.add_cand("Engine.Actor", "Cyc2");
    fx_cyc.set(c1, "Base", Value::Object(Some(c2)));
    fx_cyc.set(c2, "Base", Value::Object(Some(c1)));
    match walk(&fx_cyc.vm, fx_cyc.collision.as_ref(), a_cyc, region) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("cyclic Base"), "{message}"),
        other => panic!("expected VmError::Script for cyclic Base chain, got {other:?}"),
    }

    // 3. `BulletListener = true` on `actor`'s own CollisionComponent does NOT skip check()'s overlap walk.
    let mut fx_bl = Fx::new(Some(Bounds { min: [-2.0; 3], max: [2.0; 3] }));
    let a_bl = fx_bl.add_actor("Engine.Actor", "ABl");
    fx_bl.set(a_bl, "bCollideActors", Value::Bool(true));
    let cyl_bl = fx_bl.make("Engine.CylinderComponent", "ABlCyl");
    fx_bl.set(cyl_bl, "CollisionRadius", Value::Float(10.0));
    fx_bl.set(cyl_bl, "CollisionHeight", Value::Float(20.0));
    fx_bl.set(cyl_bl, "bAttached", Value::Bool(true));
    fx_bl.set(cyl_bl, "CollideActors", Value::Bool(true));
    fx_bl.set(cyl_bl, "BulletListener", Value::Bool(true));
    fx_bl.set(a_bl, "CollisionComponent", Value::Object(Some(cyl_bl)));
    let (_solid, _) = fx_bl.add_cand("Engine.Actor", "SolidBl");
    let loc = fx_bl.vec3(0.0, 0.0, 0.0);
    let rot = fx_bl.rot(0, 0, 0);
    expect_not_ported(check(&fx_bl.vm, a_bl, &loc, &rot), PER_CLASS_TEST);
}

/// Pre-Sol hardening (PR #947): direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on
/// `bCollideActors` refuse write-free with typed `NotRead` in `is_encroacher` (while a clean child override succeeds).
#[test]
fn pre_sol_hardening_skipped_tags_refuse_not_read() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_core::{Missing, ObjectPath, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_encroach_skip_{}_{}",
        std::process::id(),
        SKIP_N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let core_pkg = {
        let mut d = Declarations::new(&[]);
        let obj = d.cls("Object", 0);
        d.default_object(obj, "Object");
        d.build()
    };
    let eng_pkg = {
        let mut d = Declarations::new(&["Bool"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let actor_cls = d.cls("Actor", obj_imp);
        d.prop("Bool", actor_cls, "bCollideActors", 0);
        d.prop("Bool", actor_cls, "bCollideAsEncroacher", 0);
        d.default_object(actor_cls, "Actor");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`IntProperty` for declared `BoolProperty`) causes DefStore to skip bCollideActors.
        arch_body.extend(d.p.tag("bCollideActors", "IntProperty", &1i32.to_le_bytes()));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(actor_cls, "ArchSkippedActor", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(actor_cls, "ChildInheritedActor", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.bool_tag("bCollideActors", true));
        clean_body.extend(d.p.bool_tag("bCollideAsEncroacher", true));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(actor_cls, "ChildCleanActor", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        std::rc::Rc::new(ow_attr::registry::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ArchSkippedActor").unwrap()).unwrap().unwrap();
    let inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildInheritedActor").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildCleanActor").unwrap()).unwrap().unwrap();

    for (label, obj) in [("direct skipped", direct), ("inherited skipped", inherited)] {
        match is_encroacher(&vm, obj) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("bCollideActors"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
    }
    assert!(is_encroacher(&vm, clean).unwrap(), "clean child override succeeds");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_uses_live_pawn_extent_not_template_cylinder_fallback() {
    // Live `Engine.Pawn` instances must use live `GetBoundingCylinder` (`extent_live`, `is_template = false`) in
    // `CheckEncroachment` (`NATIVE_PLACEMENT_AND_ENCROACHMENT_GAPS.md` §1): `Pawn.CylinderComponent` is template-only
    // and must not expand a live pawn's overlap query region when `CollisionComponent` is not a `CylinderComponent`.
    // Distant colliding actor at [50..60]: inside `huge_cyl` (1000), outside the live pawn's zero-extent [0..0].
    let mut fx = Fx::new(Some(Bounds { min: [50.0, 50.0, 50.0], max: [60.0, 60.0, 60.0] }));
    let pawn = fx.add_actor("Engine.Pawn", "LivePawn");
    let huge_cyl = fx.make("Engine.CylinderComponent", "HugeTemplateCyl");
    fx.set(huge_cyl, "CollisionRadius", Value::Float(1000.0));
    fx.set(huge_cyl, "CollisionHeight", Value::Float(1000.0));
    let mesh = fx.make("Engine.StaticMeshComponent", "PawnMesh");
    fx.set(mesh, "bAttached", Value::Bool(true));
    fx.set(mesh, "CollideActors", Value::Bool(true));
    fx.set(pawn, "bCollideActors", Value::Bool(true));
    fx.set(pawn, "CollisionComponent", Value::Object(Some(mesh)));
    fx.set(pawn, "CylinderComponent", Value::Object(Some(huge_cyl)));

    let (_other, other_cyl) = fx.add_cand("Engine.Actor", "Distant");
    fx.set(other_cyl, "BlockZeroExtent", Value::Bool(true));

    // Template extent sees `Pawn.CylinderComponent` ([1000, 1000, 1000]), whereas `check` uses live extent ([0, 0, 0]).
    assert_eq!(crate::placement::extent(&fx.vm, pawn).unwrap(), [1000.0, 1000.0, 1000.0]);
    assert_eq!(crate::placement::extent_live(&fx.vm, pawn).unwrap(), [0.0, 0.0, 0.0]);
    let loc = fx.vec3(0.0, 0.0, 0.0);
    let rot = fx.rot(0, 0, 0);
    check(&fx.vm, pawn, &loc, &rot).expect("live Pawn must skip template CylinderComponent fallback");
}
