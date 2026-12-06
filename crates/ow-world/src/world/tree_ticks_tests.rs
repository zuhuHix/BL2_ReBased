//! `UpdateAnimations`' per-node step in Off (NATIVE_UPDATEANIMATIONS_TREE_TICKS.md section 6, tests 1 to 11) on
//! invented packages (AGENTS.md rule 9): `Core` (`Object`); `Engine` (the anim-node classes the tests name on their
//! exact paths, a component with the fields the step reads, `SkeletalMesh`, `AnimSet`, `AnimSequence`, a toy unknown
//! node class, a tree class whose `NodeInitTag` is a bool, lazy exports behind a holder, and the native
//! `UpdateAnimations`); `WillowGame` (the feather blend, a malformed `WillowAnimNodeSequence` and the additive node).
//! Every value is invented; every call goes through the VM. AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{NameId, ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::testkit::ints;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{FunctionSpec, ScriptToy};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;
use crate::world::bone_transform::{UPDATE_ANIMATIONS, register};

static NEXT: AtomicU32 = AtomicU32::new(0);
const IMPORTS: [&str; 11] = [
    "Class",
    "Function",
    "ScriptStruct",
    "ObjectProperty",
    "ArrayProperty",
    "StructProperty",
    "NameProperty",
    "IntProperty",
    "FloatProperty",
    "BoolProperty",
    "ByteProperty",
];
const NATIVE: u32 = 0x400 | 0x20000;
const UPDATE: &str = "Engine.SkeletalMeshComponent.UpdateAnimations";
const COMPONENT: &str = "Engine.SkeletalMeshComponent";

fn core() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    t.class("Object", 0);
    t.build()
}

fn engine() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    let node = t.class("AnimNode", object);
    t.prop("Int", node, "NodeInitTag", 0, 0);
    t.prop("Object", node, "SkelComponent", 0, object);
    t.prop("Byte", node, "CachedNumDesiredBones", 0, 0);
    let blend = t.class("AnimNodeBlendBase", node);
    t.class("AnimNodeBlendList", blend);
    t.class("AnimTree", blend);
    let sequence = t.class("AnimNodeSequence", node);
    t.prop("Name", sequence, "AnimSeqName", 0, 0);
    t.prop("Object", sequence, "AnimSeq", 0, object);
    t.prop("Int", sequence, "AnimLinkupIndex", 0, 0);
    t.prop("Bool", sequence, "bIsIssuingNotifies", 0, 0);
    t.prop("Bool", sequence, "bReverseAnimSeqSearchOrder", 0, 0);
    let blend_base = t.class("AnimNodeSequenceBlendBase", sequence);
    let anim_info = toy_struct(&mut t, blend_base, "AnimInfo", None);
    t.prop("Name", anim_info, "AnimSeqName", 0, 0);
    t.prop("Object", anim_info, "AnimSeq", 0, object);
    t.prop("Int", anim_info, "AnimLinkupIndex", 0, 0);
    let blend_info = toy_struct(&mut t, blend_base, "AnimBlendInfo", None);
    t.prop("Name", blend_info, "AnimName", 0, 0);
    t.prop("Struct", blend_info, "AnimInfo", 0, anim_info);
    t.prop("Float", blend_info, "Weight", 0, 0);
    toy_array_of(&mut t, blend_base, "Anims", "Struct", blend_info);
    t.class("AnimNodeSequenceBlendByAim", blend_base);
    t.class("ToyUnknownNode", node);
    t.class("ToyNonAnimNode", object);
    let bad_tree = t.class("ToyBoolTagTree", object);
    t.prop("Bool", bad_tree, "NodeInitTag", 0, 0);
    t.class("SkeletalMesh", object);
    let component = t.class("SkeletalMeshComponent", object);
    t.prop("Object", component, "Animations", 0, object);
    toy_array_of(&mut t, component, "AnimTickArray", "Object", object);
    t.prop("Int", component, "InitTag", 0, 0);
    t.prop("Object", component, "SkeletalMesh", 0, object);
    toy_array_of(&mut t, component, "AnimSets", "Object", object);
    let spec = FunctionSpec::new(NATIVE, "UpdateAnimations");
    t.function(component, "UpdateAnimations", &[], None, &[], &spec, |_| None);
    let set = t.class("AnimSet", object);
    toy_array_of(&mut t, set, "Sequences", "Object", object);
    let meta_base = t.class("AnimMetaData", object);
    let meta_skel = t.class("AnimMetaData_SkelControl", meta_base);
    toy_array_of(&mut t, meta_skel, "SkelControlNameList", "Name", 0);
    t.class("AnimMetaData_SkelControlKeyFrame", meta_skel);
    let anim = t.class("AnimSequence", object);
    t.prop("Name", anim, "SequenceName", 0, 0);
    toy_array_of(&mut t, anim, "MetaData", "Object", meta_base);
    // Lazy exports behind a holder: a sequence node (a tick entry) and an anim set.
    let holder = t.class("ToyHolder", object);
    t.prop("Object", holder, "Node", 0, object);
    t.prop("Object", holder, "Set", 0, object);
    let mut empty = ints(&[0]);
    empty.extend_from_slice(&t.none);
    let lazy_node = t.p.add_export(sequence, "Seq_Lazy", empty.clone());
    let lazy_set = t.p.add_export(set, "Set_Lazy", empty);
    let mut h = ints(&[0]);
    h.extend(t.p.object_tag("Node", lazy_node));
    h.extend(t.p.object_tag("Set", lazy_set));
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolderObject", h);
    t.build()
}

fn willow() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&IMPORTS);
    let core = t.p.add_import("Core", "Package", 0, "Core");
    let object = t.p.add_import("Core", "Class", core, "Object");
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let node = t.p.add_import("Core", "Class", engine, "AnimNode");
    let blend = t.p.add_import("Core", "Class", engine, "AnimNodeBlendBase");
    let sequence = t.p.add_import("Core", "Class", engine, "AnimNodeSequence");
    t.class("WillowAnimNodeFeatherBlend", blend);
    // A plain-family class with AnimSeqName declared as an int (test 10).
    let bad = t.class("WillowAnimNodeSequence", node);
    t.prop("Int", bad, "AnimSeqName", 0, 0);
    let additive = t.class("WillowAnimNodeSequenceAdditiveBlend", sequence);
    t.prop("Bool", additive, "bAutoGenerateAdditiveSeqName", 0, 0);
    t.prop("Name", additive, "AddAnimSeqName", 0, 0);
    t.prop("Object", additive, "AddAnimSeq", 0, object);
    t.prop("Int", additive, "AddAnimLinkupIndex", 0, 0);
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

fn fx_in(mode: ParityMode) -> Fx {
    let dir = std::env::temp_dir().join(format!("ow-world-ticks-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let (c, e, w) = (core(), engine(), willow());
    let files: Vec<(&str, &[u8])> = vec![("Core.upk", &c), ("Engine.upk", &e), ("WillowGame.upk", &w)];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    for class in [
        "Engine.AnimNode",
        "Engine.AnimNodeBlendList",
        "Engine.AnimTree",
        "Engine.AnimNodeSequence",
        "Engine.AnimNodeSequenceBlendBase",
        "Engine.AnimNodeSequenceBlendByAim",
        "Engine.ToyUnknownNode",
        "Engine.ToyNonAnimNode",
        "Engine.ToyBoolTagTree",
        "Engine.SkeletalMesh",
        COMPONENT,
        "Engine.AnimSet",
        "Engine.AnimMetaData",
        "Engine.AnimMetaData_SkelControl",
        "Engine.AnimMetaData_SkelControlKeyFrame",
        "Engine.AnimSequence",
        "WillowGame.WillowAnimNodeFeatherBlend",
        "WillowGame.WillowAnimNodeSequence",
        "WillowGame.WillowAnimNodeSequenceAdditiveBlend",
    ] {
        vm.find_class(class).unwrap();
    }
    register(&mut vm).unwrap();
    Fx { vm, dir }
}

fn fx() -> Fx {
    fx_in(ParityMode::Off)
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

    fn name(&mut self, text: &str) -> Value {
        Value::Name(self.vm.space.names.intern(text))
    }

    fn list(items: &[ObjRef]) -> Value {
        Value::array(items.iter().map(|o| Value::Object(Some(*o))).collect())
    }

    /// A component whose tree root (`NodeInitTag` 7) ticks `nodes`.
    fn component(&mut self, nodes: &[ObjRef]) -> ObjRef {
        let root = self.obj("Engine.AnimTree");
        self.set(root, "NodeInitTag", Value::Int(7));
        let c = self.obj(COMPONENT);
        self.set(c, "Animations", Value::Object(Some(root)));
        self.set(c, "AnimTickArray", Self::list(nodes));
        c
    }

    /// A sequence node of `class` named `name`, `AnimLinkupIndex` 5 and `CachedNumDesiredBones` 9.
    fn sequence(&mut self, class: &str, name: &str) -> ObjRef {
        let n = self.obj(class);
        let name = self.name(name);
        self.set(n, "AnimSeqName", name);
        self.set(n, "AnimLinkupIndex", Value::Int(5));
        self.set(n, "CachedNumDesiredBones", Value::Byte(9));
        n
    }

    /// An additive node named `name`, its auto-name flag `auto` and its `AddAnimSeqName` `add` (None for `None`).
    fn additive(&mut self, auto: bool, add: Option<&str>) -> ObjRef {
        let n = self.sequence("WillowGame.WillowAnimNodeSequenceAdditiveBlend", "ToyIdle");
        self.set(n, "bAutoGenerateAdditiveSeqName", Value::Bool(auto));
        let add = match add {
            Some(text) => self.name(text),
            None => Value::Name(NameId::NONE),
        };
        self.set(n, "AddAnimSeqName", add);
        self.set(n, "AddAnimLinkupIndex", Value::Int(4));
        n
    }

    /// An anim set holding sequences named `names`.
    fn anim_set(&mut self, names: &[&str]) -> ObjRef {
        let set = self.obj("Engine.AnimSet");
        let mut sequences = Vec::new();
        for text in names {
            let s = self.obj("Engine.AnimSequence");
            let name = self.name(text);
            self.set(s, "SequenceName", name);
            sequences.push(s);
        }
        self.set(set, "Sequences", Self::list(&sequences));
        set
    }

    /// Gives `node` the component `c` as its `SkelComponent`, with a mesh and the anim sets `sets`.
    fn link(&mut self, node: ObjRef, c: ObjRef, sets: &[ObjRef]) {
        let mesh = self.obj("Engine.SkeletalMesh");
        self.set(c, "SkeletalMesh", Value::Object(Some(mesh)));
        self.set(c, "AnimSets", Self::list(sets));
        self.set(node, "SkelComponent", Value::Object(Some(c)));
    }

    fn update(&mut self, c: ObjRef) -> Result<Value, VmError> {
        let f = self.vm.find_function(UPDATE).unwrap();
        Ok(self.vm.call(f, Some(c), vec![])?.ret)
    }

    fn holder(&mut self, field: &str) -> ObjRef {
        let path = ObjectPath::parse("Engine.ToyHolderObject").unwrap();
        let holder = self.vm.defs.find(&mut self.vm.space, &path).unwrap().unwrap();
        match self.get(holder, field) {
            Value::Object(Some(o)) => {
                assert!(self.vm.defs.is_unloaded(&self.vm.space, o));
                o
            }
            other => panic!("{other:?}"),
        }
    }

    /// #518's counters, the class-code loads and the name table.
    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads(), vm.space.names.len())
    }

    fn text(&self, v: &Value) -> String {
        match v {
            Value::Name(n) => self.vm.space.names.text(*n).into_owned(),
            other => panic!("{other:?}"),
        }
    }
}

/// A `NotPorted` with `what`, nothing moved.
fn refused(x: &mut Fx, c: ObjRef, what: &str) {
    let before = x.marks();
    match x.update(c) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "{n}");
            assert!(n.what == what || (what == NOT_LOADED && n.what.starts_with(NOT_LOADED)), "{n}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(x.marks(), before, "nothing written, drawn, loaded or interned: {what}");
    assert_eq!(x.get(c, "InitTag"), Value::Int(0), "the tag included");
}

fn script(r: Result<Value, VmError>) -> String {
    match r {
        Err(VmError::Script { message, .. }) => message,
        other => panic!("{other:?}"),
    }
}

/// Test 1: no tree, nothing; an empty tick list, only the tag.
#[test]
fn no_tree_is_nothing_and_an_empty_tick_list_only_the_tag() {
    let mut x = fx();
    let c = x.obj(COMPONENT);
    let before = x.marks();
    assert_eq!(x.update(c).unwrap(), Value::None);
    assert_eq!(x.marks(), before);
    let c = x.component(&[]);
    let before = x.marks();
    x.update(c).unwrap();
    assert_eq!(x.get(c, "InitTag"), Value::Int(8), "NodeInitTag + 1");
    assert_eq!(x.marks().0, before.0 + 1, "one write");
}

/// Test 2: empty-step classes, only the tag.
#[test]
fn empty_step_classes_write_only_the_tag() {
    let mut x = fx();
    let a = x.obj("Engine.AnimNodeBlendList");
    let b = x.obj("WillowGame.WillowAnimNodeFeatherBlend");
    x.set(a, "CachedNumDesiredBones", Value::Byte(3));
    let c = x.component(&[a, b]);
    let before = x.marks();
    x.update(c).unwrap();
    assert_eq!(x.get(c, "InitTag"), Value::Int(8));
    assert_eq!(x.marks().0, before.0 + 1, "one write");
    assert_eq!(x.get(a, "CachedNumDesiredBones"), Value::Byte(3));
}

/// Test 3: a plain sequence node with no sequence: its name kept, no sequence, link-up -1, no desired bones.
#[test]
fn a_plain_sequence_node_drops_its_sequence_and_keeps_its_name() {
    let mut x = fx();
    let n = x.sequence("Engine.AnimNodeSequence", "ToyRun");
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.text(&x.get(n, "AnimSeqName")), "ToyRun");
    assert_eq!(x.get(n, "AnimSeq"), Value::Object(None));
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(-1));
    assert_eq!(x.get(n, "CachedNumDesiredBones"), Value::Byte(0));
}

/// Test 4: issuing notifies under a name: no reset (a set sequence stays, the link-up too), the bones 0; issuing with
/// the name None: the reset of test 3.
#[test]
fn issuing_notifies_skips_the_reset_only_under_a_name() {
    let mut x = fx();
    let n = x.sequence("Engine.AnimNodeSequence", "ToyRun");
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    let anim = x.obj("Engine.AnimSequence");
    x.set(n, "AnimSeq", Value::Object(Some(anim)));
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AnimSeq"), Value::Object(Some(anim)));
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(5));
    assert_eq!(x.get(n, "CachedNumDesiredBones"), Value::Byte(0));
    assert_eq!(x.text(&x.get(n, "AnimSeqName")), "ToyRun");
    let m = x.sequence("Engine.AnimNodeSequence", "None");
    x.set(m, "bIsIssuingNotifies", Value::Bool(true));
    let c = x.component(&[m]);
    x.update(c).unwrap();
    assert_eq!(x.get(m, "AnimLinkupIndex"), Value::Int(-1), "from 5 to -1");
    assert_eq!(x.get(m, "AnimSeq"), Value::Object(None));
    assert_eq!(x.get(m, "CachedNumDesiredBones"), Value::Byte(0));
}

/// §2.3: a set sequence with empty `MetaData`, base `AnimMetaData`, or `AnimMetaData_SkelControl` with no
/// `SkelComponent` / empty control list resets cleanly; active `AnimMetaData_SkelControl` / `KeyFrame` refuses
/// `NotPorted(SEQUENCE_CHANGES)` write-free.
#[test]
fn a_set_sequence_is_the_meta_data_refusal() {
    // 1. Empty MetaData -> reset runs cleanly.
    let mut x = fx();
    let n = x.sequence("Engine.AnimNodeSequence", "ToyRun");
    let anim = x.obj("Engine.AnimSequence");
    x.set(n, "AnimSeq", Value::Object(Some(anim)));
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AnimSeq"), Value::Object(None));
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(-1));
    assert_eq!(x.text(&x.get(n, "AnimSeqName")), "ToyRun");

    // 2. Base AnimMetaData and inactive AnimMetaData_SkelControl (no SkelComponent or only None names) -> no-op.
    let mut x = fx();
    let n = x.sequence("Engine.AnimNodeSequence", "ToyRun");
    let anim = x.obj("Engine.AnimSequence");
    let base_meta = x.obj("Engine.AnimMetaData");
    let skel_meta = x.obj("Engine.AnimMetaData_SkelControl");
    let ctrl_name = x.name("Ctrl_Spine");
    x.set(skel_meta, "SkelControlNameList", Value::array(vec![ctrl_name.clone()]));
    x.set(anim, "MetaData", Fx::list(&[base_meta, skel_meta]));
    x.set(n, "AnimSeq", Value::Object(Some(anim)));
    // node.SkelComponent is None -> no-op!
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AnimSeq"), Value::Object(None));

    // 3. Inactive AnimMetaData_SkelControl with SkelComponent != None and only None names -> no-op.
    let mut x = fx();
    let n = x.sequence("Engine.AnimNodeSequence", "ToyRun");
    let anim = x.obj("Engine.AnimSequence");
    let skel_meta = x.obj("Engine.AnimMetaData_SkelControl");
    x.set(skel_meta, "SkelControlNameList", Value::array(vec![Value::Name(NameId::NONE)]));
    x.set(anim, "MetaData", Fx::list(&[skel_meta]));
    x.set(n, "AnimSeq", Value::Object(Some(anim)));
    let c = x.component(&[n]);
    x.set(n, "SkelComponent", Value::Object(Some(c)));
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AnimSeq"), Value::Object(None));

    // 4. Active AnimMetaData_SkelControl / KeyFrame with SkelComponent != None and non-None name -> NotPorted;
    //    when notify guard holds (bIsIssuingNotifies && AnimSeqName != None), metadata is NOT inspected!
    for meta_cls in ["Engine.AnimMetaData_SkelControl", "Engine.AnimMetaData_SkelControlKeyFrame"] {
        let mut x = fx();
        let n = x.sequence("Engine.AnimNodeSequence", "ToyRun");
        let anim = x.obj("Engine.AnimSequence");
        let meta = x.obj(meta_cls);
        let ctrl_name = x.name("Ctrl_Spine");
        x.set(meta, "SkelControlNameList", Value::array(vec![ctrl_name]));
        x.set(anim, "MetaData", Fx::list(&[meta]));
        x.set(n, "AnimSeq", Value::Object(Some(anim)));
        let c = x.component(&[n]);
        x.set(n, "SkelComponent", Value::Object(Some(c)));
        refused(&mut x, c, SEQUENCE_CHANGES);

        // With notify guard active, metadata is bypassed and AnimSeq stays set.
        x.set(n, "bIsIssuingNotifies", Value::Bool(true));
        x.update(c).unwrap();
        assert_eq!(x.get(n, "AnimSeq"), Value::Object(Some(anim)));
        assert_eq!(x.get(c, "InitTag"), Value::Int(8));
    }
}

/// Test 6: the additive override with no `SkelComponent`: flag clear keeps its name and interns nothing; flag set
/// writes `Add_None`, interned once, at the write.
#[test]
fn the_additive_override_re_sets_its_sequence() {
    let mut x = fx();
    let n = x.additive(false, Some("ToyAdd"));
    let c = x.component(&[n]);
    let before = x.marks();
    x.update(c).unwrap();
    assert_eq!(x.marks().4, before.4, "nothing interned");
    assert_eq!(x.text(&x.get(n, "AddAnimSeqName")), "ToyAdd");
    assert_eq!(x.get(n, "AddAnimSeq"), Value::Object(None));
    assert_eq!(x.get(n, "AddAnimLinkupIndex"), Value::Int(-1));
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(-1), "the plain step first");
    assert_eq!(x.text(&x.get(n, "AnimSeqName")), "ToyIdle");
    let m = x.additive(true, Some("ToyAdd"));
    let c = x.component(&[m]);
    assert!(x.vm.space.names.find(AUTO_NAME).is_none(), "the fixture's table lacks it");
    let before = x.marks();
    x.update(c).unwrap();
    assert_eq!(x.marks().4, before.4 + 1, "interned once");
    assert_eq!(x.text(&x.get(m, "AddAnimSeqName")), AUTO_NAME);
    assert_eq!(x.get(m, "AddAnimSeq"), Value::Object(None));
    assert_eq!(x.get(m, "AddAnimLinkupIndex"), Value::Int(-1));
}

/// Test 7: the lookup, last set first (first set first with `bReverseAnimSeqSearchOrder`); a match is the link-up
/// `NotRead`, no match is None; `AddAnimSeqName` None looks nothing up; a lazy set is otherwise the not-loaded
/// `NotRead`.
#[test]
fn the_lookup_and_its_refusals() {
    // The search order (review of #751, LOW 2): the match in the slot searched first and a lazy set in the slot
    // searched second. The order the node asks for meets the match first (the link-up); the other order meets the lazy
    // set first (the not-loaded refusal). Both layouts, both flags, for a flag-clear node and an auto-name node.
    for (auto, add, looked) in [(false, Some("ToyAdd"), "ToyAdd"), (true, None, AUTO_NAME)] {
        // `match_last`: the match in the second slot (searched first by default), else in the first slot.
        for match_last in [true, false] {
            for reverse in [false, true] {
                let mut x = fx();
                let n = x.additive(auto, add);
                x.set(n, "bReverseAnimSeqSearchOrder", Value::Bool(reverse));
                let c = x.component(&[n]);
                let found = x.anim_set(&["ToyMore", looked]);
                let lazy = x.holder("Set");
                let sets = if match_last { [lazy, found] } else { [found, lazy] };
                x.link(n, c, &sets);
                // Default: last to first; with the flag: first to last.
                let match_first = match_last != reverse;
                refused(&mut x, c, if match_first { LINKUP } else { NOT_LOADED });
                assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "the lazy set is never loaded");
            }
        }
    }
    // No match anywhere: None.
    let mut x = fx();
    let n = x.additive(false, Some("ToyAdd"));
    let c = x.component(&[n]);
    let set = x.anim_set(&["ToyOther"]);
    x.link(n, c, &[set]);
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AddAnimSeq"), Value::Object(None));
    // AddAnimSeqName None, flag clear: no lookup, so a lazy set is not read.
    let mut x = fx();
    let n = x.additive(false, None);
    let c = x.component(&[n]);
    let lazy = x.holder("Set");
    x.link(n, c, &[lazy]);
    x.update(c).unwrap();
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "not read");
    // A name to look up: the lazy set is the not-loaded refusal.
    let mut x = fx();
    let n = x.additive(false, Some("ToyAdd"));
    let c = x.component(&[n]);
    let lazy = x.holder("Set");
    x.link(n, c, &[lazy]);
    refused(&mut x, c, NOT_LOADED);
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "still unloaded");
    // The refusal names the role and the handle's path.
    match x.update(c) {
        Err(VmError::NotYet(n)) => assert_eq!(&*n.what, not_loaded("the anim set", "Engine.Set_Lazy")),
        other => panic!("{other:?}"),
    }
}

/// §2.2: any `Engine.AnimNode` subclass outside the sequence family (including `ToyUnknownNode`) is an empty no-op;
/// a non-`AnimNode` tick-list entry (`ToyNonAnimNode`) refuses with `NotPorted`.
#[test]
fn an_unknown_node_class_is_not_read() {
    let mut x = fx();
    let n = x.obj("Engine.ToyUnknownNode");
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(c, "InitTag"), Value::Int(8));

    let mut x = fx();
    let bad = x.obj("Engine.ToyNonAnimNode");
    let c = x.component(&[bad]);
    refused(&mut x, c, &per_node_step("Engine.ToyNonAnimNode"));
}

/// Test 9: a lazy tick-list entry: the not-loaded `NotRead`.
#[test]
fn a_lazy_tick_entry_is_not_read() {
    let mut x = fx();
    let lazy = x.holder("Node");
    let c = x.component(&[lazy]);
    refused(&mut x, c, TICK_NODE_NOT_LOADED);
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy));
}

/// Test 10: `AnimSeqName` not a name, and `NodeInitTag` not an int: script errors, nothing written.
#[test]
fn malformed_declarations_are_script_errors() {
    let mut x = fx();
    let n = x.obj("WillowGame.WillowAnimNodeSequence");
    let c = x.component(&[n]);
    let before = x.marks();
    assert!(script(x.update(c)).contains("AnimSeqName is not declared as Name"));
    assert_eq!(x.marks(), before);
    let root = x.obj("Engine.ToyBoolTagTree");
    let c = x.obj(COMPONENT);
    x.set(c, "Animations", Value::Object(Some(root)));
    let before = x.marks();
    assert!(script(x.update(c)).contains("NodeInitTag is not declared as Int"));
    assert_eq!(x.marks(), before);
}

/// Test 11: Reference binds nothing, so the step never runs there.
#[test]
fn reference_is_unchanged() {
    let x = fx_in(ParityMode::Reference);
    assert!(!x.vm.has_native(UPDATE_ANIMATIONS));
}

/// §2.1: the auto-name flag while the notify guard holds (`bIsIssuingNotifies` && `AnimSeqName != None`) formats
/// `"Add_" + kept_name` (not `"Add_None"`), writes it to `AddAnimSeqName`, and looks it up in `AnimSets`.
#[test]
fn the_additive_override_under_the_guard() {
    // Auto-name flag set under the guard: writes "Add_ToyIdle" (from kept AnimSeqName), preserves AnimLinkupIndex.
    let mut x = fx();
    let n = x.additive(true, None);
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(5), "no reset under the guard");
    assert_eq!(x.text(&x.get(n, "AnimSeqName")), "ToyIdle");
    assert_eq!(x.text(&x.get(n, "AddAnimSeqName")), "Add_ToyIdle", "auto-name built from kept AnimSeqName");
    assert_eq!(x.get(n, "AddAnimSeq"), Value::Object(None));
    assert_eq!(x.get(n, "AddAnimLinkupIndex"), Value::Int(-1));
    // And when AnimSets contains "Add_ToyIdle", lookup matches -> NotPorted(LINKUP).
    let mut x = fx();
    let n = x.additive(true, None);
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    let c = x.component(&[n]);
    let set = x.anim_set(&["Add_ToyIdle"]);
    x.link(n, c, &[set]);
    refused(&mut x, c, LINKUP);
    // Flag clear, under the guard, no SkelComponent: the re-set, no reset of the plain step.
    let mut x = fx();
    let n = x.additive(false, Some("ToyAdd"));
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(5), "no reset under the guard");
    assert_eq!(x.text(&x.get(n, "AnimSeqName")), "ToyIdle");
    assert_eq!(x.get(n, "CachedNumDesiredBones"), Value::Byte(0));
    assert_eq!(x.text(&x.get(n, "AddAnimSeqName")), "ToyAdd");
    assert_eq!(x.get(n, "AddAnimSeq"), Value::Object(None));
    assert_eq!(x.get(n, "AddAnimLinkupIndex"), Value::Int(-1), "the re-set runs");
    // The same with a set holding its name: the lookup runs, so the link-up refusal.
    let mut x = fx();
    let n = x.additive(false, Some("ToyAdd"));
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    let c = x.component(&[n]);
    let set = x.anim_set(&["ToyAdd"]);
    x.link(n, c, &[set]);
    refused(&mut x, c, LINKUP);
}

/// §2.2: `AnimNodeSequenceBlendBase` and `AnimNodeSequenceBlendByAim` run the sequence reset plus clearing each
/// `Anims[i].AnimInfo` (`AnimSeqName = None`, `AnimSeq = None`, `AnimLinkupIndex = -1`) while preserving `AnimName`.
#[test]
fn sequence_blend_base_and_blend_by_aim_clear_anims_info_preserving_name() {
    for cls in ["Engine.AnimNodeSequenceBlendBase", "Engine.AnimNodeSequenceBlendByAim"] {
        let mut x = fx();
        let n = x.sequence(cls, "BaseIdle");
        let seq = x.obj("Engine.AnimSequence");
        let blend_ty = x
            .vm
            .space
            .classes
            .struct_by_path("Engine.AnimNodeSequenceBlendBase.AnimBlendInfo")
            .unwrap();
        let info_ty = x
            .vm
            .space
            .classes
            .struct_by_path("Engine.AnimNodeSequenceBlendBase.AnimInfo")
            .unwrap();
        let mut info = x.vm.space.classes.struct_defaults(info_ty).unwrap();
        let aim_seq_name = x.name("Aim_Up");
        {
            let il = x.vm.space.classes.struct_layout(info_ty).unwrap();
            let idx = |name: &str| il.field(x.vm.space.names.find(name).unwrap()).unwrap().0 as usize;
            let f = &mut info.struct_mut().unwrap().fields;
            f[idx("AnimSeqName")] = aim_seq_name;
            f[idx("AnimSeq")] = Value::Object(Some(seq));
            f[idx("AnimLinkupIndex")] = Value::Int(4);
        }
        let mut blend = x.vm.space.classes.struct_defaults(blend_ty).unwrap();
        let kept_anim_name = x.name("AimSlot0");
        {
            let bl = x.vm.space.classes.struct_layout(blend_ty).unwrap();
            let idx = |name: &str| bl.field(x.vm.space.names.find(name).unwrap()).unwrap().0 as usize;
            let f = &mut blend.struct_mut().unwrap().fields;
            f[idx("AnimName")] = kept_anim_name.clone();
            f[idx("AnimInfo")] = info;
            f[idx("Weight")] = Value::Float(0.75);
        }
        x.set(n, "Anims", Value::array(vec![blend]));

        let c = x.component(&[n]);
        x.update(c).unwrap();
        assert_eq!(x.text(&x.get(n, "AnimSeqName")), "BaseIdle");
        assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(-1));
        assert_eq!(x.get(n, "CachedNumDesiredBones"), Value::Byte(0));
        let Value::Array(anims) = x.get(n, "Anims") else { panic!() };
        assert_eq!(anims.len(), 1);
        assert_eq!(ow_attr::eval::field(&x.vm.space, &anims[0], "AnimName").unwrap(), &kept_anim_name, "AnimName preserved");
        assert_eq!(ow_attr::eval::field(&x.vm.space, &anims[0], "Weight").unwrap(), &Value::Float(0.75), "Weight preserved");
        let cleared_info = ow_attr::eval::field(&x.vm.space, &anims[0], "AnimInfo").unwrap();
        assert_eq!(
            ow_attr::eval::field(&x.vm.space, cleared_info, "AnimSeqName").unwrap(),
            &Value::Name(NameId::NONE),
            "AnimInfo.AnimSeqName cleared"
        );
        assert_eq!(
            ow_attr::eval::field(&x.vm.space, cleared_info, "AnimSeq").unwrap(),
            &Value::Object(None),
            "AnimInfo.AnimSeq cleared"
        );
        assert_eq!(
            ow_attr::eval::field(&x.vm.space, cleared_info, "AnimLinkupIndex").unwrap(),
            &Value::Int(-1),
            "AnimInfo.AnimLinkupIndex reset to -1"
        );
    }
}

/// Review r1 of #758: this module keeps its own residency test. A tick node with some but not all of its slots is
/// resident here (only a node with no slots, a handle not loaded or a failed load is refused), so an empty-step node
/// of that shape gets its empty step and the tag is written, as before the shared helper.
#[test]
fn a_partly_slotted_tick_node_counts_as_resident() {
    let mut x = fx();
    let n = x.obj("Engine.AnimNodeBlendList");
    let len = x.vm.space.heap.get(n).unwrap().slots.len();
    assert!(len > 1, "the toy node has more than one slot");
    x.vm.space.heap.get_mut(n).unwrap().slots.truncate(len - 1);
    let c = x.component(&[n]);
    x.update(c).unwrap();
    assert_eq!(x.get(c, "InitTag"), Value::Int(8), "the tag, after the node's empty step");
}

#[test]
fn write_rejects_static_array_property_write_free() {
    use ow_object::layout::{PropKind, PropertyDecl};
    let mut x = fx();
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let mut decl = PropertyDecl::new(x.vm.space.names.intern("InitTag"), PropKind::Int);
    decl.array_dim = 2;
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Test.StaticInitTag", Some(obj_cls), vec![decl])
        .unwrap();
    let obj = x.vm.space.alloc(bad_cls, "BadTag", None, ow_object::heap::Origin::Runtime).unwrap();
    let before = x.vm.space.heap.committed_writes();
    match write(&mut x.vm, obj, "InitTag", Value::Int(9)) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("array_dim"), "{message}"),
        other => panic!("expected VmError::Script for static-array InitTag, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "static-array refusal must be write-free");
}

/// Pre-Sol hardening (PR #955): direct and inherited skipped-decode tags (`DefStore::is_skipped_or_inherited`) on
/// `NodeInitTag` refuse write-free with typed `NotRead` in `tree_ticks::plan` (while a clean child override succeeds).
#[test]
fn pre_sol_hardening_skipped_node_init_tag_refuses_not_read() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    static SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_tree_ticks_skip_{}_{}",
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
        let mut d = Declarations::new(&["Array", "Int", "Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let comp_cls = d.cls("SkeletalMeshComponent", obj_imp);
        d.prop("Object", comp_cls, "Animations", obj_imp);
        d.prop("Int", comp_cls, "InitTag", 0);
        d.array_of(comp_cls, "AnimTickArray", "Object", obj_imp);
        d.default_object(comp_cls, "SkeletalMeshComponent");
        let tree_cls = d.cls("AnimTree", obj_imp);
        d.prop("Int", tree_cls, "NodeInitTag", 0);
        d.default_object(tree_cls, "AnimTree");
        let none = d.none;

        let mut arch_body = 0i32.to_le_bytes().to_vec();
        // Type mismatch (`BoolProperty` tag for declared `IntProperty`) causes DefStore to skip NodeInitTag.
        arch_body.extend(d.p.bool_tag("NodeInitTag", true));
        arch_body.extend_from_slice(&none);
        let arch_idx = d.p.add_export(tree_cls, "ArchSkippedTree", arch_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(tree_cls, "ChildInheritedTree", inh_body);
        inh.archetype = arch_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend(d.p.int_tag("NodeInitTag", 11));
        clean_body.extend_from_slice(&none);
        let mut clean = Export::new(tree_cls, "ChildCleanTree", clean_body);
        clean.archetype = arch_idx;
        d.p.add_export_with(clean);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ArchSkippedTree").unwrap()).unwrap().unwrap();
    let inherited = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildInheritedTree").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ChildCleanTree").unwrap()).unwrap().unwrap();
    let comp_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let comp = vm.space.alloc(comp_cls, "Comp", None, ow_object::heap::Origin::Runtime).unwrap();
    let p_anim = vm.space.prop(comp_cls, "Animations").unwrap();

    for (label, tree) in [("direct skipped", direct), ("inherited skipped", inherited)] {
        vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(tree))).unwrap();
        let writes = vm.space.heap.committed_writes();
        match plan(&vm, comp) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("NodeInitTag"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), writes, "{label}: write-free");
    }
    vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(clean))).unwrap();
    let p = plan(&vm, comp).unwrap().unwrap();
    assert_eq!(p.tag, 11);

    let _ = std::fs::remove_dir_all(&dir);
}

/// `#952` §§2.1–2.3 & §4: decode-skipped `Anims`, `old_AnimSeq.MetaData`, `SkelControlNameList`, and additive
/// preflight `SkelComponent` (including under the notify guard!) each refuse write-free in `plan` with `NotRead`
/// before `commit` can write `InitTag`.
#[test]
fn decode_skipped_anims_metadata_skel_control_and_additive_skel_component_refuse_not_read_write_free() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::reflect::Declarations;

    static SKIP_GAPS_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_tree_ticks_gaps_skip_{}_{}",
        std::process::id(),
        SKIP_GAPS_N.fetch_add(1, Ordering::Relaxed)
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
        let mut d = Declarations::new(&["Array", "Bool", "Byte", "Int", "Name", "Object", "Struct"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");

        let mesh_cls = d.cls("SkeletalMesh", obj_imp);
        d.default_object(mesh_cls, "SkeletalMesh");
        let comp_cls = d.cls("SkeletalMeshComponent", obj_imp);
        d.prop("Object", comp_cls, "Animations", obj_imp);
        d.prop("Int", comp_cls, "InitTag", 0);
        d.array_of(comp_cls, "AnimTickArray", "Object", obj_imp);
        d.prop("Object", comp_cls, "SkeletalMesh", mesh_cls);
        d.array_of(comp_cls, "AnimSets", "Object", obj_imp);
        d.default_object(comp_cls, "SkeletalMeshComponent");

        let node_cls = d.cls("AnimNode", obj_imp);
        d.prop("Object", node_cls, "SkelComponent", comp_cls);
        d.default_object(node_cls, "AnimNode");

        let tree_cls = d.cls("AnimTree", node_cls);
        d.prop("Int", tree_cls, "NodeInitTag", 0);
        d.default_object(tree_cls, "AnimTree");

        let seq_cls = d.cls("AnimSequence", obj_imp);
        d.array_of(seq_cls, "MetaData", "Object", obj_imp);
        d.default_object(seq_cls, "AnimSequence");

        let meta_base = d.cls("AnimMetaData", obj_imp);
        d.default_object(meta_base, "AnimMetaData");
        let meta_sc = d.cls("AnimMetaData_SkelControl", meta_base);
        d.array_of(meta_sc, "SkelControlNameList", "Name", 0);
        d.default_object(meta_sc, "AnimMetaData_SkelControl");

        let anim_seq_node = d.cls("AnimNodeSequence", node_cls);
        d.prop("Name", anim_seq_node, "AnimSeqName", 0);
        d.prop("Object", anim_seq_node, "AnimSeq", seq_cls);
        d.prop("Int", anim_seq_node, "AnimLinkupIndex", 0);
        d.prop("Bool", anim_seq_node, "bIsIssuingNotifies", 0);
        d.prop("Byte", anim_seq_node, "CachedNumDesiredBones", 0);
        d.default_object(anim_seq_node, "AnimNodeSequence");

        let info_st = d.struct_("AnimInfo", None);
        d.prop("Name", info_st, "AnimSeqName", 0);
        d.prop("Object", info_st, "AnimSeq", seq_cls);
        d.prop("Int", info_st, "AnimLinkupIndex", 0);
        let blend_st = d.struct_("AnimBlendInfo", None);
        d.prop("Name", blend_st, "AnimName", 0);
        d.prop("Struct", blend_st, "AnimInfo", info_st);
        let blend_base = d.cls("AnimNodeSequenceBlendBase", anim_seq_node);
        d.array_of(blend_base, "Anims", "Struct", blend_st);
        d.default_object(blend_base, "AnimNodeSequenceBlendBase");

        let none = d.none;
        // 1. AnimNodeSequenceBlendBase with skipped Anims (BoolProperty tag on ArrayProperty).
        let mut b_body = 0i32.to_le_bytes().to_vec();
        b_body.extend(d.p.bool_tag("Anims", true));
        b_body.extend_from_slice(&none);
        d.p.add_export(blend_base, "BlendSkippedAnims", b_body);

        // 2. AnimSequence with skipped MetaData (BoolProperty tag on ArrayProperty).
        let mut s_body = 0i32.to_le_bytes().to_vec();
        s_body.extend(d.p.bool_tag("MetaData", true));
        s_body.extend_from_slice(&none);
        d.p.add_export(seq_cls, "SeqSkippedMetaData", s_body);

        // 3. AnimMetaData_SkelControl with skipped SkelControlNameList.
        let mut m_body = 0i32.to_le_bytes().to_vec();
        m_body.extend(d.p.bool_tag("SkelControlNameList", true));
        m_body.extend_from_slice(&none);
        d.p.add_export(meta_sc, "MetaSkippedControlList", m_body);

        // 4. Clean AnimTree with NodeInitTag = 7.
        let mut t_body = 0i32.to_le_bytes().to_vec();
        t_body.extend(d.p.int_tag("NodeInitTag", 7));
        t_body.extend_from_slice(&none);
        d.p.add_export(tree_cls, "CleanTree", t_body);

        d.build()
    };
    let willow_pkg = {
        let mut d = Declarations::new(&["Bool", "Int", "Name", "Object"]);
        let eng_imp = d.p.add_import("Core", "Package", 0, "Engine");
        let seq_node_imp = d.p.add_import("Core", "Class", eng_imp, "AnimNodeSequence");
        let seq_imp = d.p.add_import("Core", "Class", eng_imp, "AnimSequence");

        let add_cls = d.cls("WillowAnimNodeSequenceAdditiveBlend", seq_node_imp);
        d.prop("Bool", add_cls, "bAutoGenerateAdditiveSeqName", 0);
        d.prop("Name", add_cls, "AddAnimSeqName", 0);
        d.prop("Object", add_cls, "AddAnimSeq", seq_imp);
        d.prop("Int", add_cls, "AddAnimLinkupIndex", 0);
        d.prop("Bool", add_cls, "bReverseAnimSeqSearchOrder", 0);
        d.default_object(add_cls, "WillowAnimNodeSequenceAdditiveBlend");

        let none = d.none;
        // 5. WillowAnimNodeSequenceAdditiveBlend with skipped SkelComponent (under notify guard + auto-name!).
        let mut a_body = 0i32.to_le_bytes().to_vec();
        a_body.extend(d.p.bool_tag("SkelComponent", true));
        a_body.extend(d.p.bool_tag("bAutoGenerateAdditiveSeqName", true));
        a_body.extend(d.p.bool_tag("bIsIssuingNotifies", true));
        a_body.extend_from_slice(&none);
        d.p.add_export(add_cls, "AddSkippedSkelComp", a_body);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), willow_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let tree = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.CleanTree").unwrap()).unwrap().unwrap();
    let blend_skipped = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.BlendSkippedAnims").unwrap()).unwrap().unwrap();
    let seq_skipped_meta = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.SeqSkippedMetaData").unwrap()).unwrap().unwrap();
    let meta_skipped_list = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.MetaSkippedControlList").unwrap()).unwrap().unwrap();
    let add_skipped_comp = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("WillowGame.AddSkippedSkelComp").unwrap())
        .unwrap()
        .unwrap();

    // Give AddSkippedSkelComp a non-None AnimSeqName so the notify guard holds!
    let add_cls = vm.space.heap.get(add_skipped_comp).unwrap().class;
    let p_seq_name = vm.space.prop(add_cls, "AnimSeqName").unwrap();
    let kept = Value::Name(vm.space.names.intern("ToyIdle"));
    vm.space.write(add_skipped_comp, PropAddr::scalar(p_seq_name), kept).unwrap();

    let comp_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let p_anim = vm.space.prop(comp_cls, "Animations").unwrap();
    let p_ticks = vm.space.prop(comp_cls, "AnimTickArray").unwrap();
    let p_init = vm.space.prop(comp_cls, "InitTag").unwrap();

    let make_comp = |vm: &mut Vm, node: ObjRef| {
        let comp = vm.space.alloc(comp_cls, "Comp", None, ow_object::heap::Origin::Runtime).unwrap();
        vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(tree))).unwrap();
        vm.space.write(comp, PropAddr::scalar(p_ticks), Value::array(vec![Value::Object(Some(node))])).unwrap();
        comp
    };

    // Build two plain sequence nodes pointing to seq_skipped_meta and a sequence holding meta_skipped_list.
    let seq_node_cls = vm.find_class("Engine.AnimNodeSequence").unwrap();
    let p_anim_seq = vm.space.prop(seq_node_cls, "AnimSeq").unwrap();
    let node_meta_skip = vm.space.alloc(seq_node_cls, "NodeMetaSkip", None, ow_object::heap::Origin::Runtime).unwrap();
    vm.space.write(node_meta_skip, PropAddr::scalar(p_anim_seq), Value::Object(Some(seq_skipped_meta))).unwrap();

    let seq_cls = vm.find_class("Engine.AnimSequence").unwrap();
    let p_meta_arr = vm.space.prop(seq_cls, "MetaData").unwrap();
    let seq_with_bad_meta = vm.space.alloc(seq_cls, "SeqWithBadMeta", None, ow_object::heap::Origin::Runtime).unwrap();
    vm.space
        .write(seq_with_bad_meta, PropAddr::scalar(p_meta_arr), Value::array(vec![Value::Object(Some(meta_skipped_list))]))
        .unwrap();
    let node_sc_skip = vm.space.alloc(seq_node_cls, "NodeScSkip", None, ow_object::heap::Origin::Runtime).unwrap();
    vm.space.write(node_sc_skip, PropAddr::scalar(p_anim_seq), Value::Object(Some(seq_with_bad_meta))).unwrap();

    for (label, node, needle) in [
        ("skipped Anims on AnimNodeSequenceBlendBase", blend_skipped, "Anims"),
        ("skipped old_AnimSeq.MetaData", node_meta_skip, "MetaData"),
        ("skipped AnimMetaData_SkelControl.SkelControlNameList", node_sc_skip, "SkelControlNameList"),
        ("skipped SkelComponent in guarded additive preflight", add_skipped_comp, "SkelComponent"),
    ] {
        let comp = make_comp(&mut vm, node);
        let writes = vm.space.heap.committed_writes();
        let names = vm.space.names.len();
        match plan(&vm, comp) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains(needle), "{label}: expected {needle} in {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), writes, "{label}: zero writes");
        assert_eq!(vm.space.names.len(), names, "{label}: zero interns");
        assert_eq!(*vm.space.read(comp, PropAddr::scalar(p_init)).unwrap(), Value::Int(0), "{label}: InitTag untouched");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Finding 1: preflight dry-runs every planned write (`InitTag` and every node field) via `Heap::check_write_in`
/// so a partly-slotted additive node missing its final `AddAnimLinkupIndex` slot fails in `plan` with zero writes
/// (`InitTag` and earlier tick-list nodes stay untouched).
#[test]
fn sol_r1_partly_slotted_additive_node_fails_write_free_before_commit() {
    for (label, auto, add_name) in [
        ("auto-name additive", true, None),
        ("non-auto None additive", false, None),
    ] {
        let mut x = fx();
        let earlier = x.sequence("Engine.AnimNodeSequence", "EarlierRun");
        let n = x.additive(auto, add_name);
        let len = x.vm.space.heap.get(n).unwrap().slots.len();
        assert!(len > 1, "{label}: additive node must have > 1 slot");
        // Drop the last slot (`AddAnimLinkupIndex`) while keeping the object non-empty (`resident == true`).
        x.vm.space.heap.get_mut(n).unwrap().slots.truncate(len - 1);
        assert!(resident(&x.vm, n).unwrap(), "{label}: partly-slotted node still counts as resident");

        let c = x.component(&[earlier, n]);
        let before = x.marks();
        let err = x.update(c).unwrap_err();
        assert!(matches!(err, VmError::Heap(_)), "{label}: expected Heap error from preflight, got {err:?}");
        assert_eq!(x.marks(), before, "{label}: zero writes, draws, loads, or interns");
        assert_eq!(x.get(c, "InitTag"), Value::Int(0), "{label}: InitTag untouched");
        assert_eq!(x.get(earlier, "AnimLinkupIndex"), Value::Int(5), "{label}: earlier node AnimLinkupIndex untouched");
        assert_eq!(x.get(earlier, "CachedNumDesiredBones"), Value::Byte(9), "{label}: earlier node bones untouched");
    }
}

/// Sol r1 Finding 2: registered native `SkeletalMeshComponent.UpdateAnimations()` routes receiver residency and
/// `Animations` decode-skip checks through `tree_ticks::plan`:
/// - an unloaded component receiver returns `NotPorted` (not `NotRead`);
/// - a component whose `Animations` decode was skipped (leaving `None`) returns `NotRead` write-free instead of
///   early-returning success.
#[test]
fn sol_r1_registered_update_animations_enforces_receiver_residency_and_skipped_animations() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    // Case A: unloaded component receiver through registered `UpdateAnimations` -> `NotPorted`, zero loads/writes.
    {
        let mut x = fx();
        let lazy = x.holder("Node");
        let before = x.marks();
        match x.update(lazy) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotPorted, "unloaded receiver must be NotPorted: {n:?}");
                assert!(n.what.starts_with(NOT_LOADED), "{n:?}");
            }
            other => panic!("expected NotPorted for unloaded component, got {other:?}"),
        }
        assert_eq!(x.marks(), before, "unloaded receiver: zero writes/loads/interns");
        assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy));
    }

    // Case B: decode-skipped `Animations` (direct and inherited) leaving `None` -> `NotRead` via registered native.
    static SKIP_ANIM_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_tree_ticks_skip_anim_{}_{}",
        std::process::id(),
        SKIP_ANIM_N.fetch_add(1, Ordering::Relaxed)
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
        let mut d = Declarations::new(&["Array", "Int", "Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");
        let comp_cls = d.cls("SkeletalMeshComponent", obj_imp);
        d.prop("Object", comp_cls, "Animations", obj_imp);
        d.prop("Int", comp_cls, "InitTag", 0);
        d.array_of(comp_cls, "AnimTickArray", "Object", obj_imp);
        d.default_object(comp_cls, "SkeletalMeshComponent");
        let none = d.none;

        // Type mismatch (`BoolProperty` tag for `ObjectProperty` Animations) causes DefStore to skip Animations,
        // leaving its slot at `Value::Object(None)`.
        let mut direct_body = 0i32.to_le_bytes().to_vec();
        direct_body.extend(d.p.bool_tag("Animations", true));
        direct_body.extend_from_slice(&none);
        let direct_idx = d.p.add_export(comp_cls, "CompSkippedAnimations", direct_body);

        let mut inh_body = 0i32.to_le_bytes().to_vec();
        inh_body.extend_from_slice(&none);
        let mut inh = Export::new(comp_cls, "CompInheritedSkippedAnimations", inh_body);
        inh.archetype = direct_idx;
        d.p.add_export_with(inh);

        let mut clean_body = 0i32.to_le_bytes().to_vec();
        clean_body.extend_from_slice(&none);
        d.p.add_export(comp_cls, "CompCleanNoneAnimations", clean_body);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let comp_cls = vm.find_class(COMPONENT).unwrap();
    let func_decl = ow_vm::api::FunctionDecl::native(ObjectPath::parse(UPDATE).unwrap(), UPDATE_ANIMATIONS)
        .with_owner(comp_cls)
        .with_params(Vec::<ow_object::layout::PropertyDecl>::new());
    vm.declare_function(func_decl).unwrap();
    register(&mut vm).unwrap();
    let f = vm.find_function(UPDATE).unwrap();

    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.CompSkippedAnimations").unwrap()).unwrap().unwrap();
    let inherited =
        vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.CompInheritedSkippedAnimations").unwrap()).unwrap().unwrap();
    let clean = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.CompCleanNoneAnimations").unwrap()).unwrap().unwrap();

    let p_anim = vm.space.prop(comp_cls, "Animations").unwrap();
    for (label, comp) in [("direct skipped Animations", direct), ("inherited skipped Animations", inherited)] {
        assert_eq!(*vm.space.read(comp, PropAddr::scalar(p_anim)).unwrap(), Value::Object(None), "{label}: slot is None");
        let writes = vm.space.heap.committed_writes();
        let loads = vm.defs.load_transitions() + vm.class_code_loads();
        match vm.call(f, Some(comp), vec![]) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotRead, "{label}: {n:?}");
                assert!(n.what.contains("Animations"), "{label}: {n:?}");
            }
            other => panic!("{label}: expected NotRead, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), writes, "{label}: zero writes");
        assert_eq!(vm.defs.load_transitions() + vm.class_code_loads(), loads, "{label}: zero loads");
    }

    assert_eq!(vm.call(f, Some(clean), vec![]).unwrap().ret, Value::None, "clean Animations=None succeeds");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Finding 3: when the notify guard holds (`bIsIssuingNotifies && AnimSeqName != None`), old `AnimSeq` is
/// bypassed (so a decode-skipped `AnimSeq` does NOT fail with `NotRead`), while the independent additive lookup still
/// runs and unguarded reset still refuses a decode-skipped `AnimSeq` with `NotRead`.
#[test]
fn sol_r1_notify_guard_bypasses_decode_skipped_anim_seq_while_keeping_additive_lookup() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_package::testkit::reflect::Declarations;

    static GUARD_SKIP_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow_tree_ticks_guard_skip_{}_{}",
        std::process::id(),
        GUARD_SKIP_N.fetch_add(1, Ordering::Relaxed)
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
        let mut d = Declarations::new(&["Array", "Bool", "Byte", "Int", "Name", "Object"]);
        let core_imp = d.p.add_import("Core", "Package", 0, "Core");
        let obj_imp = d.p.add_import("Core", "Class", core_imp, "Object");

        let mesh_cls = d.cls("SkeletalMesh", obj_imp);
        d.default_object(mesh_cls, "SkeletalMesh");
        let comp_cls = d.cls("SkeletalMeshComponent", obj_imp);
        d.prop("Object", comp_cls, "Animations", obj_imp);
        d.prop("Int", comp_cls, "InitTag", 0);
        d.array_of(comp_cls, "AnimTickArray", "Object", obj_imp);
        d.prop("Object", comp_cls, "SkeletalMesh", mesh_cls);
        d.array_of(comp_cls, "AnimSets", "Object", obj_imp);
        d.default_object(comp_cls, "SkeletalMeshComponent");

        let node_cls = d.cls("AnimNode", obj_imp);
        d.prop("Object", node_cls, "SkelComponent", comp_cls);
        d.default_object(node_cls, "AnimNode");

        let tree_cls = d.cls("AnimTree", node_cls);
        d.prop("Int", tree_cls, "NodeInitTag", 0);
        d.default_object(tree_cls, "AnimTree");

        let seq_cls = d.cls("AnimSequence", obj_imp);
        d.prop("Name", seq_cls, "SequenceName", 0);
        d.array_of(seq_cls, "MetaData", "Object", obj_imp);
        d.default_object(seq_cls, "AnimSequence");

        let set_cls = d.cls("AnimSet", obj_imp);
        d.array_of(set_cls, "Sequences", "Object", seq_cls);
        d.default_object(set_cls, "AnimSet");

        let anim_seq_node = d.cls("AnimNodeSequence", node_cls);
        d.prop("Name", anim_seq_node, "AnimSeqName", 0);
        d.prop("Object", anim_seq_node, "AnimSeq", seq_cls);
        d.prop("Int", anim_seq_node, "AnimLinkupIndex", 0);
        d.prop("Bool", anim_seq_node, "bIsIssuingNotifies", 0);
        d.prop("Byte", anim_seq_node, "CachedNumDesiredBones", 0);
        d.prop("Bool", anim_seq_node, "bReverseAnimSeqSearchOrder", 0);
        d.default_object(anim_seq_node, "AnimNodeSequence");

        let none = d.none;
        let mut t_body = 0i32.to_le_bytes().to_vec();
        t_body.extend(d.p.int_tag("NodeInitTag", 7));
        t_body.extend_from_slice(&none);
        d.p.add_export(tree_cls, "CleanTree", t_body);

        // Plain AnimNodeSequence with skipped AnimSeq (BoolProperty tag on ObjectProperty).
        let mut s_body = 0i32.to_le_bytes().to_vec();
        s_body.extend(d.p.bool_tag("AnimSeq", true));
        s_body.extend(d.p.bool_tag("bIsIssuingNotifies", true));
        s_body.extend(d.p.int_tag("AnimLinkupIndex", 5));
        s_body.extend_from_slice(&none);
        d.p.add_export(anim_seq_node, "PlainSkippedAnimSeq", s_body);

        d.build()
    };
    let willow_pkg = {
        let mut d = Declarations::new(&["Bool", "Int", "Name", "Object"]);
        let eng_imp = d.p.add_import("Core", "Package", 0, "Engine");
        let seq_node_imp = d.p.add_import("Core", "Class", eng_imp, "AnimNodeSequence");
        let seq_imp = d.p.add_import("Core", "Class", eng_imp, "AnimSequence");

        let add_cls = d.cls("WillowAnimNodeSequenceAdditiveBlend", seq_node_imp);
        d.prop("Bool", add_cls, "bAutoGenerateAdditiveSeqName", 0);
        d.prop("Name", add_cls, "AddAnimSeqName", 0);
        d.prop("Object", add_cls, "AddAnimSeq", seq_imp);
        d.prop("Int", add_cls, "AddAnimLinkupIndex", 0);
        d.default_object(add_cls, "WillowAnimNodeSequenceAdditiveBlend");

        let none = d.none;
        // Additive node with skipped AnimSeq, notify guard active, and auto-name enabled.
        let mut a_body = 0i32.to_le_bytes().to_vec();
        a_body.extend(d.p.bool_tag("AnimSeq", true));
        a_body.extend(d.p.bool_tag("bIsIssuingNotifies", true));
        a_body.extend(d.p.bool_tag("bAutoGenerateAdditiveSeqName", true));
        a_body.extend(d.p.int_tag("AnimLinkupIndex", 5));
        a_body.extend_from_slice(&none);
        d.p.add_export(add_cls, "AddSkippedAnimSeq", a_body);

        d.build()
    };
    std::fs::write(dir.join("Core.upk"), core_pkg).unwrap();
    std::fs::write(dir.join("Engine.upk"), eng_pkg).unwrap();
    std::fs::write(dir.join("WillowGame.upk"), willow_pkg).unwrap();

    let defs = DefStore::open(dir.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let tree = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.CleanTree").unwrap()).unwrap().unwrap();
    let plain = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.PlainSkippedAnimSeq").unwrap()).unwrap().unwrap();
    let additive =
        vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.AddSkippedAnimSeq").unwrap()).unwrap().unwrap();

    let comp_cls = vm.find_class(COMPONENT).unwrap();
    let p_anim = vm.space.prop(comp_cls, "Animations").unwrap();
    let p_ticks = vm.space.prop(comp_cls, "AnimTickArray").unwrap();
    let p_init = vm.space.prop(comp_cls, "InitTag").unwrap();
    let p_mesh = vm.space.prop(comp_cls, "SkeletalMesh").unwrap();
    let p_sets = vm.space.prop(comp_cls, "AnimSets").unwrap();

    let seq_node_cls = vm.find_class("Engine.AnimNodeSequence").unwrap();
    let p_seq_name = vm.space.prop(seq_node_cls, "AnimSeqName").unwrap();
    let p_issuing = vm.space.prop(seq_node_cls, "bIsIssuingNotifies").unwrap();
    let p_linkup = vm.space.prop(seq_node_cls, "AnimLinkupIndex").unwrap();
    let p_skel_comp = vm.space.prop(seq_node_cls, "SkelComponent").unwrap();

    let kept = Value::Name(vm.space.names.intern("ToyIdle"));
    vm.space.write(plain, PropAddr::scalar(p_seq_name), kept.clone()).unwrap();
    vm.space.write(additive, PropAddr::scalar(p_seq_name), kept).unwrap();

    // 1. Guarded plain node with skipped AnimSeq succeeds (old AnimSeq bypassed).
    let comp = vm.space.alloc(comp_cls, "Comp1", None, ow_object::heap::Origin::Runtime).unwrap();
    vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(tree))).unwrap();
    vm.space.write(comp, PropAddr::scalar(p_ticks), Value::array(vec![Value::Object(Some(plain))])).unwrap();
    let p = plan(&vm, comp).unwrap().unwrap();
    commit(&mut vm, comp, p).unwrap();
    assert_eq!(*vm.space.read(comp, PropAddr::scalar(p_init)).unwrap(), Value::Int(8));
    assert_eq!(*vm.space.read(plain, PropAddr::scalar(p_linkup)).unwrap(), Value::Int(5), "AnimLinkupIndex preserved");

    // 2. Guarded additive node with skipped AnimSeq bypasses AnimSeq AND still runs its independent additive lookup.
    let comp2 = vm.space.alloc(comp_cls, "Comp2", None, ow_object::heap::Origin::Runtime).unwrap();
    let mesh_cls = vm.find_class("Engine.SkeletalMesh").unwrap();
    let mesh = vm.space.alloc(mesh_cls, "Mesh", None, ow_object::heap::Origin::Runtime).unwrap();
    let seq_cls = vm.find_class("Engine.AnimSequence").unwrap();
    let add_seq = vm.space.alloc(seq_cls, "AddSeq", None, ow_object::heap::Origin::Runtime).unwrap();
    let p_seq_seqname = vm.space.prop(seq_cls, "SequenceName").unwrap();
    let add_target = Value::Name(vm.space.names.intern("Add_ToyIdle"));
    vm.space.write(add_seq, PropAddr::scalar(p_seq_seqname), add_target).unwrap();
    let set_cls = vm.find_class("Engine.AnimSet").unwrap();
    let set = vm.space.alloc(set_cls, "Set", None, ow_object::heap::Origin::Runtime).unwrap();
    let p_sequences = vm.space.prop(set_cls, "Sequences").unwrap();
    vm.space.write(set, PropAddr::scalar(p_sequences), Value::array(vec![Value::Object(Some(add_seq))])).unwrap();
    vm.space.write(comp2, PropAddr::scalar(p_anim), Value::Object(Some(tree))).unwrap();
    vm.space.write(comp2, PropAddr::scalar(p_ticks), Value::array(vec![Value::Object(Some(additive))])).unwrap();
    vm.space.write(comp2, PropAddr::scalar(p_mesh), Value::Object(Some(mesh))).unwrap();
    vm.space.write(comp2, PropAddr::scalar(p_sets), Value::array(vec![Value::Object(Some(set))])).unwrap();
    vm.space.write(additive, PropAddr::scalar(p_skel_comp), Value::Object(Some(comp2))).unwrap();
    match plan(&vm, comp2) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotPorted, "additive lookup still runs under guard: {n:?}");
            assert_eq!(&*n.what, LINKUP);
        }
        other => panic!("expected NotPorted(LINKUP) from additive lookup under guard, got {other:?}"),
    }

    // 3. Unguarded plain node with skipped AnimSeq refuses write-free with NotRead.
    vm.space.write(plain, PropAddr::scalar(p_issuing), Value::Bool(false)).unwrap();
    match plan(&vm, comp) {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "unguarded skipped AnimSeq must be NotRead: {n:?}");
            assert!(n.what.contains("AnimSeq"), "{n:?}");
        }
        other => panic!("expected NotRead for unguarded skipped AnimSeq, got {other:?}"),
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Finding 4: sequence-named classes whose superclass chain never reaches `Engine.AnimNode` must return
/// `NotPorted` instead of entering the sequence reset path.
#[test]
fn sol_r1_sequence_named_class_outside_anim_node_refuses_not_ported() {
    use ow_object::layout::{PropKind, PropertyDecl};

    for fake_path in [
        "Engine.AnimNodeSequence",
        "WillowGame.WillowAnimNodeSequence",
        "Engine.AnimNodeSequenceBlendBase",
        "WillowGame.WillowAnimNodeSequenceAdditiveBlend",
    ] {
        let mut space = ObjectSpace::new();
        let obj_cls = space.classes.define("Core.Object", None, vec![]).unwrap();
        let comp_cls = space
            .classes
            .define(
                COMPONENT,
                Some(obj_cls),
                vec![
                    PropertyDecl::new(space.names.intern("Animations"), PropKind::Object { class: obj_cls }),
                    PropertyDecl::new(space.names.intern("InitTag"), PropKind::Int),
                    PropertyDecl::new(
                        space.names.intern("AnimTickArray"),
                        PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
                    ),
                ],
            )
            .unwrap();
        let anim_node_cls = space
            .classes
            .define(
                "Engine.AnimNode",
                Some(obj_cls),
                vec![PropertyDecl::new(space.names.intern("NodeInitTag"), PropKind::Int)],
            )
            .unwrap();
        let tree_cls = space.classes.define("Engine.AnimTree", Some(anim_node_cls), vec![]).unwrap();
        // Fake sequence-named class directly inheriting Core.Object (NOT Engine.AnimNode).
        let fake_cls = space
            .classes
            .define(
                fake_path,
                Some(obj_cls),
                vec![
                    PropertyDecl::new(space.names.intern("AnimSeqName"), PropKind::Name),
                    PropertyDecl::new(space.names.intern("AnimSeq"), PropKind::Object { class: obj_cls }),
                    PropertyDecl::new(space.names.intern("AnimLinkupIndex"), PropKind::Int),
                    PropertyDecl::new(space.names.intern("bIsIssuingNotifies"), PropKind::Bool),
                    PropertyDecl::new(space.names.intern("CachedNumDesiredBones"), PropKind::Byte { enum_: None }),
                ],
            )
            .unwrap();

        let root = space.alloc(tree_cls, "Root", None, ow_object::heap::Origin::Runtime).unwrap();
        let fake = space.alloc(fake_cls, "FakeSeq", None, ow_object::heap::Origin::Runtime).unwrap();
        let comp = space.alloc(comp_cls, "Comp", None, ow_object::heap::Origin::Runtime).unwrap();
        let p_anim = space.prop(comp_cls, "Animations").unwrap();
        let p_ticks = space.prop(comp_cls, "AnimTickArray").unwrap();
        let p_init = space.prop(comp_cls, "InitTag").unwrap();
        space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(root))).unwrap();
        space.write(comp, PropAddr::scalar(p_ticks), Value::array(vec![Value::Object(Some(fake))])).unwrap();

        let vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let writes = vm.space.heap.committed_writes();
        match plan(&vm, comp) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, Missing::NotPorted, "{fake_path}: {n:?}");
                assert_eq!(&*n.what, per_node_step(fake_path));
            }
            other => panic!("{fake_path}: expected NotPorted, got {other:?}"),
        }
        assert_eq!(vm.space.heap.committed_writes(), writes, "{fake_path}: write-free");
        assert_eq!(*vm.space.read(comp, PropAddr::scalar(p_init)).unwrap(), Value::Int(0), "{fake_path}: InitTag untouched");
    }
}

/// Sol r1 Finding 5: an out-of-range / foreign `NameId` in guarded additive auto-naming (`AnimSeqName`), non-auto
/// `AddAnimSeqName`, or `AnimSequence.SequenceName` returns `VmError::Script` in preflight with zero writes instead of
/// panicking in `NameTable::text`.
#[test]
fn sol_r1_foreign_name_id_in_additive_preflight_returns_script_error_without_panic() {
    let make_foreign = |vm: &Vm| {
        let mut other = ow_object::names::NameTable::new();
        let mut id = NameId::NONE;
        for i in 0..=vm.space.names.len() + 32 {
            id = other.intern(&format!("Foreign{i}Name"));
        }
        assert!(vm.space.names.get(id).is_none(), "foreign NameId must be out-of-range for vm's table");
        id
    };

    // 1. Guarded auto-name path (`bAutoGenerateAdditiveSeqName = true`, `bIsIssuingNotifies = true`).
    {
        let mut x = fx();
        let n = x.additive(true, None);
        x.set(n, "bIsIssuingNotifies", Value::Bool(true));
        let c = x.component(&[n]);
        let foreign = make_foreign(&x.vm);
        x.set(n, "AnimSeqName", Value::Name(foreign));
        assert!(x.vm.space.names.get(foreign).is_none());
        let before = x.marks();
        let msg = script(x.update(c));
        assert!(msg.contains("AnimSeqName") && msg.contains("unknown NameId"), "{msg}");
        assert_eq!(x.marks(), before, "guarded auto-name foreign NameId: zero writes/interns");
        assert_eq!(x.get(c, "InitTag"), Value::Int(0), "InitTag untouched");
    }

    // 2. Non-auto path (`bAutoGenerateAdditiveSeqName = false`, foreign `AddAnimSeqName`).
    {
        let mut x = fx();
        let n = x.additive(false, None);
        let c = x.component(&[n]);
        let foreign = make_foreign(&x.vm);
        x.set(n, "AddAnimSeqName", Value::Name(foreign));
        assert!(x.vm.space.names.get(foreign).is_none());
        let before = x.marks();
        let msg = script(x.update(c));
        assert!(msg.contains("AddAnimSeqName") && msg.contains("unknown NameId"), "{msg}");
        assert_eq!(x.marks(), before, "non-auto foreign NameId: zero writes/interns");
        assert_eq!(x.get(c, "InitTag"), Value::Int(0), "InitTag untouched");
    }

    // 3. `AnimSequence.SequenceName` holding foreign `NameId` during additive lookup.
    {
        let mut x = fx();
        let n = x.additive(false, Some("ToyAdd"));
        let c = x.component(&[n]);
        let set = x.obj("Engine.AnimSet");
        let seq = x.obj("Engine.AnimSequence");
        let foreign = make_foreign(&x.vm);
        x.set(seq, "SequenceName", Value::Name(foreign));
        x.set(set, "Sequences", Fx::list(&[seq]));
        x.link(n, c, &[set]);
        assert!(x.vm.space.names.get(foreign).is_none());
        let before = x.marks();
        let msg = script(x.update(c));
        assert!(msg.contains("SequenceName") && msg.contains("unknown NameId"), "{msg}");
        assert_eq!(x.marks(), before, "SequenceName foreign NameId: zero writes/interns");
        assert_eq!(x.get(c, "InitTag"), Value::Int(0), "InitTag untouched");
    }
}
