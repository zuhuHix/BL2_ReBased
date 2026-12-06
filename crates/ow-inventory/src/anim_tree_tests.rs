//! Tests of `SkeletalMeshComponent.SetAnimTreeTemplate` in Off (`NATIVE_SET_ANIM_TREE_TEMPLATE.md` and
//! `NATIVE_INVENTORY_EQUIP_AND_ANIM_TREE.md` section 6) on one invented `Engine` package built with
//! `ow_package::testkit` (AGENTS.md rule 9): `Actor`, `ActorComponent` (`Owner`), `SkeletalMeshComponent` with the
//! note's fields and the native, and `ToyOwner`, an actor whose `PostInitAnimTree` and `AnimTreeUpdated` events call
//! invented natives that the tests bind. Every call goes through the VM, and every refusal is graded by its `NotYet`
//! kind.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{NameId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::{Asm, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativeCall, StubPolicy, Vm};
use ow_vm::error::VmError;

use super::*;

const NATIVE: u32 = 0x400 | 0x20000;
const EVENT_FLAGS: u32 = 0x1 | 0x2 | 0x800 | 0x20000;
static NEXT: AtomicU32 = AtomicU32::new(0);

const IMPORTS: [&str; 9] = [
    "Class",
    "Function",
    "ObjectProperty",
    "BoolProperty",
    "IntProperty",
    "FloatProperty",
    "ByteProperty",
    "ArrayProperty",
    "MapProperty",
];

const PATH: &str = "Engine.SkeletalMeshComponent.SetAnimTreeTemplate";
const RECORD_KEY: &str = "ToyOwner.ToyRecord(object)";
const POST_INIT_KEY: &str = "ToyOwner.ToyPostInit(object)";
/// Fields the teardown writes, checked unchanged after a preflight refusal.
const WRITTEN: [&str; 5] = [
    "AnimTreeTemplate",
    "bAnimTreeInitialised",
    "bForceNonThreadedSkelUpdate",
    "ActiveMorphs",
    "SkelControlTickArray",
];

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    let component = t.class("ActorComponent", object);
    t.prop("Object", component, "Owner", 0, actor);
    let mesh = t.class("SkeletalMeshComponent", component);
    t.prop("Object", mesh, "AnimTreeTemplate", 0, object);
    t.prop("Object", mesh, "Animations", 0, object);
    t.prop("Object", mesh, "SkeletalMesh", 0, object);
    t.prop("Object", mesh, "ParentAnimComponent", 0, component);
    t.prop("Bool", mesh, "bAnimTreeInitialised", 0, 0);
    t.prop("Bool", mesh, "bForceNonThreadedSkelUpdate", 0, 0);
    t.prop("Bool", mesh, "bUpdateComposeSkeletonPasses", 0, 0);
    t.prop("Int", mesh, "TickTag", 0, 0);
    t.prop("Int", mesh, "InitTag", 0, 0);
    for name in LISTS {
        let array = t.p.next_export();
        t.prop("Array", mesh, name, 0, array + 1);
        t.prop("Object", array, name, 0, object);
    }
    for name in ["MorphSets", "AnimSets"] {
        let array = t.p.next_export();
        t.prop("Array", mesh, name, 0, array + 1);
        t.prop("Object", array, name, 0, object);
    }
    let rel = t.p.next_export();
    t.prop("Array", mesh, "AnimTickRelevancyArray", 0, rel + 1);
    t.prop("Int", rel, "AnimTickRelevancyArray", 0, 0);
    let wt = t.p.next_export();
    t.prop("Array", mesh, "AnimTickWeightsArray", 0, wt + 1);
    t.prop("Float", wt, "AnimTickWeightsArray", 0, 0);
    for name in ["SkelControlIndex", "PostPhysSkelControlIndex"] {
        let array = t.p.next_export();
        t.prop("Array", mesh, name, 0, array + 1);
        t.prop("Byte", array, name, 0, 0);
    }
    t.prop_tail("Map", mesh, "MorphTargetIndexMap", 0, &ow_package::testkit::ints(&[0, 0]));
    let template = Param { type_ref: object, ..Param::new("Object", "NewTemplate") };
    t.function(mesh, "SetAnimTreeTemplate", &[template], None, &[], &FunctionSpec::new(NATIVE, "SetAnimTreeTemplate"), |_| None);
    let owner = t.class("ToyOwner", actor);
    let skel = || Param { type_ref: component, ..Param::new("Object", "SkelMesh") };
    let record = t.function(owner, "ToyRecord", &[skel()], None, &[], &FunctionSpec::new(NATIVE, "ToyRecord"), |_| None);
    let post_init = t.function(owner, "ToyPostInit", &[skel()], None, &[], &FunctionSpec::new(NATIVE, "ToyPostInit"), |_| None);
    t.function(owner, "PostInitAnimTree", &[skel()], None, &[], &FunctionSpec::new(EVENT_FLAGS, "PostInitAnimTree"), |f| {
        let mut a = Asm::new();
        a.stmt().final_function(post_init.function, |a| {
            a.local(f.get("SkelMesh"));
        });
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.function(owner, "AnimTreeUpdated", &[skel()], None, &[], &FunctionSpec::new(EVENT_FLAGS, "AnimTreeUpdated"), |f| {
        let mut a = Asm::new();
        a.stmt().final_function(record.function, |a| {
            a.local(f.get("SkelMesh"));
        });
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    t.build()
}

/// What `ToyPostInit` and `ToyRecord` saw, and whether `ToyRecord` refuses.
#[derive(Default)]
struct Seen {
    calls: Vec<(Option<ObjRef>, Value)>,
    events: Vec<(&'static str, bool)>,
    refuse: bool,
}

struct AnimClasses {
    anim_blend_child: StructId,
    anim_group: StructId,
    skel_control_list_head: StructId,
}

struct Fx {
    vm: Vm,
    dir: PathBuf,
    seen: Rc<RefCell<Seen>>,
    anim: AnimClasses,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn pdecl(space: &mut ObjectSpace, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(space.names.intern(name), kind)
}

fn struct_fields(v: &Value) -> &[Value] {
    match v {
        Value::Struct(s) => &s.fields,
        other => panic!("expected Value::Struct, got {other:?}"),
    }
}

fn define_anim_classes(space: &mut ObjectSpace) -> AnimClasses {
    let object = space.classes.by_path("Engine.Object").unwrap();
    let obj = PropKind::Object { class: object };
    let arr_obj = PropKind::Array(Box::new(obj.clone()));

    let fields = vec![
        pdecl(space, "Anim", obj.clone()),
        pdecl(space, "bMirrorSkeleton", PropKind::Bool),
        pdecl(space, "bIsAdditive", PropKind::Bool),
        pdecl(space, "Weight", PropKind::Float),
        pdecl(space, "AdditiveWeightScale", PropKind::Float),
    ];
    let anim_blend_child = space.classes.define_struct("Engine.AnimBlendChild", None, fields).unwrap();

    let fields = vec![
        pdecl(space, "SynchMaster", obj.clone()),
        pdecl(space, "NotifyMaster", obj.clone()),
        pdecl(space, "SynchPctPosition", PropKind::Float),
    ];
    let anim_group = space.classes.define_struct("Engine.AnimGroup", None, fields).unwrap();

    let fields = vec![
        pdecl(space, "ControlHead", obj.clone()),
        pdecl(space, "BoneName", PropKind::Name),
    ];
    let skel_control_list_head = space.classes.define_struct("Engine.SkelControlListHead", None, fields).unwrap();

    let fields = vec![
        pdecl(space, "SkelComponent", obj.clone()),
        pdecl(space, "ParentNodes", arr_obj.clone()),
        pdecl(space, "NodeTickTag", PropKind::Int),
        pdecl(space, "NodeInitTag", PropKind::Int),
        pdecl(space, "TickArrayIndex", PropKind::Int),
        pdecl(space, "bRelevant", PropKind::Bool),
        pdecl(space, "bJustBecameRelevant", PropKind::Bool),
        pdecl(space, "bCallScriptEventOnInit", PropKind::Bool),
        pdecl(space, "NodeTotalWeight", PropKind::Float),
        pdecl(space, "bTickDuringPausedAnims", PropKind::Bool),
        pdecl(space, "bDisableCaching", PropKind::Bool),
    ];
    let anim_node = space.classes.define("Engine.AnimNode", Some(object), fields).unwrap();

    let fields = vec![
        pdecl(space, "AnimSeqName", PropKind::Name),
        pdecl(space, "AnimSeq", obj.clone()),
        pdecl(space, "AnimLinkupIndex", PropKind::Int),
        pdecl(space, "CachedNumDesiredBones", PropKind::Int),
        pdecl(space, "bIsIssuingNotifies", PropKind::Bool),
        pdecl(space, "MetaDataSkelControlList", arr_obj.clone()),
        pdecl(space, "bPlaying", PropKind::Bool),
        pdecl(space, "ActiveCameraAnimInstance", obj.clone()),
        pdecl(space, "CurrentTime", PropKind::Float),
        pdecl(space, "PreviousTime", PropKind::Float),
    ];
    let _anim_seq = space.classes.define("Engine.AnimNodeSequence", Some(anim_node), fields).unwrap();

    let fields = vec![pdecl(space, "Children", PropKind::Array(Box::new(PropKind::Struct(anim_blend_child))))];
    let anim_blend = space.classes.define("Engine.AnimNodeBlendBase", Some(anim_node), fields).unwrap();
    let slot_fields = vec![
        pdecl(space, "TargetWeight", PropKind::Array(Box::new(PropKind::Float))),
        pdecl(space, "SynchNode", obj.clone()),
    ];
    let _anim_slot = space.classes.define("Engine.AnimNodeSlot", Some(anim_blend), slot_fields).unwrap();

    let fields = vec![
        pdecl(space, "AnimGroups", PropKind::Array(Box::new(PropKind::Struct(anim_group)))),
        pdecl(space, "bEnablePooling", PropKind::Bool),
        pdecl(space, "bRebuildAnimTickArray", PropKind::Bool),
        pdecl(space, "bParentNodeArrayBuilt", PropKind::Bool),
        pdecl(space, "AnimTreeTemplate", obj.clone()),
        pdecl(space, "AnimTickArray", arr_obj.clone()),
        pdecl(space, "RootMorphNodes", arr_obj.clone()),
        pdecl(space, "SkelControlLists", PropKind::Array(Box::new(PropKind::Struct(skel_control_list_head)))),
    ];
    let _anim_tree = space.classes.define("Engine.AnimTree", Some(anim_blend), fields).unwrap();

    let fields = vec![
        pdecl(space, "NextControl", obj.clone()),
        pdecl(space, "ControlTickTag", PropKind::Int),
        pdecl(space, "bPostPhysicsController", PropKind::Bool),
    ];
    let _skel_ctrl = space.classes.define("Engine.SkelControlBase", Some(object), fields).unwrap();
    let _skel_mesh = space.classes.define("Engine.SkeletalMesh", Some(object), vec![]).unwrap();

    let fields = vec![pdecl(space, "Group", obj.clone())];
    let _interp_group_inst = space.classes.define("Engine.InterpGroupInst", Some(object), fields).unwrap();

    let fields = vec![
        pdecl(space, "bFinished", PropKind::Bool),
        pdecl(space, "bAutoReleaseWhenFinished", PropKind::Bool),
        pdecl(space, "MoveTrack", obj.clone()),
        pdecl(space, "MoveInst", obj.clone()),
        pdecl(space, "SourceAnimNode", obj.clone()),
        pdecl(space, "InterpGroupInst", obj),
    ];
    let _cam_anim_inst = space.classes.define("Engine.CameraAnimInst", Some(object), fields).unwrap();

    AnimClasses {
        anim_blend_child,
        anim_group,
        skel_control_list_head,
    }
}

/// A VM in `mode`, with the empty registry layer when `registry` is set.
fn fx(mode: ParityMode, registry: bool) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-anim-tree-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let e = engine();
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", e.as_slice())], IdentityPolicy::FirstInScanOrder, mode)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode)
        .with_stub_policy(StubPolicy::refuse_all());
    for c in ["Engine.SkeletalMeshComponent", "Engine.ToyOwner"] {
        vm.find_class(c).unwrap();
    }
    let anim = define_anim_classes(&mut vm.space);
    register(&mut vm).unwrap();
    if registry {
        add_empty_registry(&mut vm).unwrap();
        add_empty_registry(&mut vm).unwrap(); // a second add keeps the one layer
    }
    let seen = Rc::new(RefCell::new(Seen::default()));
    let s = seen.clone();
    vm.register_native(
        RECORD_KEY,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let arg = c.arg(0)?.clone();
            let init = match &arg {
                Value::Object(Some(m)) => {
                    let cl = c.vm.space.heap.get(*m)?.class;
                    let p = c.vm.space.prop(cl, "bAnimTreeInitialised").unwrap();
                    matches!(c.vm.space.read(*m, PropAddr::scalar(p))?, Value::Bool(true))
                }
                _ => false,
            };
            s.borrow_mut().calls.push((c.this, arg));
            s.borrow_mut().events.push(("AnimTreeUpdated", init));
            if s.borrow().refuse {
                return Err(NotYet::not_read("an invented owner refusal", "toy").into());
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    let s2 = seen.clone();
    vm.register_native(
        POST_INIT_KEY,
        Rc::new(move |c: &mut NativeCall<'_>| {
            let arg = c.arg(0)?.clone();
            let init = match &arg {
                Value::Object(Some(m)) => {
                    let cl = c.vm.space.heap.get(*m)?.class;
                    let p = c.vm.space.prop(cl, "bAnimTreeInitialised").unwrap();
                    matches!(c.vm.space.read(*m, PropAddr::scalar(p))?, Value::Bool(true))
                }
                _ => false,
            };
            s2.borrow_mut().events.push(("PostInitAnimTree", init));
            Ok(Value::None)
        }),
    )
    .unwrap();
    Fx { vm, dir, seen, anim }
}

impl Fx {
    fn obj(&mut self, class: &str) -> ObjRef {
        if let Some(c) = self.vm.space.classes.by_path(class) {
            return self.vm.space.alloc(c, "Obj", None, Origin::Runtime).unwrap();
        }
        let c = self.vm.find_class(class).unwrap();
        ow_vm::interp::instantiate_from_defaults(&mut self.vm, c).unwrap()
    }

    fn make_struct(&mut self, ty: StructId, fields: Vec<(&str, Value)>) -> Value {
        let mut v = self.vm.space.classes.zero_value(&PropKind::Struct(ty));
        let layout = self.vm.space.classes.struct_layout(ty).unwrap().clone();
        let sv = v.struct_mut().unwrap();
        for (name, val) in fields {
            let id = self.vm.space.names.intern(name);
            let (i, _) = layout.field(id).unwrap();
            sv.fields[usize::try_from(i).unwrap()] = val;
        }
        v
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

    fn call(&mut self, me: ObjRef, template: Option<ObjRef>) -> Result<Value, VmError> {
        let f = self.vm.find_function(PATH)?;
        Ok(self.vm.call(f, Some(me), vec![Value::Object(template)])?.ret)
    }

    /// A component whose to-be-written fields hold something other than what the teardown writes.
    fn dirty_mesh(&mut self) -> ObjRef {
        let mesh = self.obj("Engine.SkeletalMeshComponent");
        let thing = self.obj("Engine.Actor");
        self.set(mesh, "AnimTreeTemplate", Value::Object(Some(thing)));
        self.set(mesh, "bAnimTreeInitialised", Value::Bool(true));
        self.set(mesh, "bForceNonThreadedSkelUpdate", Value::Bool(true));
        for name in ["AnimAlwaysTickArray", "SkelControlTickArray", "ActiveMorphs", "ActiveCurveMorphs"] {
            self.set(mesh, name, Value::array(vec![Value::Object(Some(thing))]));
        }
        mesh
    }
}

fn not_yet(r: Result<Value, VmError>) -> NotYet {
    match r {
        Err(VmError::NotYet(n)) => n,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

fn len(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.len(),
        other => panic!("expected an array, got {other:?}"),
    }
}

/// A world without the registry layer: the walk is `NotYet { LayerAbsent }`, unmarked, and nothing is written.
#[test]
fn without_the_registry_layer_the_walk_is_layer_absent() {
    let mut x = fx(ParityMode::Off, false);
    let mesh = x.dirty_mesh();
    let before = x.written(mesh);
    let n = not_yet(x.call(mesh, None));
    assert_eq!(n.missing, Missing::LayerAbsent(REGISTRY_LAYER));
    assert_eq!((n.what.as_ref(), n.record), (REGISTRY, RECORD));
    assert!(!ow_core::notyet::is_partial_writes(&n.what));
    assert_eq!(x.written(mesh), before);
}

/// `TICK_NODES` retired (section 6.1): `AnimNodeSequence` entries in `AnimTickArray` with an active `CameraAnimInst`
/// stop the camera anim (when `InterpGroupInst` is `None` or has `Group == None`); a non-`None` `InterpGroupInst.Group`
/// refuses with narrow `CAMERA_INTERP_GROUP` before any write.
#[test]
fn tick_nodes_stops_camera_anim_and_refuses_non_none_interp_group() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let seq = x.obj("Engine.AnimNodeSequence");
    let cam = x.obj("Engine.CameraAnimInst");
    let igi = x.obj("Engine.InterpGroupInst");
    let grp = x.obj("Engine.Actor");
    let dummy = x.obj("Engine.Actor");
    x.set(cam, "MoveTrack", Value::Object(Some(dummy)));
    x.set(cam, "MoveInst", Value::Object(Some(dummy)));
    x.set(cam, "SourceAnimNode", Value::Object(Some(seq)));
    x.set(cam, "InterpGroupInst", Value::Object(Some(igi)));
    x.set(igi, "Group", Value::Object(Some(grp)));
    x.set(seq, "ActiveCameraAnimInstance", Value::Object(Some(cam)));
    x.set(mesh, "AnimTickArray", Value::array(vec![Value::Object(Some(seq))]));

    // Non-None InterpGroupInst.Group refuses cleanly before any write.
    let before = x.written(mesh);
    let n = not_yet(x.call(mesh, None));
    assert_eq!(
        (n.missing, n.what.as_ref(), n.record),
        (Missing::LayerAbsent("Matinee camera-track teardown"), CAMERA_INTERP_GROUP, RECORD_GAPS)
    );
    assert!(x.vm.native_shadows().is_empty(), "zero native shadows");
    assert!(!ow_core::notyet::is_partial_writes(&n.what));
    assert_eq!(x.written(mesh), before);
    assert_eq!(x.get(cam, "bFinished"), Value::Bool(false));

    // Clearing InterpGroupInst.Group allows StopCameraAnim to complete.
    x.set(igi, "Group", Value::Object(None));
    assert_eq!(x.call(mesh, None).unwrap(), Value::None);
    assert_eq!(x.get(cam, "bFinished"), Value::Bool(true));
    assert_eq!(x.get(cam, "bAutoReleaseWhenFinished"), Value::Bool(true));
    assert_eq!(x.get(cam, "MoveTrack"), Value::Object(None));
    assert_eq!(x.get(cam, "MoveInst"), Value::Object(None));
    assert_eq!(x.get(cam, "SourceAnimNode"), Value::Object(None));
    assert_eq!(x.get(seq, "ActiveCameraAnimInstance"), Value::Object(None));
    assert_eq!(len(&x.get(mesh, "AnimTickArray")), 0);
}

/// `REGISTRY_ENTRY` retired (section 6.2): Pass 1 transitions matching state `2 -> 3` and unlinks the first matching
/// `AnimNodeSlot` child (`Anim = None, bMirrorSkeleton = false, bIsAdditive = false`); Pass 2 transitions matching
/// state `3 -> 0`, resets sequence fields, and cleans `AnimGroups` entries referencing the node. Entries for another
/// component are left untouched.
#[test]
fn registry_entry_two_pass_unlinks_slot_and_resets_sequence() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let other_mesh = x.obj("Engine.SkeletalMeshComponent");

    let tree = x.obj("Engine.AnimTree");
    let slot = x.obj("Engine.AnimNodeSlot");
    let seq = x.obj("Engine.AnimNodeSequence");
    let other_seq = x.obj("Engine.AnimNodeSequence");
    let dummy = x.obj("Engine.Actor");

    let name_id = x.vm.space.names.intern("RunAnim");
    x.set(seq, "SkelComponent", Value::Object(Some(mesh)));
    x.set(seq, "ParentNodes", Value::array(vec![Value::Object(Some(slot))]));
    x.set(seq, "AnimSeqName", Value::Name(name_id));
    x.set(seq, "AnimSeq", Value::Object(Some(dummy)));
    x.set(seq, "MetaDataSkelControlList", Value::array(vec![Value::Object(Some(dummy))]));
    x.set(seq, "bPlaying", Value::Bool(true));
    x.set(seq, "bRelevant", Value::Bool(true));
    x.set(seq, "bJustBecameRelevant", Value::Bool(true));
    x.set(seq, "bTickDuringPausedAnims", Value::Bool(true));
    x.set(seq, "bDisableCaching", Value::Bool(true));
    x.set(seq, "CurrentTime", Value::Float(1.5));
    x.set(seq, "PreviousTime", Value::Float(1.0));
    x.set(seq, "NodeTotalWeight", Value::Float(0.75));
    x.set(seq, "ActiveCameraAnimInstance", Value::Object(Some(dummy)));

    x.set(other_seq, "SkelComponent", Value::Object(Some(other_mesh)));
    x.set(other_seq, "bPlaying", Value::Bool(true));

    let ch_ty = x.anim.anim_blend_child;
    let c0 = x.make_struct(
        ch_ty,
        vec![
            ("Anim", Value::Object(Some(seq))),
            ("bMirrorSkeleton", Value::Bool(true)),
            ("bIsAdditive", Value::Bool(true)),
        ],
    );
    let c1 = x.make_struct(
        ch_ty,
        vec![
            ("Anim", Value::Object(Some(seq))),
            ("bMirrorSkeleton", Value::Bool(true)),
            ("bIsAdditive", Value::Bool(true)),
        ],
    );
    x.set(slot, "Children", Value::array(vec![c0, c1]));

    let grp_ty = x.anim.anim_group;
    let grp = x.make_struct(
        grp_ty,
        vec![
            ("SynchMaster", Value::Object(Some(seq))),
            ("NotifyMaster", Value::Object(Some(seq))),
            ("SynchPctPosition", Value::Float(0.5)),
        ],
    );
    x.set(tree, "AnimGroups", Value::array(vec![grp]));
    x.set(mesh, "Animations", Value::Object(Some(tree)));

    let registry = x.vm.service::<ComponentRegistry>().unwrap();
    registry.borrow_mut().entries.push(PooledSequenceEntry { node: other_seq, state: 2 });
    registry.borrow_mut().entries.push(PooledSequenceEntry { node: seq, state: 2 });

    assert_eq!(x.call(mesh, None).unwrap(), Value::None);

    // Registry state: other untouched (2), ours transitioned 2 -> 3 -> 0.
    let entries = registry.borrow().entries.clone();
    assert_eq!(entries[0], PooledSequenceEntry { node: other_seq, state: 2 });
    assert_eq!(entries[1], PooledSequenceEntry { node: seq, state: 0 });
    assert_eq!(x.get(other_seq, "bPlaying"), Value::Bool(true));

    // Only the FIRST matching slot child was cleared.
    let ch = x.get(slot, "Children");
    let elems = ch.elements().unwrap();
    assert_eq!(&struct_fields(&elems[0])[..3], &[Value::Object(None), Value::Bool(false), Value::Bool(false)]);
    assert_eq!(&struct_fields(&elems[1])[..3], &[Value::Object(Some(seq)), Value::Bool(true), Value::Bool(true)]);

    // Sequence reset fields.
    assert_eq!(x.get(seq, "AnimSeqName"), Value::Name(NameId::NONE));
    assert_eq!(x.get(seq, "AnimSeq"), Value::Object(None));
    assert_eq!(x.get(seq, "SkelComponent"), Value::Object(None));
    assert_eq!(len(&x.get(seq, "ParentNodes")), 0);
    assert_eq!(len(&x.get(seq, "MetaDataSkelControlList")), 0);
    assert_eq!(x.get(seq, "bPlaying"), Value::Bool(false));
    assert_eq!(x.get(seq, "bRelevant"), Value::Bool(false));
    assert_eq!(x.get(seq, "bJustBecameRelevant"), Value::Bool(false));
    assert_eq!(x.get(seq, "bTickDuringPausedAnims"), Value::Bool(false));
    assert_eq!(x.get(seq, "bDisableCaching"), Value::Bool(false));
    assert_eq!(x.get(seq, "CurrentTime"), Value::Float(0.0));
    assert_eq!(x.get(seq, "PreviousTime"), Value::Float(0.0));
    assert_eq!(x.get(seq, "NodeTotalWeight"), Value::Float(0.0));
    assert_eq!(x.get(seq, "ActiveCameraAnimInstance"), Value::Object(None));

    // AnimGroups cleaned on the previous tree.
    let ag = x.get(tree, "AnimGroups");
    assert_eq!(struct_fields(&ag.elements().unwrap()[0]), &[Value::Object(None), Value::Object(None), Value::Float(0.0)]);
}

/// `WITH_TEMPLATE` retired (section 6.4): fresh template instantiation duplicates nodes and skel controls, remaps
/// internal links, truncates `AnimNodeSlot.Children[1..]` when `bRebuildAnimTickArray` is set, rebuilds `ParentNodes`,
/// populates `AnimTickArray` and `SkelControlTickArray`, clears `bForceNonThreadedSkelUpdate`, dispatches
/// `Owner.PostInitAnimTree` BEFORE `bAnimTreeInitialised = true`, and finally dispatches `Owner.AnimTreeUpdated`.
#[test]
fn with_template_duplicates_initializes_and_runs_events_in_order() {
    use ow_world::world::skeletal::{ReferenceSkeleton, SkeletalMeshes, SkeletonBone, SkeletonSource};

    struct ToySkeleton;
    impl SkeletonSource for ToySkeleton {
        fn skeleton(&self, _package: &str, _path: &str, _leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
            Ok(Some(ReferenceSkeleton {
                bones: vec![
                    SkeletonBone { name: "RootBone".to_string(), parent: None, bind: None },
                    SkeletonBone { name: "ChildBone".to_string(), parent: Some(0), bind: None },
                ],
            }))
        }
    }

    let mut x = fx(ParityMode::Off, true);
    x.vm.add_service(SkeletalMeshes::new(Box::new(ToySkeleton))).unwrap();
    let mesh = x.dirty_mesh();
    let owner = x.obj("Engine.ToyOwner");
    let skel_mesh_cls = x.vm.space.classes.by_path("Engine.SkeletalMesh").unwrap();
    let skel_mesh = x
        .vm
        .space
        .alloc(skel_mesh_cls, "ToyMesh", None, Origin::Export { package: 0, index: 1 })
        .unwrap();
    x.set(mesh, "Owner", Value::Object(Some(owner)));
    x.set(mesh, "SkeletalMesh", Value::Object(Some(skel_mesh)));

    // Build a template AnimTree -> AnimNodeSlot (2 children) -> AnimNodeSequence + SkelControlBase.
    let tmpl = x.obj("Engine.AnimTree");
    let tmpl_slot = x.obj("Engine.AnimNodeSlot");
    let tmpl_seq0 = x.obj("Engine.AnimNodeSequence");
    let tmpl_seq1 = x.obj("Engine.AnimNodeSequence");
    let tmpl_ctrl = x.obj("Engine.SkelControlBase");
    let ch_ty = x.anim.anim_blend_child;
    let sc_ty = x.anim.skel_control_list_head;
    let sc0 = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(tmpl_seq0)))]);
    let sc1 = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(tmpl_seq1)))]);
    x.set(tmpl_slot, "Children", Value::array(vec![sc0, sc1]));
    let root_ch = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(tmpl_slot)))]);
    x.set(tmpl, "Children", Value::array(vec![root_ch]));
    x.set(tmpl, "bRebuildAnimTickArray", Value::Bool(true));
    let root_bone = x.vm.space.names.intern("RootBone");
    let head = x.make_struct(
        sc_ty,
        vec![("ControlHead", Value::Object(Some(tmpl_ctrl))), ("BoneName", Value::Name(root_bone))],
    );
    x.set(tmpl, "SkelControlLists", Value::array(vec![head]));

    assert_eq!(x.call(mesh, Some(tmpl)).unwrap(), Value::None);

    // Component fields.
    assert_eq!(x.get(mesh, "AnimTreeTemplate"), Value::Object(Some(tmpl)));
    assert_eq!(x.get(mesh, "bForceNonThreadedSkelUpdate"), Value::Bool(false));
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(true));
    assert_eq!(x.get(mesh, "InitTag"), Value::Int(1));
    assert_eq!(x.get(mesh, "AnimTickRelevancyArray"), Value::array(vec![Value::Int(0); 3]));
    assert_eq!(x.get(mesh, "AnimTickWeightsArray"), Value::array(vec![Value::Float(0.0); 3]));
    assert_eq!(x.get(mesh, "SkelControlIndex"), Value::array(vec![Value::Byte(0), Value::Byte(255)]));
    let inst_tree = match x.get(mesh, "Animations") {
        Value::Object(Some(t)) => t,
        other => panic!("expected instanced AnimTree, got {other:?}"),
    };
    assert_ne!(inst_tree, tmpl, "fresh copy duplicated, not template itself");
    assert_eq!(x.get(inst_tree, "bRebuildAnimTickArray"), Value::Bool(false));
    assert_eq!(x.get(inst_tree, "bParentNodeArrayBuilt"), Value::Bool(true));

    // Slot child list was truncated to 1 because bRebuildAnimTickArray was true; child link was remapped!
    let inst_slot = match struct_fields(&x.get(inst_tree, "Children").elements().unwrap()[0])[0] {
        Value::Object(Some(s)) => s,
        ref other => panic!("expected instanced slot, got {other:?}"),
    };
    assert_ne!(inst_slot, tmpl_slot);
    let slot_children = x.get(inst_slot, "Children");
    assert_eq!(slot_children.elements().unwrap().len(), 1, "Children[1..] truncated");
    let inst_seq0 = match struct_fields(&slot_children.elements().unwrap()[0])[0] {
        Value::Object(Some(s)) => s,
        ref other => panic!("expected instanced seq0, got {other:?}"),
    };
    assert_ne!(inst_seq0, tmpl_seq0);
    // Per-node InitAnim ran on inst_seq0 (Kind::D resets AnimLinkupIndex to -1).
    assert_eq!(x.get(inst_seq0, "AnimLinkupIndex"), Value::Int(-1));

    // ParentNodes rebuilt on inst_slot and inst_seq0.
    assert_eq!(x.get(inst_slot, "ParentNodes"), Value::array(vec![Value::Object(Some(inst_tree))]));
    assert_eq!(x.get(inst_seq0, "ParentNodes"), Value::array(vec![Value::Object(Some(inst_slot))]));
    assert_eq!(x.get(inst_seq0, "SkelComponent"), Value::Object(Some(mesh)));

    // AnimTickArray has ONLY the 3 reachable nodes after Children[1..] truncation (inst_tree, inst_slot, inst_seq0);
    // SkelControlTickArray has the duplicated control.
    assert_eq!(len(&x.get(mesh, "AnimTickArray")), 3);
    let ctrl_arr = x.get(mesh, "SkelControlTickArray");
    assert_eq!(ctrl_arr.elements().unwrap().len(), 1);
    assert_ne!(ctrl_arr.elements().unwrap()[0], Value::Object(Some(tmpl_ctrl)));

    // Event order: PostInitAnimTree runs while bAnimTreeInitialised == false, then AnimTreeUpdated while true!
    assert_eq!(
        x.seen.borrow().events,
        vec![("PostInitAnimTree", false), ("AnimTreeUpdated", true)]
    );
}

/// `AnimTreePool` reuse (section 6.4): when `bEnablePooling` is true and a pooled tree matches `NewTemplate` and
/// structure, the pooled tree is popped and reused rather than allocating a fresh copy.
#[test]
fn with_template_reuses_pooled_anim_tree() {
    let mut x = fx(ParityMode::Off, true);
    add_empty_anim_tree_pool(&mut x.vm).unwrap();
    let mesh = x.dirty_mesh();

    let tmpl = x.obj("Engine.AnimTree");
    let tmpl_seq = x.obj("Engine.AnimNodeSequence");
    let ch_ty = x.anim.anim_blend_child;
    let tch = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(tmpl_seq)))]);
    x.set(tmpl, "Children", Value::array(vec![tch]));
    x.set(tmpl, "bEnablePooling", Value::Bool(true));

    let pooled_tree = x.obj("Engine.AnimTree");
    let pooled_seq = x.obj("Engine.AnimNodeSequence");
    let pch = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(pooled_seq)))]);
    x.set(pooled_tree, "Children", Value::array(vec![pch]));
    x.set(pooled_tree, "AnimTreeTemplate", Value::Object(Some(tmpl)));

    x.vm.service::<AnimTreePool>().unwrap().borrow_mut().trees.push(pooled_tree);

    assert_eq!(x.call(mesh, Some(tmpl)).unwrap(), Value::None);
    assert_eq!(x.get(mesh, "Animations"), Value::Object(Some(pooled_tree)), "pooled tree reused");
    assert!(x.vm.service::<AnimTreePool>().unwrap().borrow().trees.is_empty(), "popped from pool");
    let child_ref = struct_fields(&x.get(pooled_tree, "Children").elements().unwrap()[0])[0].clone();
    assert_eq!(child_ref, Value::Object(Some(pooled_seq)), "internal link remapped to pooled sequence");
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(true));
}

/// The slice's case (the ruling): an empty registry, `Owner` None, `Animations` set to a current `AnimTree` (`CURRENT_TREE`
/// retired). Every write in the note's order, `bForceNonThreadedSkelUpdate` cleared, the map left as it is, and no event.
#[test]
fn with_an_empty_registry_and_no_owner_it_clears_the_tree_and_sends_nothing() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let cur_tree = x.obj("Engine.AnimTree");
    x.set(mesh, "Animations", Value::Object(Some(cur_tree)));
    assert_eq!(x.call(mesh, None).unwrap(), Value::None);
    assert_eq!(x.get(mesh, "AnimTreeTemplate"), Value::Object(None));
    assert_eq!(x.get(mesh, "Animations"), Value::Object(None));
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(false));
    assert_eq!(x.get(mesh, "bForceNonThreadedSkelUpdate"), Value::Bool(false));
    for name in LISTS {
        assert_eq!(len(&x.get(mesh, name)), 0, "{name}");
    }
    assert_eq!(x.get(mesh, MORPH_MAP), Value::None, "a native map has no script value; no write");
    assert!(x.seen.borrow().calls.is_empty());
}

/// With `Owner` set, `AnimTreeUpdated(component)` runs as script on the owner, after the writes.
#[test]
fn with_an_owner_the_event_runs_on_it() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let owner = x.obj("Engine.ToyOwner");
    x.set(mesh, "Owner", Value::Object(Some(owner)));
    assert_eq!(x.call(mesh, None).unwrap(), Value::None);
    assert_eq!(x.seen.borrow().calls, vec![(Some(owner), Value::Object(Some(mesh)))]);
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(false));
}

/// A `NotYet` after the first write (from the owner's event) is terminal: marked once, its kind and record kept, the
/// writes not rolled back. An owner class without the event is a data error refused write-free in preflight.
#[test]
fn a_not_yet_after_the_writes_is_marked_and_keeps_its_kind() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let owner = x.obj("Engine.ToyOwner");
    x.set(mesh, "Owner", Value::Object(Some(owner)));
    x.seen.borrow_mut().refuse = true;
    let n = not_yet(x.call(mesh, None));
    assert_eq!((n.missing, n.record), (Missing::NotRead, "toy"));
    assert_eq!(n.what.as_ref(), "stopped after partial writes: an invented owner refusal");
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(false), "kept");

    let mesh = x.dirty_mesh();
    let plain = x.obj("Engine.Actor");
    let before = x.vm.space.heap.committed_writes();
    let orig_tpl = x.get(mesh, "AnimTreeTemplate");
    x.set(mesh, "Owner", Value::Object(Some(plain)));
    let before_call = x.vm.space.heap.committed_writes();
    match x.call(mesh, None) {
        Err(VmError::Script { message, .. }) => assert_eq!(message, NO_EVENT),
        other => panic!("expected a data error, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before_call, "missing AnimTreeUpdated must refuse write-free");
    assert_eq!(x.get(mesh, "AnimTreeTemplate"), orig_tpl, "AnimTreeTemplate untouched");
    let _ = before;
}

/// A component class without the declarations is a data error before any write.
#[test]
fn a_component_without_the_fields_is_a_data_error() {
    let mut x = fx(ParityMode::Off, true);
    let bare = x.obj("Engine.ActorComponent");
    match set_anim_tree_template(&mut x.vm, bare, None) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("AnimTreeTemplate"), "{message}"),
        other => panic!("expected a data error, got {other:?}"),
    }
}

/// Reference binds nothing: the stub policy answers.
#[test]
fn reference_binds_nothing() {
    let mut x = fx(ParityMode::Reference, true);
    let mesh = x.obj("Engine.SkeletalMeshComponent");
    assert!(matches!(x.call(mesh, None), Err(VmError::UnboundNative(_))));
}

/// Regression: an uncallable `AnimTreeUpdated` or `PostInitAnimTree` on `Owner` (e.g. unbound native) must fail in
/// `Vm::check_call` preflight BEFORE `ClearAnimTree` or `install_template` mutates any component fields.
#[test]
fn uncallable_owner_events_refuse_write_free_via_check_call() {
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;

    let mut x = fx(ParityMode::Off, true);
    let actor_cls = x.vm.space.classes.by_path("Engine.Actor").unwrap();
    let comp_cls = x.vm.space.classes.by_path("Engine.SkeletalMeshComponent").unwrap();
    let bad_owner_cls = x
        .vm
        .space
        .classes
        .define("Engine.UncallableAnimOwner", Some(actor_cls), vec![])
        .unwrap();

    // 1. Unbound native AnimTreeUpdated -> refuses before ClearAnimTree clears AnimTreeTemplate/Animations.
    let p_comp = PropertyDecl::new(x.vm.space.names.intern("SkelComp"), PropKind::Object { class: comp_cls });
    let upd_decl = FunctionDecl::native(
        ow_core::ObjectPath::parse("Engine.UncallableAnimOwner.AnimTreeUpdated").unwrap(),
        "UncallableAnimOwner.AnimTreeUpdated(SkeletalMeshComponent)",
    )
    .with_owner(bad_owner_cls)
    .with_params(vec![p_comp.clone()]);
    let upd_fn = x.vm.declare_function(upd_decl).unwrap();
    x.vm.declare_method(bad_owner_cls, "AnimTreeUpdated", None, upd_fn).unwrap();

    let bad_owner = x.obj("Engine.UncallableAnimOwner");
    let mesh = x.dirty_mesh();
    x.set(mesh, "Owner", Value::Object(Some(bad_owner)));
    let before_writes = x.vm.space.heap.committed_writes();
    let err = x.call(mesh, None).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "expected check_call refusal on AnimTreeUpdated, got {err:?}");
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes, "zero writes on AnimTreeUpdated check_call refusal");
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(true));

    // 2. Unbound native PostInitAnimTree (with valid AnimTreeUpdated) -> refuses before installing template or clearing.
    let post_owner_cls = x
        .vm
        .space
        .classes
        .define("Engine.UncallablePostInitOwner", Some(actor_cls), vec![])
        .unwrap();
    let post_decl = FunctionDecl::native(
        ow_core::ObjectPath::parse("Engine.UncallablePostInitOwner.PostInitAnimTree").unwrap(),
        "UncallablePostInitOwner.PostInitAnimTree(SkeletalMeshComponent)",
    )
    .with_owner(post_owner_cls)
    .with_params(vec![p_comp]);
    let post_fn = x.vm.declare_function(post_decl).unwrap();
    x.vm.declare_method(post_owner_cls, "PostInitAnimTree", None, post_fn).unwrap();

    let post_owner = x.obj("Engine.UncallablePostInitOwner");
    let mesh2 = x.dirty_mesh();
    let tmpl = x.obj("Engine.AnimTree");
    x.set(mesh2, "Owner", Value::Object(Some(post_owner)));
    let before_writes = x.vm.space.heap.committed_writes();
    let err2 = x.call(mesh2, Some(tmpl)).unwrap_err();
    assert!(matches!(err2, VmError::NotYet(_)), "expected check_call refusal on PostInitAnimTree, got {err2:?}");
    assert_eq!(x.vm.space.heap.committed_writes(), before_writes, "zero writes on PostInitAnimTree check_call refusal");
    assert_eq!(x.get(mesh2, "bAnimTreeInitialised"), Value::Bool(true));
}

#[test]
fn missing_post_init_event_and_malformed_parent_nodes_refuse_write_free() {
    use ow_object::layout::{PropKind, PropertyDecl};
    use ow_vm::api::FunctionDecl;

    let mut x = fx(ParityMode::Off, true);
    let actor_cls = x.vm.find_class("Engine.Actor").unwrap();
    let comp_cls = x.vm.find_class("Engine.SkeletalMeshComponent").unwrap();

    // 1. Owner declaring AnimTreeUpdated but missing PostInitAnimTree must fail write-free when NewTemplate != None.
    let only_upd_cls = x
        .vm
        .space
        .classes
        .define("Engine.OnlyUpdatedOwner", Some(actor_cls), vec![])
        .unwrap();
    let p_comp = PropertyDecl::new(x.vm.space.names.intern("SkelComp"), PropKind::Object { class: comp_cls });
    let upd_decl = FunctionDecl::native(
        ow_core::ObjectPath::parse("Engine.OnlyUpdatedOwner.AnimTreeUpdated").unwrap(),
        "OnlyUpdatedOwner.AnimTreeUpdated(SkeletalMeshComponent)",
    )
    .with_owner(only_upd_cls)
    .with_params(vec![p_comp]);
    let upd_fn = x.vm.declare_function(upd_decl).unwrap();
    x.vm.declare_method(only_upd_cls, "AnimTreeUpdated", None, upd_fn).unwrap();
    x.vm.register_native_for(upd_fn, Rc::new(|_| Ok(Value::None))).unwrap();

    let only_upd_owner = x.obj("Engine.OnlyUpdatedOwner");
    let tmpl = x.obj("Engine.AnimTree");
    let mesh = x.dirty_mesh();
    x.set(mesh, "Owner", Value::Object(Some(only_upd_owner)));
    let before = x.vm.space.heap.committed_writes();
    match x.call(mesh, Some(tmpl)) {
        Err(VmError::Script { message, .. }) => assert_eq!(message, NO_POST_INIT_EVENT),
        other => panic!("expected NO_POST_INIT_EVENT write-free, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "missing PostInitAnimTree must refuse write-free");
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(true));

    // 2. Malformed non-object ParentNodes entry in a state-2 pooled AnimNodeSequence must fail write-free.
    let mesh2 = x.dirty_mesh();
    let seq = x.obj("Engine.AnimNodeSequence");
    x.set(seq, "SkelComponent", Value::Object(Some(mesh2)));
    let seq_cls = x.vm.space.heap.get(seq).unwrap().class;
    let p_parents = x.vm.space.prop(seq_cls, "ParentNodes").unwrap();
    *x.vm.space.slot_mut(seq, ow_object::ids::PropAddr::scalar(p_parents)).unwrap() =
        Value::array(vec![Value::Int(42)]);
    x.vm.service::<ComponentRegistry>()
        .unwrap()
        .borrow_mut()
        .entries
        .push(PooledSequenceEntry { node: seq, state: 2 });
    let before2 = x.vm.space.heap.committed_writes();
    match x.call(mesh2, None) {
        Err(VmError::Script { .. }) => {}
        other => panic!("expected VmError::Script on malformed ParentNodes entry, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before2, "malformed ParentNodes must refuse write-free");
}

/// Hardening:
/// 1. A slotless non-`AnimTree` `NewTemplate` fails with `VmError::Script` (class check precedes residency).
/// 2. Pass 2 `AnimGroups` cleanup leaves `SynchPctPosition` untouched on groups whose masters do not match the freed node.
#[test]
fn non_anim_tree_template_checks_class_first_and_unmatched_anim_group_keeps_pct() {
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let bad_tmpl = x.obj("Engine.AnimNodeSequence");
    x.vm.space.heap.get_mut(bad_tmpl).unwrap().slots.clear();
    let before = x.vm.space.heap.committed_writes();
    match x.call(mesh, Some(bad_tmpl)) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("is not an Engine.AnimTree"), "{message}"),
        other => panic!("expected VmError::Script for slotless non-AnimTree template, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // Unmatched AnimGroup keeps SynchPctPosition untouched while matched group is zeroed.
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let tree = x.obj("Engine.AnimTree");
    let seq = x.obj("Engine.AnimNodeSequence");
    let other_seq = x.obj("Engine.AnimNodeSequence");
    x.set(seq, "SkelComponent", Value::Object(Some(mesh)));
    let grp_ty = x.anim.anim_group;
    let matched_grp = x.make_struct(
        grp_ty,
        vec![
            ("SynchMaster", Value::Object(Some(seq))),
            ("NotifyMaster", Value::Object(None)),
            ("SynchPctPosition", Value::Float(0.75)),
        ],
    );
    let other_grp = x.make_struct(
        grp_ty,
        vec![
            ("SynchMaster", Value::Object(Some(other_seq))),
            ("NotifyMaster", Value::Object(Some(other_seq))),
            ("SynchPctPosition", Value::Float(0.25)),
        ],
    );
    x.set(tree, "AnimGroups", Value::array(vec![matched_grp, other_grp]));
    x.set(mesh, "Animations", Value::Object(Some(tree)));
    x.vm.service::<ComponentRegistry>()
        .unwrap()
        .borrow_mut()
        .entries
        .push(PooledSequenceEntry { node: seq, state: 3 });
    x.call(mesh, None).unwrap();
    let groups = x.get(tree, "AnimGroups");
    let elems = groups.elements().unwrap();
    assert_eq!(struct_fields(&elems[0])[0], Value::Object(None));
    assert_eq!(struct_fields(&elems[0])[2], Value::Float(0.0), "matched group pct zeroed");
    assert_eq!(struct_fields(&elems[1])[0], Value::Object(Some(other_seq)));
    assert_eq!(struct_fields(&elems[1])[2], Value::Float(0.25), "unmatched group pct preserved");
}

#[test]
fn off_skipped_inventory_anim_tree_and_slot_properties_refuse_write_free() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    let dir = std::env::temp_dir().join(format!("ow-inventory-anim-skipped-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut d = Declarations::new(&["Object", "Int", "Bool", "Byte"]);
        let object = d.cls("Object", 0);
        let role_enum = d.enum_(object, "ENetRole", &["ROLE_None", "ROLE_SimulatedProxy", "ROLE_AutonomousProxy", "ROLE_Authority"]);
        let inv = d.cls("Inventory", object);
        d.prop("Object", inv, "Inventory", inv);
        d.prop("Bool", inv, "bReadied", 0);
        d.prop("Byte", inv, "Role", role_enum);
        let mgr = d.cls("InventoryManager", object);
        d.prop("Object", mgr, "InventoryChain", inv);

        // Manager CDO with skipped InventoryChain (IntProperty vs ObjectProperty) + inherited child + clean override.
        let mut bad_mgr = 0i32.to_le_bytes().to_vec();
        bad_mgr.extend_from_slice(&d.p.tag("InventoryChain", "IntProperty", &1i32.to_le_bytes()));
        bad_mgr.extend_from_slice(&d.none);
        let bad_mgr_id = d.p.add_export(mgr, "Default__InventoryManager", bad_mgr);

        let mut inh_mgr = 0i32.to_le_bytes().to_vec();
        inh_mgr.extend_from_slice(&d.none);
        let mut inh_mgr_exp = Export::new(mgr, "Mgr_Inherited", inh_mgr);
        inh_mgr_exp.archetype = bad_mgr_id;
        d.p.add_export_with(inh_mgr_exp);

        let mut clean_mgr = 0i32.to_le_bytes().to_vec();
        clean_mgr.extend_from_slice(&d.p.tag("InventoryChain", "ObjectProperty", &0i32.to_le_bytes()));
        clean_mgr.extend_from_slice(&d.none);
        let mut clean_mgr_exp = Export::new(mgr, "Mgr_CleanOverride", clean_mgr);
        clean_mgr_exp.archetype = bad_mgr_id;
        d.p.add_export_with(clean_mgr_exp);

        // Inventory CDO with skipped Role (IntProperty vs ByteProperty) + inherited child.
        let mut bad_inv = 0i32.to_le_bytes().to_vec();
        bad_inv.extend_from_slice(&d.p.tag("Role", "IntProperty", &3i32.to_le_bytes()));
        bad_inv.extend_from_slice(&d.none);
        let bad_inv_id = d.p.add_export(inv, "Default__Inventory", bad_inv);

        let mut inh_inv = 0i32.to_le_bytes().to_vec();
        inh_inv.extend_from_slice(&d.none);
        let mut inh_inv_exp = Export::new(inv, "Inv_Inherited", inh_inv);
        inh_inv_exp.archetype = bad_inv_id;
        d.p.add_export_with(inh_inv_exp);

        d.p.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    let mgr_cdo = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Default__InventoryManager").unwrap())
        .unwrap()
        .unwrap();
    let mgr_inh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Mgr_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let mgr_clean = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Mgr_CleanOverride").unwrap())
        .unwrap()
        .unwrap();
    let inv_inh = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.Inv_Inherited").unwrap())
        .unwrap()
        .unwrap();

    let err_cdo = crate::manager::inventory_actors::inventory_actors(&vm, mgr_cdo, None, false).unwrap_err();
    assert!(matches!(&err_cdo, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_cdo:?}");
    let err_inh = crate::manager::inventory_actors::inventory_actors(&vm, mgr_inh, None, false).unwrap_err();
    assert!(matches!(&err_inh, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_inh:?}");
    assert!(crate::manager::inventory_actors::inventory_actors(&vm, mgr_clean, None, false).unwrap().is_empty());

    let err_role = crate::equip::slots::is_authority(&vm, inv_inh, "test").unwrap_err();
    assert!(matches!(&err_role, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_role:?}");
    let err_read = crate::equip::read(&vm, inv_inh, "Role").unwrap_err();
    assert!(matches!(&err_read, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_read:?}");

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression (Sol r1, spec section 6.6): an unsupported `AnimNode` subclass override in the template refuses with
/// narrow `NotPorted` BEFORE `bAnimTreeInitialised = true` and without dispatching `PostInitAnimTree` or
/// `AnimTreeUpdated`.
#[test]
fn install_template_refuses_unsupported_anim_node_subclass_before_marking_initialised() {
    let mut x = fx(ParityMode::Off, true);
    let anim_node = x.vm.space.classes.by_path("Engine.AnimNode").unwrap();
    x.vm.space.classes.define("Test.CustomAnimNode", Some(anim_node), vec![]).unwrap();

    let mesh = x.dirty_mesh();
    let owner = x.obj("Engine.ToyOwner");
    x.set(mesh, "Owner", Value::Object(Some(owner)));

    let tmpl = x.obj("Engine.AnimTree");
    let custom = x.obj("Test.CustomAnimNode");
    let ch_ty = x.anim.anim_blend_child;
    let ch = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(custom)))]);
    x.set(tmpl, "Children", Value::array(vec![ch]));

    let n = not_yet(x.call(mesh, Some(tmpl)));
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(ow_core::notyet::is_partial_writes(&n.what), "post-teardown refusal must be marked: {}", n.what);
    assert!(n.what.contains("Test.CustomAnimNode"), "{}", n.what);
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(false), "must not mark initialized on refusal");
    assert!(x.seen.borrow().events.is_empty(), "owner events must not run after InitAnim refusal");
}

/// Regression (Sol r1, spec section 6.6): non-empty `RootMorphNodes` and non-empty `component.MorphSets` both refuse
/// with `NotPorted` BEFORE `bAnimTreeInitialised = true`, and stale control/relevancy arrays are cleared when
/// installing a valid template without a mesh.
#[test]
fn install_template_refuses_morphs_and_clears_stale_control_and_relevancy_arrays() {
    // 1. Non-empty RootMorphNodes refuses with NotPorted before bAnimTreeInitialised = true.
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let owner = x.obj("Engine.ToyOwner");
    x.set(mesh, "Owner", Value::Object(Some(owner)));
    let tmpl = x.obj("Engine.AnimTree");
    let morph = x.obj("Engine.Actor");
    x.set(tmpl, "RootMorphNodes", Value::array(vec![Value::Object(Some(morph))]));
    let n = not_yet(x.call(mesh, Some(tmpl)));
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(n.what.contains(MORPH_NODE_INIT), "{}", n.what);
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(false));
    assert!(x.seen.borrow().events.is_empty());

    // 2. Non-empty component.MorphSets refuses with NotPorted before bAnimTreeInitialised = true.
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    let owner = x.obj("Engine.ToyOwner");
    let mset = x.obj("Engine.Actor");
    x.set(mesh, "Owner", Value::Object(Some(owner)));
    x.set(mesh, "MorphSets", Value::array(vec![Value::Object(Some(mset))]));
    let tmpl = x.obj("Engine.AnimTree");
    let n = not_yet(x.call(mesh, Some(tmpl)));
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(n.what.contains("MorphSets"), "{}", n.what);
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(false));
    assert!(x.seen.borrow().events.is_empty());

    // 3. Stale SkelControlIndex / PostPhysSkelControlIndex / relevancy / weights are cleared & resized on install,
    //    and per-node InitAnim resets AnimNodeSequence.AnimLinkupIndex to -1.
    let mut x = fx(ParityMode::Off, true);
    let mesh = x.dirty_mesh();
    x.set(mesh, "SkelControlIndex", Value::array(vec![Value::Byte(3), Value::Byte(4)]));
    x.set(mesh, "PostPhysSkelControlIndex", Value::array(vec![Value::Byte(1)]));
    x.set(mesh, "AnimTickRelevancyArray", Value::array(vec![Value::Int(9); 5]));
    x.set(mesh, "AnimTickWeightsArray", Value::array(vec![Value::Float(1.0); 5]));
    let tmpl = x.obj("Engine.AnimTree");
    let seq = x.obj("Engine.AnimNodeSequence");
    x.set(seq, "AnimLinkupIndex", Value::Int(7));
    x.set(seq, "bRelevant", Value::Bool(true));
    let ch_ty = x.anim.anim_blend_child;
    let ch = x.make_struct(ch_ty, vec![("Anim", Value::Object(Some(seq)))]);
    x.set(tmpl, "Children", Value::array(vec![ch]));

    assert_eq!(x.call(mesh, Some(tmpl)).unwrap(), Value::None);
    assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(true));
    assert_eq!(x.get(mesh, "InitTag"), Value::Int(1));
    assert_eq!(x.get(mesh, "AnimTickRelevancyArray"), Value::array(vec![Value::Int(0); 2]));
    assert_eq!(x.get(mesh, "AnimTickWeightsArray"), Value::array(vec![Value::Float(0.0); 2]));
    assert_eq!(x.get(mesh, "SkelControlIndex"), Value::array(vec![]));
    assert_eq!(x.get(mesh, "PostPhysSkelControlIndex"), Value::array(vec![]));
    assert_eq!(x.get(mesh, "SkelControlTickArray"), Value::array(vec![]));
    let inst_tree = match x.get(mesh, "Animations") {
        Value::Object(Some(t)) => t,
        other => panic!("expected instanced AnimTree, got {other:?}"),
    };
    let inst_seq = match struct_fields(&x.get(inst_tree, "Children").elements().unwrap()[0])[0] {
        Value::Object(Some(s)) => s,
        ref other => panic!("expected instanced seq, got {other:?}"),
    };
    assert_eq!(x.get(inst_seq, "AnimLinkupIndex"), Value::Int(-1));
    assert_eq!(x.get(inst_seq, "bRelevant"), Value::Bool(false));
}

/// Sol r2 blocking fix (`anim_tree.rs` + `control_arrays.rs`):
/// 1. A cyclic `NextControl` chain (`ctrl_a -> ctrl_b -> ctrl_a`) whose `BoneName` exists on the mesh and has
///    `bPostPhysicsController = false` refuses cleanly during preflight (both through `SetAnimTreeTemplate` and
///    directly through `control_arrays::plan`) with 0 writes and without hanging in an infinite loop.
/// 2. Two separate `SkelControlLists` entries (`RootBone` and `ChildBone`) sharing an acyclic tail `shared_tail`
///    succeed cleanly and list each unique control once.
#[test]
fn sol_r2_cyclic_skel_control_chain_refuses_without_hanging_and_shared_acyclic_tail_succeeds() {
    use ow_world::world::skeletal::{ReferenceSkeleton, SkeletalMeshes, SkeletonBone, SkeletonSource};

    struct TwoBoneSkeleton;
    impl SkeletonSource for TwoBoneSkeleton {
        fn skeleton(&self, _package: &str, _path: &str, _leaf: &str) -> Result<Option<ReferenceSkeleton>, String> {
            Ok(Some(ReferenceSkeleton {
                bones: vec![
                    SkeletonBone { name: "RootBone".to_string(), parent: None, bind: None },
                    SkeletonBone { name: "ChildBone".to_string(), parent: Some(0), bind: None },
                ],
            }))
        }
    }

    // 1. Cyclic NextControl chain on an existing mesh bone with no post-physics controller refuses cleanly.
    {
        let mut x = fx(ParityMode::Off, true);
        x.vm.add_service(SkeletalMeshes::new(Box::new(TwoBoneSkeleton))).unwrap();
        let mesh = x.dirty_mesh();
        let skel_mesh_cls = x.vm.space.classes.by_path("Engine.SkeletalMesh").unwrap();
        let skel_mesh = x
            .vm
            .space
            .alloc(skel_mesh_cls, "CyclicMesh", None, Origin::Export { package: 0, index: 1 })
            .unwrap();
        x.set(mesh, "SkeletalMesh", Value::Object(Some(skel_mesh)));

        let tmpl = x.obj("Engine.AnimTree");
        let ctrl_a = x.obj("Engine.SkelControlBase");
        let ctrl_b = x.obj("Engine.SkelControlBase");
        x.set(ctrl_a, "bPostPhysicsController", Value::Bool(false));
        x.set(ctrl_b, "bPostPhysicsController", Value::Bool(false));
        x.set(ctrl_a, "NextControl", Value::Object(Some(ctrl_b)));
        x.set(ctrl_b, "NextControl", Value::Object(Some(ctrl_a)));

        let root_bone = x.vm.space.names.intern("RootBone");
        let head = x.make_struct(
            x.anim.skel_control_list_head,
            vec![("ControlHead", Value::Object(Some(ctrl_a))), ("BoneName", Value::Name(root_bone))],
        );
        x.set(tmpl, "SkelControlLists", Value::array(vec![head]));

        let writes_before = x.vm.space.heap.committed_writes();
        let err = x.call(mesh, Some(tmpl)).unwrap_err();
        assert!(
            matches!(&err, VmError::Script { message, .. } if message.contains("loops back on itself")),
            "SetAnimTreeTemplate must reject cyclic NextControl chain cleanly, got {err:?}"
        );
        assert_eq!(x.vm.space.heap.committed_writes(), writes_before, "cyclic rejection must be write-free");

        // Direct `control_arrays::plan` call also rejects the cycle defensively without hanging.
        let plan_err = ow_world::world::control_arrays::plan(&x.vm, mesh, tmpl, 0, 1).unwrap_err();
        assert!(
            matches!(&plan_err, VmError::Script { message, .. } if message.contains("loops back on itself")),
            "control_arrays::plan must reject cyclic NextControl chain defensively, got {plan_err:?}"
        );
    }

    // 2. Two separate SkelControlLists entries sharing an acyclic tail succeed cleanly.
    {
        let mut x = fx(ParityMode::Off, true);
        x.vm.add_service(SkeletalMeshes::new(Box::new(TwoBoneSkeleton))).unwrap();
        let mesh = x.dirty_mesh();
        let skel_mesh_cls = x.vm.space.classes.by_path("Engine.SkeletalMesh").unwrap();
        let skel_mesh = x
            .vm
            .space
            .alloc(skel_mesh_cls, "SharedTailMesh", None, Origin::Export { package: 0, index: 1 })
            .unwrap();
        x.set(mesh, "SkeletalMesh", Value::Object(Some(skel_mesh)));

        let tmpl = x.obj("Engine.AnimTree");
        let head_a = x.obj("Engine.SkelControlBase");
        let head_b = x.obj("Engine.SkelControlBase");
        let shared_tail = x.obj("Engine.SkelControlBase");
        x.set(head_a, "NextControl", Value::Object(Some(shared_tail)));
        x.set(head_b, "NextControl", Value::Object(Some(shared_tail)));

        let root_bone = x.vm.space.names.intern("RootBone");
        let child_bone = x.vm.space.names.intern("ChildBone");
        let list0 = x.make_struct(
            x.anim.skel_control_list_head,
            vec![("ControlHead", Value::Object(Some(head_a))), ("BoneName", Value::Name(root_bone))],
        );
        let list1 = x.make_struct(
            x.anim.skel_control_list_head,
            vec![("ControlHead", Value::Object(Some(head_b))), ("BoneName", Value::Name(child_bone))],
        );
        x.set(tmpl, "SkelControlLists", Value::array(vec![list0, list1]));

        assert_eq!(x.call(mesh, Some(tmpl)).unwrap(), Value::None);
        assert_eq!(x.get(mesh, "bAnimTreeInitialised"), Value::Bool(true));
        assert_eq!(x.get(mesh, "SkelControlIndex"), Value::array(vec![Value::Byte(0), Value::Byte(1)]));
        assert_eq!(
            len(&x.get(mesh, "SkelControlTickArray")),
            3,
            "shared acyclic tail must be deduplicated into 3 unique tick entries"
        );
    }
}
