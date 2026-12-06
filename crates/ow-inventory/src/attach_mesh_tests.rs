//! Tests of the `AttachMeshToPickup` part 1 natives in Off (NATIVE_ATTACH_MESH_TO_PICKUP.md; lane
//! IMPL-ATTACH-MESH-TO-PICKUP) on one invented `Engine` package built with `ow_package::testkit` (AGENTS.md rule 9):
//! `Object` with a `Pointer` struct, `Actor` (`Components`, `bDeleteMe`, the native `AttachComponent`),
//! `ActorComponent` (`Scene`, `Owner` and the three flags), `PrimitiveComponent` (`HiddenGame`, `bOwnerNoSee`, the two
//! natives) and `SkeletalMeshComponent` (`bForceRefpose`, `bOldForceRefPose`, `SkeletalMesh`, the two natives). Every
//! call goes through the VM, and every refusal is graded by its `NotYet` kind.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{NameId, ObjRef, PropAddr};
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::toy_struct;
use ow_package::testkit::script::{FunctionSpec, Param, ScriptToy};
use ow_vm::api::{StubPolicy, Vm};
use ow_vm::error::VmError;

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 10] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "BoolProperty",
    "IntProperty",
    "ArrayProperty",
    "StructProperty",
    "NameProperty",
    "ByteProperty",
];

const FORCE: &str = "Engine.SkeletalMeshComponent.SetForceRefPose";
const HIDDEN: &str = "Engine.PrimitiveComponent.SetHidden";
const NO_SEE: &str = "Engine.PrimitiveComponent.SetOwnerNoSee";
const HIDE_BONE_FN: &str = "Engine.SkeletalMeshComponent.HideBoneByName";
const ATTACH_FN: &str = "Engine.Actor.AttachComponent";
const LIGHT_FN: &str = "Engine.PrimitiveComponent.SetLightEnvironment";
const RB_FN: &str = "Engine.WillowPickup.InitializePickupForRBPhysics";
const PARTICLES_FN: &str = "Engine.WillowPickup.SpawnPickupParticles";

/// Every component field a native here may write, checked unchanged after a refusal.
const WRITTEN: [&str; 8] = [
    "Owner",
    "bAttached",
    "bNeedsReattach",
    "bNeedsUpdateTransform",
    "HiddenGame",
    "bOwnerNoSee",
    "bForceRefpose",
    "bOldForceRefPose",
];

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let pointer = toy_struct(&mut t, object, "Pointer", None);
    t.prop("Int", pointer, "Dummy", 0, 0);
    let actor = t.class("Actor", object);
    let component = t.class("ActorComponent", object);
    let array = t.p.next_export();
    t.prop("Array", actor, "Components", 0, array + 1);
    t.prop("Object", array, "Components", 0, component);
    t.prop("Bool", actor, "bDeleteMe", 0, 0);
    // The owner rule's two other flags (NATIVE_ATTACH_MESH_TO_PICKUP.md section 2.1.1).
    t.prop("Bool", actor, "bStatic", 0, 0);
    t.prop("Bool", actor, "bTickIsDisabled", 0, 0);
    let new_component = Param { type_ref: component, ..Param::new("Object", "NewComponent") };
    t.function(actor, "AttachComponent", &[new_component], None, &[], &FunctionSpec::new(NATIVE, "AttachComponent"), |_| None);
    t.prop("Struct", component, "Scene", 0, pointer);
    t.prop("Object", component, "Owner", 0, actor);
    for flag in ["bAttached", "bNeedsReattach", "bNeedsUpdateTransform"] {
        t.prop("Bool", component, flag, 0, 0);
    }
    let primitive = t.class("PrimitiveComponent", component);
    t.prop("Bool", primitive, "HiddenGame", 0, 0);
    t.prop("Bool", primitive, "bOwnerNoSee", 0, 0);
    let light = t.class("LightEnvironmentComponent", component);
    t.prop("Object", primitive, "LightEnvironment", 0, light);
    t.prop("Object", primitive, "PreviousLightEnvironment", 0, light);
    let env = Param { type_ref: light, ..Param::new("Object", "NewLightEnvironment") };
    t.function(primitive, "SetLightEnvironment", &[env], None, &[], &FunctionSpec::new(NATIVE, "SetLightEnvironment"), |_| None);
    // Two components with broken declarations past the light environment's checks (review r1 of #520).
    let odd_flag = t.class("OddFlagLight", object);
    t.prop("Object", odd_flag, "LightEnvironment", 0, light);
    t.prop("Int", odd_flag, "bAttached", 0, 0);
    let odd_tail = t.class("OddTailLight", object);
    t.prop("Object", odd_tail, "LightEnvironment", 0, light);
    t.prop("Bool", odd_tail, "bAttached", 0, 0);
    t.prop("Object", odd_tail, "Owner", 0, object);
    t.prop("Int", odd_tail, "Scene", 0, 0);
    t.prop("Int", odd_tail, "PreviousLightEnvironment", 0, 0);
    t.prop("Bool", odd_tail, "bNeedsReattach", 0, 0);
    // Review r2 of #520: a light component whose `bNeedsReattach` is its last slot (declared first: the toy's slots run
    // in reverse declaration order), so a slot vector one short loses only it; and one with a struct `Scene` but a
    // `PreviousLightEnvironment` that takes no object.
    let tail_slot = t.class("TailSlotLight", object);
    t.prop("Bool", tail_slot, "bNeedsReattach", 0, 0);
    t.prop("Object", tail_slot, "LightEnvironment", 0, light);
    t.prop("Bool", tail_slot, "bAttached", 0, 0);
    t.prop("Object", tail_slot, "Owner", 0, object);
    t.prop("Struct", tail_slot, "Scene", 0, pointer);
    t.prop("Object", tail_slot, "PreviousLightEnvironment", 0, light);
    let odd_prev = t.class("OddPrevLight", object);
    t.prop("Object", odd_prev, "LightEnvironment", 0, light);
    t.prop("Bool", odd_prev, "bAttached", 0, 0);
    t.prop("Object", odd_prev, "Owner", 0, object);
    t.prop("Struct", odd_prev, "Scene", 0, pointer);
    t.prop("Int", odd_prev, "PreviousLightEnvironment", 0, 0);
    t.prop("Bool", odd_prev, "bNeedsReattach", 0, 0);
    let pickup = t.class("WillowPickup", actor);
    t.prop("Bool", pickup, "bUseRBPhysics", 0, 0);
    t.prop("Object", pickup, "PickupParticles", 0, object);
    t.function(pickup, "InitializePickupForRBPhysics", &[], None, &[], &FunctionSpec::new(NATIVE, "InitializePickupForRBPhysics"), |_| None);
    t.function(pickup, "SpawnPickupParticles", &[], None, &[], &FunctionSpec::new(NATIVE, "SpawnPickupParticles"), |_| None);
    t.function(primitive, "SetHidden", &[Param::new("Bool", "NewHidden")], None, &[], &FunctionSpec::new(NATIVE, "SetHidden"), |_| None);
    t.function(primitive, "SetOwnerNoSee", &[Param::new("Bool", "bNewOwnerNoSee")], None, &[], &FunctionSpec::new(NATIVE, "SetOwnerNoSee"), |_| None);
    let bad_actor = t.class("BadActor", object);
    t.prop("Int", bad_actor, "Components", 0, 0);
    t.prop("Bool", bad_actor, "bDeleteMe", 0, 0);
    // An owner whose bStatic is an int (the owner rule's declaration check, lane IMPL-DEFERRED-REATTACH-OWNER).
    let odd_owner = t.class("OddOwnerActor", object);
    t.prop("Int", odd_owner, "bStatic", 0, 0);
    t.prop("Bool", odd_owner, "bTickIsDisabled", 0, 0);
    t.prop("Bool", odd_owner, "bDeleteMe", 0, 0);
    let ints_actor = t.class("IntsActor", object);
    let ints = t.p.next_export();
    t.prop("Array", ints_actor, "Components", 0, ints + 1);
    t.prop("Int", ints, "Components", 0, 0);
    t.prop("Bool", ints_actor, "bDeleteMe", 0, 0);
    let loose = t.class("LooseComponent", object);
    t.prop("Struct", loose, "Scene", 0, pointer);
    t.prop("Object", loose, "Owner", 0, object);
    for flag in ["bAttached", "bNeedsReattach", "bNeedsUpdateTransform"] {
        t.prop("Bool", loose, flag, 0, 0);
    }
    let bad_component = t.class("BadComponent", object);
    t.prop("Struct", bad_component, "Scene", 0, pointer);
    t.prop("Int", bad_component, "Owner", 0, 0);
    for flag in ["bAttached", "bNeedsReattach", "bNeedsUpdateTransform"] {
        t.prop("Bool", bad_component, flag, 0, 0);
    }
    let mesh = t.class("SkeletalMeshComponent", primitive);
    t.prop("Int", mesh, "bForceRefpose", 0, 0);
    t.prop("Int", mesh, "bOldForceRefPose", 0, 0);
    t.prop("Object", mesh, "SkeletalMesh", 0, object);
    t.function(mesh, "SetForceRefPose", &[Param::new("Bool", "bNewForceRefPose")], None, &[], &FunctionSpec::new(NATIVE, "SetForceRefPose"), |_| None);
    let bone = [Param::new("Name", "BoneName"), Param::new("Byte", "PhysBodyOption")];
    t.function(mesh, "HideBoneByName", &bone, None, &[], &FunctionSpec::new(NATIVE, "HideBoneByName"), |_| None);
    // A store handle owner (review of #714, LOW 2): a holder whose `Owner` is an `Actor` export the store leaves
    // unloaded until asked.
    let holder = t.class("ToyOwnerHolder", object);
    t.prop("Object", holder, "Owner", 0, object);
    let mut d = 0i32.to_le_bytes().to_vec();
    d.extend_from_slice(&t.none);
    let lazy = t.p.add_export(actor, "Owner_Lazy", d);
    let mut h = 0i32.to_le_bytes().to_vec();
    h.extend(t.p.object_tag("Owner", lazy));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "OwnerHolder", h);
    t.build()
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A VM in `mode`, with the empty scene layer when `scene` is set.
fn fx(mode: ParityMode, scene: bool) -> Fx {
    fx_with(mode, scene, |_| {})
}

/// [`fx`], with `before` run on the VM before [`register`] (to prebind a key).
fn fx_with(mode: ParityMode, scene: bool, before: impl FnOnce(&mut Vm)) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-attach-mesh-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let e = engine();
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", e.as_slice())], IdentityPolicy::FirstInScanOrder, mode)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all());
    for c in ["Engine.SkeletalMeshComponent", "Engine.Actor"] {
        vm.find_class(c).unwrap();
    }
    before(&mut vm);
    register(&mut vm).unwrap();
    if scene {
        add_empty_scene(&mut vm).unwrap();
        add_empty_scene(&mut vm).unwrap(); // a second add keeps the one layer
    }
    Fx { vm, dir }
}

impl Fx {
    fn obj(&mut self, class: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn written(&self, o: ObjRef) -> Vec<Value> {
        WRITTEN.iter().map(|f| self.get(o, f)).collect()
    }

    fn call(&mut self, path: &str, me: ObjRef, args: Vec<Value>) -> Result<Value, VmError> {
        let f = self.vm.find_function(path)?;
        Ok(self.vm.call(f, Some(me), args)?.ret)
    }

    /// A component with a non-zero `Scene`.
    fn with_scene(&mut self, o: ObjRef) {
        let Value::Struct(s) = self.get(o, "Scene") else { panic!("Scene is a struct") };
        let scene = Value::Struct(Rc::new(StructValue { ty: s.ty, fields: vec![Value::Int(1)] }));
        self.set(o, "Scene", scene);
    }
}

fn not_yet(r: Result<Value, VmError>) -> NotYet {
    match r {
        Err(VmError::NotYet(n)) => n,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn unmarked(n: &NotYet, missing: Missing, what: &str) {
    assert_eq!((n.missing.clone(), n.what.as_ref(), n.record), (missing, what, RECORD));
    assert!(!ow_core::notyet::is_partial_writes(&n.what), "a preflight refusal is unmarked");
}

/// The slice's case: no `Owner`, an empty `Scene`. `SetForceRefPose` writes the fitted int, then `bNeedsReattach`,
/// and nothing else. It always writes: false gives 0, with no "unchanged" short cut.
#[test]
fn set_force_ref_pose_writes_the_int_then_the_reattach_flag() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    let before = x.written(mesh);
    assert_eq!(x.call(FORCE, mesh, vec![Value::Bool(true)]).unwrap(), Value::None);
    let mut want = before.clone();
    want[2] = Value::Bool(true);
    want[6] = Value::Int(1);
    assert_eq!(x.written(mesh), want, "bForceRefpose = 1 and bNeedsReattach, nothing else");
    x.set(mesh, "bNeedsReattach", Value::Bool(false));
    x.call(FORCE, mesh, vec![Value::Bool(false)]).unwrap();
    assert_eq!(x.get(mesh, "bForceRefpose"), Value::Int(0));
    assert_eq!(x.get(mesh, "bNeedsReattach"), Value::Bool(true), "written again: no unchanged short cut");
}

/// The deferred reattach's preflight, for each of its three natives (NATIVE_ATTACH_MESH_TO_PICKUP.md section 2.1.1,
/// lane IMPL-DEFERRED-REATTACH-OWNER): an ordinary `Owner` passes, and the native writes its field and
/// `bNeedsReattach`; a `bStatic` or `bTickIsDisabled` owner is `REATTACH_OWNER` unless `bDeleteMe` is set; with no
/// owner, a non-zero `Scene` is `REATTACH_SCENE`. Each refusal comes before any write.
#[test]
fn the_deferred_reattach_refuses_an_owner_or_a_scene_before_any_write() {
    let mut x = fx(ParityMode::Off, true);
    // Each native, its field, and the value it writes there (`bForceRefpose` is an int, written 1).
    let calls: [(&str, &str, Value); 3] = [
        (FORCE, "bForceRefpose", Value::Int(1)),
        (HIDDEN, "HiddenGame", Value::Bool(true)),
        (NO_SEE, "bOwnerNoSee", Value::Bool(true)),
    ];
    for (path, field, written) in calls {
        let arg = Value::Bool(true);
        let mesh = x.obj("Engine.SkeletalMeshComponent");
        let owner = x.obj("Engine.Actor");
        x.set(mesh, "Owner", Value::Object(Some(owner)));
        x.call(path, mesh, vec![arg.clone()]).unwrap();
        assert_eq!(x.get(mesh, field), written, "{path}: an ordinary owner passes");
        assert_eq!(x.get(mesh, "bNeedsReattach"), Value::Bool(true), "{path}");
        for owner_flag in ["bStatic", "bTickIsDisabled"] {
            let mesh = x.obj("Engine.SkeletalMeshComponent");
            let owner = x.obj("Engine.Actor");
            x.set(owner, owner_flag, Value::Bool(true));
            x.set(mesh, "Owner", Value::Object(Some(owner)));
            let before = x.written(mesh);
            unmarked(&not_yet(x.call(path, mesh, vec![arg.clone()])), Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_OWNER);
            assert_eq!(x.written(mesh), before, "{path}, {owner_flag}: nothing written");
            x.set(owner, "bDeleteMe", Value::Bool(true));
            x.call(path, mesh, vec![arg.clone()]).unwrap();
            assert_eq!(x.get(mesh, "bNeedsReattach"), Value::Bool(true), "{path}, {owner_flag} and bDeleteMe: passes");
        }

        let mesh = x.obj("Engine.SkeletalMeshComponent");
        x.with_scene(mesh);
        let before = x.written(mesh);
        unmarked(&not_yet(x.call(path, mesh, vec![arg])), Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_SCENE);
        assert_eq!(x.written(mesh), before, "{path}: nothing written");
    }
}

/// `SetHidden` and `SetOwnerNoSee`: a flag already equal to the argument is no write, even with an `Owner` (no
/// preflight runs). A changed flag is written, then `bNeedsReattach`.
#[test]
fn set_hidden_and_owner_no_see_write_only_a_changed_flag() {
    let mut x = fx(ParityMode::Off, true);
    for (path, flag) in [(HIDDEN, "HiddenGame"), (NO_SEE, "bOwnerNoSee")] {
        let mesh = x.obj("Engine.SkeletalMeshComponent");
        let owner = x.obj("Engine.Actor");
        x.set(mesh, "Owner", Value::Object(Some(owner)));
        let before = x.written(mesh);
        assert_eq!(x.call(path, mesh, vec![Value::Bool(false)]).unwrap(), Value::None);
        assert_eq!(x.written(mesh), before, "{path}: unchanged, nothing written");

        let mesh = x.obj("Engine.SkeletalMeshComponent");
        x.set(mesh, flag, Value::Bool(true));
        x.call(path, mesh, vec![Value::Bool(false)]).unwrap();
        assert_eq!(x.get(mesh, flag), Value::Bool(false), "{path}");
        assert_eq!(x.get(mesh, "bNeedsReattach"), Value::Bool(true), "{path}");
    }
}

/// `HideBoneByName`: a None name or no `SkeletalMesh` is "no bone", nothing written; a non-`SkeletalMesh` asset
/// returns a data error before any write (real skeletal mesh bone hiding is tested separately).
#[test]
fn hide_bone_by_name_does_nothing_without_a_mesh_and_rejects_non_skeletal_asset() {
    let mut x = fx(ParityMode::Off, true);
    let bone = x.vm.space.names.intern("ToyBone");
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    let before = x.written(mesh);
    for name in [NameId::NONE, bone] {
        assert_eq!(x.call(HIDE_BONE_FN, mesh, vec![Value::Name(name), Value::Byte(0)]).unwrap(), Value::None);
    }
    let asset = x.obj("Engine.Actor");
    x.set(mesh, "SkeletalMesh", Value::Object(Some(asset)));
    assert_eq!(x.call(HIDE_BONE_FN, mesh, vec![Value::Name(NameId::NONE), Value::Byte(0)]).unwrap(), Value::None);
    let e = x.call(HIDE_BONE_FN, mesh, vec![Value::Name(bone), Value::Byte(0)]).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("not a SkeletalMesh")), "{e:?}");
    assert_eq!(x.written(mesh), before);
}

/// A world without the scene layer (review r1 of #511): the guards still answer a plain return (no component, a
/// `bDeleteMe` actor, a destroyed actor), and only after them is the attach `NotYet { LayerAbsent }`, unmarked,
/// nothing written. An attached component gets the layer refusal, not the detach one.
#[test]
fn without_the_scene_layer_the_guards_come_first_then_layer_absent() {
    let mut x = fx(ParityMode::Off, false);
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    let before = x.written(mesh);
    let actor = x.obj("Engine.Actor");
    assert_eq!(x.call(ATTACH_FN, actor, vec![Value::Object(None)]).unwrap(), Value::None);
    let gone = x.obj("Engine.Actor");
    x.set(gone, "bDeleteMe", Value::Bool(true));
    let dead = x.obj("Engine.Actor");
    x.vm.space.heap.destroy(dead).unwrap();
    for guarded in [gone, dead] {
        assert_eq!(x.call(ATTACH_FN, guarded, vec![Value::Object(Some(mesh))]).unwrap(), Value::None, "a plain return");
        assert_eq!(x.get(guarded, "Components"), Value::array(Vec::new()));
    }
    let n = not_yet(x.call(ATTACH_FN, actor, vec![Value::Object(Some(mesh))]));
    unmarked(&n, Missing::LayerAbsent(SCENE_LAYER), ATTACH);
    x.set(mesh, "bAttached", Value::Bool(true));
    let n = not_yet(x.call(ATTACH_FN, actor, vec![Value::Object(Some(mesh))]));
    unmarked(&n, Missing::LayerAbsent(SCENE_LAYER), ATTACH);
    x.set(mesh, "bAttached", Value::Bool(false));
    assert_eq!(x.written(mesh), before);
    assert_eq!(x.get(actor, "Components"), Value::array(Vec::new()));
}

/// With the empty scene layer (the hub's ruling): the guards do nothing; an attached component is `NotRead` before
/// any write (both flags seeded true, so a clear moved ahead of the preflight shows); otherwise the plan is the two
/// flag clears, `Owner`, then the `Components` append, in that order, with no duplicate check, and `Scene` and
/// `bAttached` are left as they are.
#[test]
fn with_the_empty_scene_the_attach_makes_only_the_script_visible_writes() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh, "bNeedsReattach", Value::Bool(true));
    x.set(mesh, "bNeedsUpdateTransform", Value::Bool(true));
    let scene = x.get(mesh, "Scene");

    let gone = x.obj("Engine.Actor");
    x.set(gone, "bDeleteMe", Value::Bool(true));
    let dead = x.obj("Engine.Actor");
    x.vm.space.heap.destroy(dead).unwrap();
    let before = x.written(mesh);
    for actor in [gone, dead] {
        assert_eq!(x.call(ATTACH_FN, actor, vec![Value::Object(Some(mesh))]).unwrap(), Value::None);
        assert_eq!(x.get(actor, "Components"), Value::array(Vec::new()));
    }
    assert_eq!(x.written(mesh), before, "the guards write nothing");

    // An already-attached component (`bAttached == true`): detaches from its prior owner (`other.Components`), clears
    // `bAttached`, then attaches to `actor` and updates the SceneLayer record (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §2.2).
    let actor = x.obj("Engine.Actor");
    let attached = x.obj("Engine.SkeletalMeshComponent");
    x.set(attached, "bAttached", Value::Bool(true));
    x.set(attached, "bNeedsReattach", Value::Bool(true));
    x.set(attached, "bNeedsUpdateTransform", Value::Bool(true));
    let other = x.obj("Engine.Actor");
    let sibling = x.obj("Engine.SkeletalMeshComponent");
    x.set(attached, "Owner", Value::Object(Some(other)));
    x.set(other, "Components", Value::array(vec![Value::Object(Some(attached)), Value::Object(Some(sibling)), Value::Object(Some(attached))]));
    ow_world::actors::publish_attach(&mut x.vm, attached, other).unwrap();
    let recorded = |x: &Fx, c: ObjRef| x.vm.service::<SceneLayer>().unwrap().borrow().recorded_owner(c);
    assert_eq!(recorded(&x, attached), Some(other));
    assert_eq!(x.call(ATTACH_FN, actor, vec![Value::Object(Some(attached))]).unwrap(), Value::None);
    assert_eq!(x.get(other, "Components"), Value::array(vec![Value::Object(Some(sibling))]), "all copies removed from prior owner");
    assert_eq!(x.get(attached, "bAttached"), Value::Bool(false), "detached before attach");
    assert_eq!(x.get(attached, "bNeedsReattach"), Value::Bool(false));
    assert_eq!(x.get(attached, "bNeedsUpdateTransform"), Value::Bool(false));
    assert_eq!(x.get(attached, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(actor, "Components"), Value::array(vec![Value::Object(Some(attached))]));
    assert_eq!(recorded(&x, attached), Some(actor), "SceneLayer updated to new owner");
    // Re-attaching an already-attached component to the SAME owner deduplicates prior copies and re-appends once.
    x.set(attached, "bAttached", Value::Bool(true));
    assert_eq!(x.call(ATTACH_FN, actor, vec![Value::Object(Some(attached))]).unwrap(), Value::None);
    assert_eq!(x.get(actor, "Components"), Value::array(vec![Value::Object(Some(attached))]));
    assert_eq!(x.get(attached, "bAttached"), Value::Bool(false));
    // Already-attached ownerless component (`bAttached == true, Owner == None`): non-zero Scene refuses REATTACH_SCENE
    // write-free; zero Scene detaches and attaches cleanly.
    let ownerless = x.obj("Engine.SkeletalMeshComponent");
    x.set(ownerless, "bAttached", Value::Bool(true));
    x.with_scene(ownerless);
    let w0 = x.vm.space.heap.committed_writes();
    let n = not_yet(x.call(ATTACH_FN, actor, vec![Value::Object(Some(ownerless))]));
    unmarked(&n, Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_SCENE);
    assert_eq!(x.vm.space.heap.committed_writes(), w0, "non-zero Scene refusal is write-free");
    x.set(ownerless, "Scene", scene.clone());
    assert_eq!(x.call(ATTACH_FN, actor, vec![Value::Object(Some(ownerless))]).unwrap(), Value::None);
    assert_eq!(x.get(ownerless, "bAttached"), Value::Bool(false));
    assert_eq!(x.get(ownerless, "Owner"), Value::Object(Some(actor)));
    // Clean `actor.Components` back to empty before testing the fresh `mesh` attach plan below.
    x.set(actor, "Components", Value::array(Vec::new()));

    let plan = attach_plan(&x.vm, actor, Some(mesh)).unwrap().expect("the attach writes");
    let order: Vec<(ObjRef, &str)> = plan.iter().map(|w| (w.0, w.1)).collect();
    assert_eq!(
        order,
        vec![(mesh, "bNeedsReattach"), (mesh, "bNeedsUpdateTransform"), (mesh, "Owner"), (actor, "Components")],
        "the note's order: the flag clears, Owner, then the append"
    );
    assert_eq!(recorded(&x, mesh), None, "the guards record nothing");
    assert_eq!(x.call(ATTACH_FN, actor, vec![Value::Object(Some(mesh))]).unwrap(), Value::None);
    assert_eq!(recorded(&x, mesh), Some(actor), "the successful attach publishes the record");
    assert!(ow_world::actors::attached_to(&x.vm, mesh, actor).unwrap());
    assert_eq!(x.get(mesh, "bNeedsReattach"), Value::Bool(false));
    assert_eq!(x.get(mesh, "bNeedsUpdateTransform"), Value::Bool(false));
    assert_eq!(x.get(mesh, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(mesh, "bAttached"), Value::Bool(false), "bAttached is not read: left as it is");
    assert_eq!(x.get(mesh, "Scene"), scene, "no scene is set");
    assert_eq!(x.get(actor, "Components"), Value::array(vec![Value::Object(Some(mesh))]));
    x.call(ATTACH_FN, actor, vec![Value::Object(Some(mesh))]).unwrap();
    assert_eq!(x.get(actor, "Components"), Value::array(vec![Value::Object(Some(mesh)); 2]), "no duplicate check");
}

/// A broken declaration on a field a step does not read (review r1 of #511): the guards, the layer refusal and the
/// detach preflight still answer as they would. `Test.BadActor` declares `Components` as an int, and
/// `Test.BadComponent` declares `Owner` as an int.
#[test]
fn an_unrelated_declaration_error_masks_no_guard_or_refusal() {
    let mut x = fx(ParityMode::Off, false);
    let bad_actor = x.obj("Engine.BadActor");
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    x.set(bad_actor, "bDeleteMe", Value::Bool(true));
    assert_eq!(x.call(ATTACH_FN, bad_actor, vec![Value::Object(Some(mesh))]).unwrap(), Value::None, "bDeleteMe");
    let dead = x.obj("Engine.BadActor");
    x.vm.space.heap.destroy(dead).unwrap();
    assert_eq!(x.call(ATTACH_FN, dead, vec![Value::Object(Some(mesh))]).unwrap(), Value::None, "destroyed");
    let live = x.obj("Engine.BadActor");
    let n = not_yet(x.call(ATTACH_FN, live, vec![Value::Object(Some(mesh))]));
    unmarked(&n, Missing::LayerAbsent(SCENE_LAYER), ATTACH);

    let mut x = fx(ParityMode::Off, true);
    let actor = x.obj("Engine.Actor");
    let odd = x.obj("Engine.BadComponent");
    x.set(odd, "bAttached", Value::Bool(true));
    x.set(odd, "bNeedsReattach", Value::Bool(true));
    x.set(odd, "bNeedsUpdateTransform", Value::Bool(true));
    let e = x.call(ATTACH_FN, actor, vec![Value::Object(Some(odd))]).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("Owner")), "detach checks Owner before writing: {e:?}");
    assert_eq!(x.get(odd, "bAttached"), Value::Bool(true), "no early clear");
    x.set(odd, "bAttached", Value::Bool(false));
    let e = x.call(ATTACH_FN, actor, vec![Value::Object(Some(odd))]).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("Owner")), "a data error naming Owner: {e:?}");
    assert_eq!(x.get(odd, "bNeedsReattach"), Value::Bool(true), "no early clear");
    assert_eq!(x.get(odd, "bNeedsUpdateTransform"), Value::Bool(true), "no early clear");
    assert_eq!(x.get(actor, "Components"), Value::array(Vec::new()), "nothing written");
}

/// A destination whose declaration passes the outer kind check but cannot take the value (review r2 of #511):
/// `Components` declared as an array of ints. The write rules are checked for every planned write before the first,
/// so the call is a data error naming `Components`, with both flags, `Owner` and `Components` unchanged.
#[test]
fn a_components_array_of_ints_refuses_before_any_write() {
    let mut x = fx(ParityMode::Off, true);
    let actor = x.obj("Engine.IntsActor");
    // A component whose `Owner` takes any object, so only `Components` cannot take its value.
    let loose = x.obj("Engine.LooseComponent");
    x.set(loose, "bNeedsReattach", Value::Bool(true));
    x.set(loose, "bNeedsUpdateTransform", Value::Bool(true));
    let fields = ["bNeedsReattach", "bNeedsUpdateTransform", "Owner"];
    let before: Vec<Value> = fields.iter().map(|f| x.get(loose, f)).collect();
    let e = x.call(ATTACH_FN, actor, vec![Value::Object(Some(loose))]).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("Components")), "{e:?}");
    let after: Vec<Value> = fields.iter().map(|f| x.get(loose, f)).collect();
    assert_eq!(after, before, "both flags and Owner unchanged");
    let layer = x.vm.service::<SceneLayer>().unwrap();
    assert_eq!(layer.borrow().recorded_owner(loose), None, "a failed attach records nothing");
    assert_eq!(x.get(actor, "Components"), Value::array(Vec::new()));
}

/// Reference binds none of the five: the stub policy refuses them.
#[test]
fn reference_binds_nothing() {
    let mut x = fx(ParityMode::Reference, false);
    for key in [
        SET_FORCE_REF_POSE,
        SET_HIDDEN,
        SET_OWNER_NO_SEE,
        HIDE_BONE_BY_NAME,
        ATTACH_COMPONENT,
        SET_LIGHT_ENVIRONMENT,
        INIT_RB_PHYSICS,
        SPAWN_PICKUP_PARTICLES,
    ] {
        assert!(!x.vm.has_native(key), "{key} is bound in Reference");
    }
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    let actor = x.obj("Engine.Actor");
    let before = x.written(mesh);
    for (path, me, args) in [
        (FORCE, mesh, vec![Value::Bool(true)]),
        (HIDDEN, mesh, vec![Value::Bool(true)]),
        (NO_SEE, mesh, vec![Value::Bool(true)]),
        (HIDE_BONE_FN, mesh, vec![Value::Name(NameId::NONE), Value::Byte(0)]),
        (ATTACH_FN, actor, vec![Value::Object(Some(mesh))]),
        (LIGHT_FN, mesh, vec![Value::Object(None)]),
        (RB_FN, actor, vec![]),
        (PARTICLES_FN, actor, vec![]),
    ] {
        match x.call(path, me, args) {
            Err(VmError::NotYet(n)) => assert_ne!(n.record, RECORD, "{path}"),
            Err(_) => {}
            Ok(v) => panic!("{path}: bound in Reference ({v:?})"),
        }
    }
    assert_eq!(x.written(mesh), before);
}

/// An error after a native's first write is marked once, its kind and record kept; other errors pass unchanged.
#[test]
fn an_error_after_the_first_write_is_marked_once() {
    let n = NotYet::layer_absent("x", SCENE_LAYER, RECORD);
    let Err(VmError::NotYet(m)) = Err::<(), _>(after_writes(after_writes(n.into()))) else { panic!() };
    assert_eq!(m.what.as_ref(), "stopped after partial writes: x");
    assert_eq!((m.missing, m.record), (Missing::LayerAbsent(SCENE_LAYER), RECORD));
    assert!(matches!(after_writes(VmError::ServiceBorrowed("x")), VmError::ServiceBorrowed("x")));
}

// ---- part 2 (the note's section 6) ---------------------------------------------------------------------------------

/// The light environment fields of `o`: `LightEnvironment`, `PreviousLightEnvironment`, `bNeedsReattach`.
fn light_fields(x: &Fx, o: ObjRef) -> Vec<Value> {
    ["LightEnvironment", "PreviousLightEnvironment", "bNeedsReattach"].iter().map(|f| x.get(o, f)).collect()
}

/// `SetLightEnvironment` (6.2): the current value is nothing, even on an attached component with an `Owner`; a
/// component not attached gets the one write `LightEnvironment`, even with an `Owner` (the slice's case after the
/// attach); an attached one with no `Owner` and an empty `Scene` gets `PreviousLightEnvironment`, `LightEnvironment`
/// and `bNeedsReattach`; an attached one with an ordinary `Owner` gets the same three writes, and one whose owner is
/// static is the deferred reattach's `NotRead`, unmarked, nothing written (the owner rule, lane
/// IMPL-DEFERRED-REATTACH-OWNER).
#[test]
fn set_light_environment_follows_the_three_cases() {
    let mut x = fx(ParityMode::Off, true);
    let old = x.obj("Engine.LightEnvironmentComponent");
    let new = x.obj("Engine.LightEnvironmentComponent");
    let owner = x.obj("Engine.Actor");

    let same = x.obj("Engine.SkeletalMeshComponent");
    x.set(same, "LightEnvironment", Value::Object(Some(old)));
    x.set(same, "bAttached", Value::Bool(true));
    x.set(same, "Owner", Value::Object(Some(owner)));
    let before = light_fields(&x, same);
    assert_eq!(x.call(LIGHT_FN, same, vec![Value::Object(Some(old))]).unwrap(), Value::None);
    assert_eq!(light_fields(&x, same), before, "the current value: nothing");

    let loose = x.obj("Engine.SkeletalMeshComponent");
    x.set(loose, "LightEnvironment", Value::Object(Some(old)));
    x.set(loose, "Owner", Value::Object(Some(owner)));
    x.call(LIGHT_FN, loose, vec![Value::Object(Some(new))]).unwrap();
    assert_eq!(
        light_fields(&x, loose),
        vec![Value::Object(Some(new)), Value::Object(None), Value::Bool(false)],
        "not attached: LightEnvironment only"
    );

    let attached = x.obj("Engine.SkeletalMeshComponent");
    x.set(attached, "LightEnvironment", Value::Object(Some(old)));
    x.set(attached, "bAttached", Value::Bool(true));
    x.call(LIGHT_FN, attached, vec![Value::Object(Some(new))]).unwrap();
    assert_eq!(
        light_fields(&x, attached),
        vec![Value::Object(Some(new)), Value::Object(Some(old)), Value::Bool(true)],
        "attached: the previous value kept, the new one stored, the reattach flag"
    );

    let owned = x.obj("Engine.SkeletalMeshComponent");
    x.set(owned, "LightEnvironment", Value::Object(Some(old)));
    x.set(owned, "bAttached", Value::Bool(true));
    x.set(owned, "Owner", Value::Object(Some(owner)));
    x.call(LIGHT_FN, owned, vec![Value::Object(Some(new))]).unwrap();
    assert_eq!(
        light_fields(&x, owned),
        vec![Value::Object(Some(new)), Value::Object(Some(old)), Value::Bool(true)],
        "attached with an ordinary owner: the three writes"
    );

    let static_owner = x.obj("Engine.Actor");
    x.set(static_owner, "bStatic", Value::Bool(true));
    let pinned = x.obj("Engine.SkeletalMeshComponent");
    x.set(pinned, "LightEnvironment", Value::Object(Some(old)));
    x.set(pinned, "bAttached", Value::Bool(true));
    x.set(pinned, "Owner", Value::Object(Some(static_owner)));
    let before = light_fields(&x, pinned);
    unmarked(&not_yet(x.call(LIGHT_FN, pinned, vec![Value::Object(Some(new))])), Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_OWNER);
    assert_eq!(light_fields(&x, pinned), before, "nothing written");
}

/// `InitializePickupForRBPhysics` (6.3): `bUseRBPhysics` false is nothing. The set rule is lane IMPL-PICKUP-RB's
/// (`attach_mesh/pickup_rb_tests.rs`); on this toy, whose pickup declares none of its fields, it is a data error
/// before any write.
#[test]
fn the_rigid_body_set_up_is_nothing_when_the_pickup_skips_it() {
    let mut x = fx(ParityMode::Off, true);
    let pickup = x.obj("Engine.WillowPickup");
    assert_eq!(x.call(RB_FN, pickup, vec![]).unwrap(), Value::None, "bUseRBPhysics false");
    x.set(pickup, "bUseRBPhysics", Value::Bool(true));
    let before = (x.get(pickup, "bUseRBPhysics"), x.get(pickup, "PickupParticles"), x.get(pickup, "Components"));
    let e = x.call(RB_FN, pickup, vec![]).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("CollisionComponent")), "{e:?}");
    assert_eq!((x.get(pickup, "bUseRBPhysics"), x.get(pickup, "PickupParticles"), x.get(pickup, "Components")), before);
}

/// `SpawnPickupParticles` (6.4): the rule is lane IMPL-SPAWN-PICKUP-PARTICLES's (`attach_mesh/pickup_particles_tests.rs`).
/// On this toy, whose pickup declares none of the fields the note's preflight checks first, it is a data error before
/// any write, with or without a particle system.
#[test]
fn spawn_pickup_particles_on_a_toy_without_its_fields_is_a_data_error() {
    let mut x = fx(ParityMode::Off, true);
    let pickup = x.obj("Engine.WillowPickup");
    let system = x.obj("Engine.Actor");
    for held in [None, Some(system)] {
        x.set(pickup, "PickupParticles", Value::Object(held));
        let e = x.call(PARTICLES_FN, pickup, vec![]).unwrap_err();
        assert!(matches!(&e, VmError::Script { .. }), "{e:?}");
        assert_eq!(x.get(pickup, "Components"), Value::array(Vec::new()), "no component made or attached");
    }
}

/// First wins for part 2's keys (review r1 of #520): a key bound before the pack keeps its handler, and the other two
/// are still registered.
#[test]
fn a_prebound_part_2_key_keeps_its_handler_and_the_others_register() {
    let mut x = fx_with(ParityMode::Off, true, |vm| {
        vm.register_native(SET_LIGHT_ENVIRONMENT, Rc::new(|_c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Int(7)))).unwrap();
    });
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    assert_eq!(x.call(LIGHT_FN, mesh, vec![Value::Object(None)]).unwrap(), Value::Int(7), "the earlier handler kept");
    assert!(x.vm.has_native(INIT_RB_PHYSICS) && x.vm.has_native(SPAWN_PICKUP_PARTICLES));
    let pickup = x.obj("Engine.WillowPickup");
    assert_eq!(x.call(RB_FN, pickup, vec![]).unwrap(), Value::None, "this pack's handler");
}

/// The light environment's checks on their own paths (review r1 of #520): an equal value is nothing even with a broken
/// `bAttached`; on an attached component with a static `Owner`, the deferred reattach's `NotRead` comes before the
/// broken `Scene` and `PreviousLightEnvironment` declarations, and nothing is written. With an ordinary owner the
/// broken `PreviousLightEnvironment` declaration is the data error, still before any write (lane
/// IMPL-DEFERRED-REATTACH-OWNER).
#[test]
fn the_light_environment_checks_mask_neither_the_no_op_nor_the_refusal() {
    let mut x = fx(ParityMode::Off, true);
    let old = x.obj("Engine.LightEnvironmentComponent");
    let new = x.obj("Engine.LightEnvironmentComponent");
    let flag = x.obj("Engine.OddFlagLight");
    x.set(flag, "LightEnvironment", Value::Object(Some(old)));
    assert_eq!(x.call(LIGHT_FN, flag, vec![Value::Object(Some(old))]).unwrap(), Value::None, "the equal value");
    let tail = x.obj("Engine.OddTailLight");
    let owner = x.obj("Engine.Actor");
    x.set(owner, "bStatic", Value::Bool(true));
    x.set(tail, "LightEnvironment", Value::Object(Some(old)));
    x.set(tail, "bAttached", Value::Bool(true));
    x.set(tail, "Owner", Value::Object(Some(owner)));
    unmarked(&not_yet(x.call(LIGHT_FN, tail, vec![Value::Object(Some(new))])), Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_OWNER);
    assert_eq!(x.get(tail, "LightEnvironment"), Value::Object(Some(old)));
    assert_eq!(x.get(tail, "bNeedsReattach"), Value::Bool(false));
    x.set(owner, "bStatic", Value::Bool(false));
    let e = x.call(LIGHT_FN, tail, vec![Value::Object(Some(new))]).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("PreviousLightEnvironment")), "{e:?}");
    assert_eq!(x.get(tail, "LightEnvironment"), Value::Object(Some(old)), "nothing written");
}

/// A destination slot missing from the object (review r2 of #520): an attached, ownerless component with an empty
/// `Scene` whose slot vector is one short (`bNeedsReattach`'s slot gone). The call fails before any write: both light
/// fields stay unchanged.
#[test]
fn a_missing_destination_slot_refuses_before_any_light_write() {
    let mut x = fx(ParityMode::Off, true);
    let old = x.obj("Engine.LightEnvironmentComponent");
    let new = x.obj("Engine.LightEnvironmentComponent");
    let mesh = x.obj("Engine.TailSlotLight");
    x.set(mesh, "LightEnvironment", Value::Object(Some(old)));
    x.set(mesh, "bAttached", Value::Bool(true));
    let lights = |x: &Fx| (x.get(mesh, "LightEnvironment"), x.get(mesh, "PreviousLightEnvironment"));
    let before = lights(&x);
    let class = x.vm.space.heap.get(mesh).unwrap().class;
    let flag = x.vm.space.prop(class, "bNeedsReattach").unwrap();
    let slot = x.vm.space.classes.resolve(class, PropAddr::scalar(flag)).unwrap();
    let slots = x.vm.space.heap.get(mesh).unwrap().slots.len();
    assert_eq!(slot, slots - 1, "bNeedsReattach is the toy's last slot");
    x.vm.space.heap.get_mut(mesh).unwrap().slots.truncate(slot);
    let e = x.call(LIGHT_FN, mesh, vec![Value::Object(Some(new))]).unwrap_err();
    assert!(!matches!(&e, VmError::NotYet(_)), "a heap error, not a NotYet: {e:?}");
    assert_eq!(lights(&x), before, "neither light field written");
}

/// The scene refusal's place (review r2 of #520): an attached, ownerless component with a non-zero `Scene` and a
/// `PreviousLightEnvironment` that takes no object is the scene's `NotRead`, unprefixed, with nothing written.
#[test]
fn the_scene_refusal_comes_before_the_destination_checks() {
    let mut x = fx(ParityMode::Off, true);
    let old = x.obj("Engine.LightEnvironmentComponent");
    let new = x.obj("Engine.LightEnvironmentComponent");
    let odd = x.obj("Engine.OddPrevLight");
    x.set(odd, "LightEnvironment", Value::Object(Some(old)));
    x.set(odd, "bAttached", Value::Bool(true));
    x.with_scene(odd);
    let before = light_fields(&x, odd);
    unmarked(&not_yet(x.call(LIGHT_FN, odd, vec![Value::Object(Some(new))])), Missing::LayerAbsent(SCENE_RENDER_LAYER), REATTACH_SCENE);
    assert_eq!(light_fields(&x, odd), before, "nothing written");
}

/// NATIVE_ATTACH_MESH_TO_PICKUP.md section 2.1.2, tests 1, 4 and 5 (lane IMPL-DEFERRED-REATTACH-OWNER). With an
/// ordinary owner, `SetOwnerNoSee(true)` writes `bOwnerNoSee` and `bNeedsReattach` on the component only: the owner and
/// its other components are unchanged. An owner the store holds as a stand-in with no slots, or as a store handle not
/// loaded, is the "not loaded" `NotRead`: nothing written, drawn, loaded or interned. An owner that declares `bStatic`
/// as an int, or not at all, is a data error naming it.
#[test]
fn the_owner_rule_touches_only_the_component_and_checks_the_owner_first() {
    let mut x = fx(ParityMode::Off, true);
    let owner = x.obj("Engine.Actor");
    let other = x.obj("Engine.SkeletalMeshComponent");
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh, "Owner", Value::Object(Some(owner)));
    x.set(other, "Owner", Value::Object(Some(owner)));
    // The other component is in the owner's Components, so "unchanged" covers the list too (review of #714, LOW 3).
    x.set(owner, "Components", Value::array(vec![Value::Object(Some(other))]));
    let owner_slots = x.vm.space.heap.get(owner).unwrap().slots.clone();
    let other_before = x.written(other);
    x.call(NO_SEE, mesh, vec![Value::Bool(true)]).unwrap();
    assert_eq!((x.get(mesh, "bOwnerNoSee"), x.get(mesh, "bNeedsReattach")), (Value::Bool(true), Value::Bool(true)));
    assert_eq!(x.vm.space.heap.get(owner).unwrap().slots, owner_slots, "the owner is unchanged");
    assert_eq!(x.written(other), other_before, "the owner's other component is unchanged");

    let class = x.vm.find_class("Engine.Actor").unwrap();
    let stand_in = x.vm.space.alloc_stand_in(class, "Owner_StandIn", ow_object::heap::Origin::Default { class }).unwrap();
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh, "Owner", Value::Object(Some(stand_in)));
    let before = x.written(mesh);
    unmarked(&not_yet(x.call(NO_SEE, mesh, vec![Value::Bool(true)])), Missing::LayerAbsent(DEFS_LAYER), REATTACH_OWNER_NOT_LOADED);
    assert_eq!(x.written(mesh), before, "nothing written");

    // A store handle owner (review of #714, LOW 2): the rule's is_unloaded branch, with #518's counters unchanged.
    let path = ow_core::ObjectPath::parse("Engine.OwnerHolder").unwrap();
    let holder = x.vm.defs.find(&mut x.vm.space, &path).unwrap().unwrap();
    let Value::Object(Some(lazy)) = x.get(holder, "Owner") else { panic!("the holder's Owner") };
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "a store handle, not loaded");
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    x.set(mesh, "Owner", Value::Object(Some(lazy)));
    let counters = |x: &Fx| {
        let space = &x.vm.space;
        (space.heap.committed_writes(), x.vm.rng.draws(), x.vm.defs.load_transitions() + x.vm.class_code_loads(), space.names.len())
    };
    let before = (x.written(mesh), counters(&x));
    unmarked(&not_yet(x.call(NO_SEE, mesh, vec![Value::Bool(true)])), Missing::LayerAbsent(DEFS_LAYER), REATTACH_OWNER_NOT_LOADED);
    assert_eq!((x.written(mesh), counters(&x)), before, "nothing written, drawn, loaded or interned");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "the owner is still not loaded");

    for (owner_class, field) in [("Engine.OddOwnerActor", "bStatic"), ("Engine.BadActor", "bStatic")] {
        let owner = x.obj(owner_class);
        let mesh = x.obj("Engine.SkeletalMeshComponent");
        // Past the heap's write check (the owner is not an `Actor`): the rule's own declaration check is the test.
        let class = x.vm.space.heap.get(mesh).unwrap().class;
        let p = x.vm.space.prop(class, "Owner").unwrap();
        *x.vm.space.slot_mut(mesh, PropAddr::scalar(p)).unwrap() = Value::Object(Some(owner));
        let before = x.written(mesh);
        let e = x.call(NO_SEE, mesh, vec![Value::Bool(true)]).unwrap_err();
        assert!(matches!(&e, VmError::Script { message, .. } if message.contains(field)), "{owner_class}: {e:?}");
        assert_eq!(x.written(mesh), before, "{owner_class}: nothing written");
    }
}

/// Sol r2 LOW: `plan_owner_no_see` validates scalar dimensions (`array_dim == 1`) BEFORE the equality shortcut and
/// dry-runs destination writes, so a fixed-array `bNeedsReattach[2]` or `bOwnerNoSee[2]` refuses write-free with
/// `VmError::Script` even when the flag value already matches.
#[test]
fn set_owner_no_see_refuses_fixed_array_reattach_and_flag_fields() {
    use ow_object::layout::{PropKind, PropertyDecl};

    let mut x = fx(ParityMode::Off, true);
    let obj_cls = x.vm.find_class("Engine.Object").unwrap();
    let scene_ty = x.vm.space.classes.struct_by_path("Engine.Object.Pointer").unwrap();
    let decl = |vm: &mut Vm, name: &str, kind: PropKind, dim: i32| {
        PropertyDecl::new(vm.space.names.intern(name), kind).with_array_dim(dim)
    };

    // Case 1: bNeedsReattach[2] fixed array.
    let p1 = vec![
        decl(&mut x.vm, "Owner", PropKind::Object { class: obj_cls }, 1),
        decl(&mut x.vm, "Scene", PropKind::Struct(scene_ty), 1),
        decl(&mut x.vm, "bNeedsReattach", PropKind::Bool, 2),
        decl(&mut x.vm, "bOwnerNoSee", PropKind::Bool, 1),
    ];
    let bad_reattach_cls = x.vm.space.classes.define("Test.FixedArrayReattachComp", Some(obj_cls), p1).unwrap();
    let comp1 = x.vm.space.alloc(bad_reattach_cls, "Comp1", None, ow_object::heap::Origin::Runtime).unwrap();

    // Case 2: bOwnerNoSee[2] fixed array.
    let p2 = vec![
        decl(&mut x.vm, "Owner", PropKind::Object { class: obj_cls }, 1),
        decl(&mut x.vm, "Scene", PropKind::Struct(scene_ty), 1),
        decl(&mut x.vm, "bNeedsReattach", PropKind::Bool, 1),
        decl(&mut x.vm, "bOwnerNoSee", PropKind::Bool, 2),
    ];
    let bad_flag_cls = x.vm.space.classes.define("Test.FixedArrayFlagComp", Some(obj_cls), p2).unwrap();
    let comp2 = x.vm.space.alloc(bad_flag_cls, "Comp2", None, ow_object::heap::Origin::Runtime).unwrap();

    // Both equal-value (false) and changed-value (true) calls must refuse write-free with VmError::Script.
    for (comp, field) in [(comp1, "bNeedsReattach"), (comp2, "bOwnerNoSee")] {
        for arg in [false, true] {
            let w0 = x.vm.space.heap.committed_writes();
            let err = x.call(NO_SEE, comp, vec![Value::Bool(arg)]).unwrap_err();
            assert!(
                matches!(&err, VmError::Script { message, .. } if message.contains(field) && message.contains("fixed array")),
                "({field}, {arg}): expected Script error naming fixed array, got {err:?}"
            );
            assert_eq!(x.vm.space.heap.committed_writes(), w0, "({field}, {arg}): write-free");
        }
    }
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §1.1: `HideBoneByName` looks up `BoneName` in the reference
/// skeleton (`MatchRefBone`), resizes/rebuilds `BoneVisibilityStates` (`2` explicit, `0` hidden-by-parent when
/// `parent != 0 && states[parent] != 1`, else `1` visible), zeroes `SpaceBases[idx].Scale` when populated, and refuses
/// `LayerAbsent(PHYSICS_LAYER)` write-free when `PhysBodyOption != 0 && PhysicsAssetInstance != None`.
#[test]
fn hide_bone_by_name_rebuilds_visibility_zeroes_scale_and_checks_physics() {
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_world::world::skeletal::{ReferenceSkeleton, SkeletalMeshes, SkeletonBone, SkeletonSource};

    struct ToySkel;
    impl SkeletonSource for ToySkel {
        fn skeleton(&self, _: &str, _: &str, leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
            if leaf != "ToyMesh" {
                return Ok(None);
            }
            let b = |name: &str, parent: Option<usize>| SkeletonBone { name: name.into(), parent, bind: None };
            Ok(Some(ReferenceSkeleton {
                bones: vec![b("Root", None), b("Arm", Some(0)), b("Hand", Some(1)), b("Leg", Some(0))],
            }))
        }
    }

    // Build a synthetic Engine package with a real `SkeletalMesh` export (`Engine.ToyMesh`) so `reference_skeleton`
    // resolves it cleanly via `SkeletalMeshes`.
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let skel_mesh_cls = t.class("SkeletalMesh", object);
    let mut payload = ow_package::testkit::ints(&[0]);
    payload.extend_from_slice(&t.none);
    t.p.add_export(skel_mesh_cls, "ToyMesh", payload);
    let pkg_bytes = t.build();
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-hide-bone-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", pkg_bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off)
        .with_stub_policy(StubPolicy::refuse_all());
    SkeletalMeshes::install(&mut vm, Box::new(ToySkel)).unwrap();

    let obj_cls = vm.find_class("Engine.Object").unwrap();
    let skel_cls = vm.find_class("Engine.SkeletalMesh").unwrap();
    let mesh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.ToyMesh").unwrap())
        .unwrap()
        .unwrap();
    let phys_cls = vm.space.classes.define("Engine.RB_BodyInstance", Some(obj_cls), vec![]).unwrap();
    let scale_decl = PropertyDecl::new(vm.space.names.intern("Scale"), PropKind::Float);
    let atom_ty = vm.space.classes.define_struct("Core.Object.BoneAtom", None, vec![scale_decl]).unwrap();
    let decl = |vm: &mut Vm, name: &str, kind: PropKind| PropertyDecl::new(vm.space.names.intern(name), kind);
    let comp_props = vec![
        decl(&mut vm, "SkeletalMesh", PropKind::Object { class: skel_cls }),
        decl(&mut vm, "PhysicsAssetInstance", PropKind::Object { class: phys_cls }),
        decl(&mut vm, "BoneVisibilityStates", PropKind::Array(Box::new(PropKind::Byte { enum_: None }))),
        decl(&mut vm, "SpaceBases", PropKind::Array(Box::new(PropKind::Struct(atom_ty)))),
    ];
    let skel_comp_cls = vm.space.classes.define("Test.HideBoneComp", Some(obj_cls), comp_props).unwrap();
    let comp = vm.space.alloc(skel_comp_cls, "Comp", None, ow_object::heap::Origin::Runtime).unwrap();
    let set_field = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let get_field = |vm: &Vm, o: ObjRef, name: &str| -> Value {
        let c = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(c, name).unwrap();
        vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    };
    set_field(&mut vm, comp, "SkeletalMesh", Value::Object(Some(mesh)));
    let mk_atom = |s: f32| Value::Struct(Rc::new(StructValue { ty: atom_ty, fields: vec![Value::Float(s)] }));
    set_field(&mut vm, comp, "SpaceBases", Value::array(vec![mk_atom(1.0), mk_atom(1.0), mk_atom(1.0), mk_atom(1.0)]));

    // 1. Unknown bone name -> no-op, zero writes.
    let miss = vm.space.names.intern("NoSuchBone");
    let w0 = vm.space.heap.committed_writes();
    hide_bone_by_name(&mut vm, comp, miss, 0).unwrap();
    assert_eq!(vm.space.heap.committed_writes(), w0, "miss writes nothing");

    // 2. Hide Arm (index 1, PhysBodyOption = 0): Arm=2, Hand(parent=1)=0, Root=1, Leg=1; SpaceBases[1].Scale=0.0.
    let arm = vm.space.names.intern("Arm");
    hide_bone_by_name(&mut vm, comp, arm, 0).unwrap();
    assert_eq!(
        get_field(&vm, comp, "BoneVisibilityStates"),
        Value::array(vec![Value::Byte(1), Value::Byte(2), Value::Byte(0), Value::Byte(1)])
    );
    let scales: Vec<f32> = get_field(&vm, comp, "SpaceBases")
        .elements()
        .unwrap()
        .iter()
        .map(|v| match v {
            Value::Struct(s) => match s.fields[0] {
                Value::Float(f) => f,
                _ => panic!(),
            },
            _ => panic!(),
        })
        .collect();
    assert_eq!(scales, vec![1.0, 0.0, 1.0, 1.0]);

    // 3. Hide Leg (index 3, PhysBodyOption = 1, PhysicsAssetInstance == None): preserves Arm/Hand, sets Leg=2.
    let leg = vm.space.names.intern("Leg");
    hide_bone_by_name(&mut vm, comp, leg, 1).unwrap();
    assert_eq!(
        get_field(&vm, comp, "BoneVisibilityStates"),
        Value::array(vec![Value::Byte(1), Value::Byte(2), Value::Byte(0), Value::Byte(2)])
    );

    // 4. PhysBodyOption != 0 with PhysicsAssetInstance != None -> LayerAbsent(PHYSICS_LAYER), zero writes!
    let phys = vm.space.alloc(phys_cls, "PhysInst", None, ow_object::heap::Origin::Runtime).unwrap();
    set_field(&mut vm, comp, "PhysicsAssetInstance", Value::Object(Some(phys)));
    let root_name = vm.space.names.intern("Root");
    let w1 = vm.space.heap.committed_writes();
    let vis_before = get_field(&vm, comp, "BoneVisibilityStates");
    let n = not_yet(hide_bone_by_name(&mut vm, comp, root_name, 2).map(|()| Value::None));
    unmarked(&n, Missing::LayerAbsent(PHYSICS_LAYER), HIDE_BONE_PHYSICS);
    assert_eq!(vm.space.heap.committed_writes(), w1, "physics refusal is write-free");
    assert_eq!(get_field(&vm, comp, "BoneVisibilityStates"), vis_before);

    // 5. Hiding Root (index 0) on a fresh component sets Root=2; children with parent == 0 stay 1 per native rule.
    let fresh = vm.space.alloc(skel_comp_cls, "Fresh", None, ow_object::heap::Origin::Runtime).unwrap();
    set_field(&mut vm, fresh, "SkeletalMesh", Value::Object(Some(mesh)));
    hide_bone_by_name(&mut vm, fresh, root_name, 0).unwrap();
    assert_eq!(
        get_field(&vm, fresh, "BoneVisibilityStates"),
        Value::array(vec![Value::Byte(2), Value::Byte(1), Value::Byte(1), Value::Byte(1)])
    );

    // 6. Unloaded / short-slot stand-in component refuses LayerAbsent(DEFS_LAYER) instead of Heap(SlotOutOfRange).
    let stand_in = vm
        .space
        .alloc_stand_in(skel_comp_cls, "ShortComp", ow_object::heap::Origin::Default { class: skel_comp_cls })
        .unwrap();
    let w2 = vm.space.heap.committed_writes();
    let n = not_yet(hide_bone_by_name(&mut vm, stand_in, arm, 0).map(|()| Value::None));
    assert_eq!(n.missing, Missing::LayerAbsent(DEFS_LAYER), "{n}");
    assert_eq!(vm.space.heap.committed_writes(), w2, "stand-in refusal is write-free");

    // 7. Malformed `SpaceBases` (non-array) and malformed `BoneAtom.Scale` (Int instead of Float) return VmError::Script
    //    write-free instead of being silently ignored.
    let bad_sb_props = vec![
        decl(&mut vm, "SkeletalMesh", PropKind::Object { class: skel_cls }),
        decl(&mut vm, "BoneVisibilityStates", PropKind::Array(Box::new(PropKind::Byte { enum_: None }))),
        decl(&mut vm, "SpaceBases", PropKind::Int),
    ];
    let bad_sb_cls = vm.space.classes.define("Test.BadSpaceBasesComp", Some(obj_cls), bad_sb_props).unwrap();
    let bad_sb = vm.space.alloc(bad_sb_cls, "BadSB", None, ow_object::heap::Origin::Runtime).unwrap();
    set_field(&mut vm, bad_sb, "SkeletalMesh", Value::Object(Some(mesh)));
    let w3 = vm.space.heap.committed_writes();
    assert!(matches!(hide_bone_by_name(&mut vm, bad_sb, arm, 0), Err(VmError::Script { .. })));
    assert_eq!(vm.space.heap.committed_writes(), w3, "malformed SpaceBases is write-free");

    let bad_scale_decl = PropertyDecl::new(vm.space.names.intern("Scale"), PropKind::Int);
    let bad_atom_ty = vm.space.classes.define_struct("Test.BadBoneAtom", None, vec![bad_scale_decl]).unwrap();
    let bad_atom_props = vec![
        decl(&mut vm, "SkeletalMesh", PropKind::Object { class: skel_cls }),
        decl(&mut vm, "BoneVisibilityStates", PropKind::Array(Box::new(PropKind::Byte { enum_: None }))),
        decl(&mut vm, "SpaceBases", PropKind::Array(Box::new(PropKind::Struct(bad_atom_ty)))),
    ];
    let bad_atom_cls = vm.space.classes.define("Test.BadBoneAtomComp", Some(obj_cls), bad_atom_props).unwrap();
    let bad_atom_comp = vm.space.alloc(bad_atom_cls, "BadAtom", None, ow_object::heap::Origin::Runtime).unwrap();
    set_field(&mut vm, bad_atom_comp, "SkeletalMesh", Value::Object(Some(mesh)));
    let mk_bad_atom = || Value::Struct(Rc::new(StructValue { ty: bad_atom_ty, fields: vec![Value::Int(1)] }));
    set_field(&mut vm, bad_atom_comp, "SpaceBases", Value::array(vec![mk_bad_atom(), mk_bad_atom()]));
    let w4 = vm.space.heap.committed_writes();
    assert!(matches!(hide_bone_by_name(&mut vm, bad_atom_comp, arm, 0), Err(VmError::Script { .. })));
    assert_eq!(vm.space.heap.committed_writes(), w4, "malformed BoneAtom.Scale is write-free");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §1.2 + `DefStore::is_skipped_or_inherited` regressions:
/// - `Actor.AttachComponent` on an already-attached `SkeletalMeshComponent` nested inside a prior owner's
///   `SkeletalMeshComponent.Attachments` removes it from `Attachments`, clears `ParentAnimComponent = None`, clears
///   `bAttached` and any stale non-zero `Scene`, sets `Owner = target`, and appends to `target.Components`.
/// - Direct and archetype-inherited decode skips (`DefStore::is_skipped_or_inherited`) on `SkeletalMesh`
///   (`HideBoneByName`), `bAttached` (`AttachComponent`), and `bOwnerNoSee` (`SetOwnerNoSee`) refuse write-free as
///   typed `NotRead`.
#[test]
fn attach_component_detaches_nested_skeletal_attachments_and_refuses_decode_skips() {
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_package::testkit::reflect::toy_array_of;
    use ow_package::testkit::{Export, ints};

    // 1. Nested skeletal `Attachments` + `ParentAnimComponent` cleanup + stale `Scene` clear.
    let mut x = fx(ParityMode::Off, true);
    let obj_cls = x.vm.find_class("Engine.Object").unwrap();
    let skel_base = x.vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let att_decl = PropertyDecl::new(x.vm.space.names.intern("Component"), PropKind::Object { class: obj_cls });
    let att_ty = x.vm.space.classes.define_struct("Engine.Attachment", None, vec![att_decl]).unwrap();
    let skel_ext_p = vec![
        PropertyDecl::new(
            x.vm.space.names.intern("Attachments"),
            PropKind::Array(Box::new(PropKind::Struct(att_ty))),
        ),
        PropertyDecl::new(x.vm.space.names.intern("ParentAnimComponent"), PropKind::Object { class: skel_base }),
    ];
    let skel_ext_cls = x.vm.space.classes.define("Test.NestedSkelComp", Some(skel_base), skel_ext_p).unwrap();

    let old_owner = x.obj("Engine.Actor");
    let new_owner = x.obj("Engine.Actor");
    let host_skel = x.vm.space.alloc(skel_ext_cls, "HostSkel", None, ow_object::heap::Origin::Runtime).unwrap();
    let child_skel = x.vm.space.alloc(skel_ext_cls, "ChildSkel", None, ow_object::heap::Origin::Runtime).unwrap();
    let sibling = x.obj("Engine.SkeletalMeshComponent");
    let mk_att = |o: ObjRef| Value::Struct(Rc::new(StructValue { ty: att_ty, fields: vec![Value::Object(Some(o))] }));
    x.set(host_skel, "Attachments", Value::array(vec![mk_att(sibling), mk_att(child_skel)]));
    x.set(old_owner, "Components", Value::array(vec![Value::Object(Some(host_skel))]));
    x.set(child_skel, "bAttached", Value::Bool(true));
    x.set(child_skel, "Owner", Value::Object(Some(old_owner)));
    x.set(child_skel, "ParentAnimComponent", Value::Object(Some(host_skel)));
    x.with_scene(child_skel);

    attach_component(&mut x.vm, new_owner, Some(child_skel)).unwrap();
    assert_eq!(x.get(host_skel, "Attachments"), Value::array(vec![mk_att(sibling)]), "removed from nested Attachments");
    assert_eq!(x.get(child_skel, "ParentAnimComponent"), Value::Object(None), "ParentAnimComponent cleared");
    assert_eq!(x.get(child_skel, "bAttached"), Value::Bool(false));
    assert!(is_zero(&x.get(child_skel, "Scene"), "test").unwrap(), "stale Scene cleared on detach");
    assert_eq!(x.get(child_skel, "Owner"), Value::Object(Some(new_owner)));
    assert_eq!(x.get(new_owner, "Components"), Value::array(vec![Value::Object(Some(child_skel))]));

    // 2. Direct & archetype-inherited decode skips on SkeletalMesh, bAttached, and bOwnerNoSee -> NotRead!
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-attach-skips-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut t = ScriptToy::with_imports(&IMPORTS);
        let obj = t.class("Object", 0);
        let ptr = toy_struct(&mut t, obj, "Pointer", None);
        t.prop("Int", ptr, "Dummy", 0, 0);
        let actor_c = t.class("Actor", obj);
        t.prop("Bool", actor_c, "bDeleteMe", 0, 0);
        toy_array_of(&mut t, actor_c, "Components", "Object", obj);
        let comp_c = t.class("SkeletalMeshComponent", obj);
        t.prop("Object", comp_c, "SkeletalMesh", 0, obj);
        t.prop("Object", comp_c, "Owner", 0, actor_c);
        t.prop("Struct", comp_c, "Scene", 0, ptr);
        t.prop("Bool", comp_c, "bAttached", 0, 0);
        t.prop("Bool", comp_c, "bNeedsReattach", 0, 0);
        t.prop("Bool", comp_c, "bNeedsUpdateTransform", 0, 0);
        t.prop("Bool", comp_c, "bOwnerNoSee", 0, 0);

        let mut add_pair = |name: &str, prop_name: &str| {
            let mut body = ints(&[0]);
            body.extend(t.p.tag(prop_name, "IntProperty", &ints(&[1, 2])));
            body.extend_from_slice(&t.none);
            let arch = t.p.add_export(comp_c, &format!("{name}_Direct"), body);
            let mut child_body = ints(&[0]);
            child_body.extend_from_slice(&t.none);
            let mut child = Export::new(comp_c, &format!("{name}_Inherited"), child_body);
            child.archetype = arch;
            t.p.add_export_with(child);
        };
        add_pair("SkipMesh", "SkeletalMesh");
        add_pair("SkipAttached", "bAttached");
        add_pair("SkipNoSee", "bOwnerNoSee");
        t.build()
    };
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", pkg.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    add_empty_scene(&mut vm).unwrap();
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let actor = vm.space.alloc(actor_cls, "A", None, ow_object::heap::Origin::Runtime).unwrap();
    let bone = vm.space.names.intern("Arm");
    for suffix in ["Direct", "Inherited"] {
        let c_mesh = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse(&format!("Engine.SkipMesh_{suffix}")).unwrap()).unwrap().unwrap();
        let err = hide_bone_by_name(&mut vm, c_mesh, bone, 0).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("SkeletalMesh")), "{suffix}: {err:?}");

        let c_att = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse(&format!("Engine.SkipAttached_{suffix}")).unwrap()).unwrap().unwrap();
        let err = attach_component(&mut vm, actor, Some(c_att)).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("bAttached")), "{suffix}: {err:?}");

        let c_ns = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse(&format!("Engine.SkipNoSee_{suffix}")).unwrap()).unwrap().unwrap();
        let err = plan_owner_no_see(&vm, c_ns, true, "SetOwnerNoSee").unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("bOwnerNoSee")), "{suffix}: {err:?}");
    }
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Finding 4: when `old_owner.Components` directly contains `component`, `Actor.AttachComponent` finishes
/// detaching there without scanning `AllComponents` or unrelated `SkeletalMeshComponent.Attachments` (so an unrelated
/// unloaded `SkeletalMeshComponent` on `old_owner` does not block direct reattachment).
#[test]
fn sol_r1_direct_reattach_skips_unrelated_unloaded_skeletal_components() {
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::toy_array_of;

    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-direct-reattach-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut t = ScriptToy::with_imports(&IMPORTS);
        let obj = t.class("Object", 0);
        let ptr = toy_struct(&mut t, obj, "Pointer", None);
        t.prop("Int", ptr, "Dummy", 0, 0);
        let actor_c = t.class("Actor", obj);
        t.prop("Bool", actor_c, "bDeleteMe", 0, 0);
        toy_array_of(&mut t, actor_c, "Components", "Object", obj);
        toy_array_of(&mut t, actor_c, "AllComponents", "Object", obj);
        let comp_c = t.class("SkeletalMeshComponent", obj);
        t.prop("Object", comp_c, "Owner", 0, actor_c);
        t.prop("Object", comp_c, "OtherComp", 0, comp_c);
        t.prop("Struct", comp_c, "Scene", 0, ptr);
        t.prop("Bool", comp_c, "bAttached", 0, 0);
        t.prop("Bool", comp_c, "bNeedsReattach", 0, 0);
        t.prop("Bool", comp_c, "bNeedsUpdateTransform", 0, 0);
        // Holder export with a reference to an unloaded SkeletalMeshComponent.
        let mut cold_body = ints(&[0]);
        cold_body.extend_from_slice(&t.none);
        let cold_idx = t.p.add_export(comp_c, "ColdUnrelatedSkel", cold_body);
        let mut holder_body = ints(&[0]);
        holder_body.extend(t.p.object_tag("OtherComp", cold_idx));
        holder_body.extend_from_slice(&t.none);
        t.p.add_export(comp_c, "RefHolder", holder_body);
        t.build()
    };
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", pkg.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    add_empty_scene(&mut vm).unwrap();

    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let skel_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    // Create an unloaded handle for `Engine.ColdUnrelatedSkel` by loading `RefHolder` (which references it lazily).
    let holder = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.RefHolder").unwrap()).unwrap().unwrap();
    let owner_p = vm.space.prop(skel_cls, "Owner").unwrap();
    let other_p = vm.space.prop(skel_cls, "OtherComp").unwrap();
    let Value::Object(Some(unloaded_skel)) = *vm.space.read(holder, ow_object::ids::PropAddr::scalar(other_p)).unwrap() else {
        panic!("expected lazy ref to ColdUnrelatedSkel");
    };
    assert!(vm.defs.is_unloaded(&vm.space, unloaded_skel));

    // Attach `comp` directly on `old_owner.Components` alongside `unloaded_skel`, and also list `unloaded_skel` in
    // `AllComponents`. Reattaching `comp` to `new_owner` must succeed without touching `unloaded_skel`!
    let old_owner = vm.space.alloc(actor_cls, "OldOwner", None, ow_object::heap::Origin::Runtime).unwrap();
    let new_owner = vm.space.alloc(actor_cls, "NewOwner", None, ow_object::heap::Origin::Runtime).unwrap();
    let comp = vm.space.alloc(skel_cls, "MovedComp", None, ow_object::heap::Origin::Runtime).unwrap();
    let p_comps = vm.space.prop(actor_cls, "Components").unwrap();
    let p_all = vm.space.prop(actor_cls, "AllComponents").unwrap();
    let p_att = vm.space.prop(skel_cls, "bAttached").unwrap();
    vm.space.write(old_owner, ow_object::ids::PropAddr::scalar(p_comps), Value::array(vec![Value::Object(Some(comp)), Value::Object(Some(unloaded_skel))])).unwrap();
    vm.space.write(old_owner, ow_object::ids::PropAddr::scalar(p_all), Value::array(vec![Value::Object(Some(unloaded_skel))])).unwrap();
    vm.space.write(comp, ow_object::ids::PropAddr::scalar(p_att), Value::Bool(true)).unwrap();
    vm.space.write(comp, ow_object::ids::PropAddr::scalar(owner_p), Value::Object(Some(old_owner))).unwrap();

    // Ensure the class table has an Attachments property on a subclass so we know the scan path wasn't skipped merely
    // due to missing properties.
    let _extra = vm.space.classes.define(
        "Test.Unused",
        Some(skel_cls),
        vec![PropertyDecl::new(vm.space.names.intern("Extra"), PropKind::Int)],
    ).unwrap();

    let loads_before = vm.defs.load_transitions();
    attach_component(&mut vm, new_owner, Some(comp)).unwrap();
    assert_eq!(vm.defs.load_transitions(), loads_before, "direct reattach must not load unrelated skeletal mesh");
    assert!(vm.defs.is_unloaded(&vm.space, unloaded_skel), "unrelated skeletal mesh stays unloaded");
    assert_eq!(
        *vm.space.read(old_owner, ow_object::ids::PropAddr::scalar(p_comps)).unwrap(),
        Value::array(vec![Value::Object(Some(unloaded_skel))])
    );
    assert_eq!(
        *vm.space.read(new_owner, ow_object::ids::PropAddr::scalar(p_comps)).unwrap(),
        Value::array(vec![Value::Object(Some(comp))])
    );
    assert_eq!(*vm.space.read(comp, ow_object::ids::PropAddr::scalar(owner_p)).unwrap(), Value::Object(Some(new_owner)));

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
