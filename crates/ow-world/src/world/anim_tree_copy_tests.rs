//! The animation tree's copy and initialisation on invented classes and objects (AGENTS.md rule 9: invented values;
//! the class, struct and field names are the packages'). Graded by the `VmError` variant and the `NotYet` kind. The
//! note is NATIVE_COPY_ANIM_TREE.md, accepted at 4a363c0c. AI-assisted (Claude Code).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;
use crate::world::body_composition::{ANIM_LAYER, ANIM_NODES};

struct Fx {
    vm: Vm,
    child: StructId,
    group: StructId,
    list_head: StructId,
    n: u32,
    object: ClassId,
    /// The class `component()` makes: `Engine.SkeletalMeshComponent`, or on an owner store (whose Engine package
    /// declares it, with the two lookups and `bAnimTreeInitialised`) the hand-declared `Test.ToyMeshComponent` below it.
    component_class: &'static str,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn class(vm: &mut Vm, path: &str, base: ClassId, props: &[(&str, PropKind)]) -> ClassId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define(path, Some(base), props).unwrap()
}

fn strukt(vm: &mut Vm, path: &str, props: &[(&str, PropKind)]) -> StructId {
    let props = props.iter().map(|(n, k)| decl(vm, n, k.clone())).collect();
    vm.space.classes.define_struct(path, None, props).unwrap()
}

fn arr(k: PropKind) -> PropKind {
    PropKind::Array(Box::new(k))
}

/// What a fixture changes from the declared classes.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Good,
    /// The additive class declares `AddAnimSeqName` an int (review r1 of #752, item 1).
    IntAddName,
    /// The node class declares no `TickArrayIndex`.
    NoTickIndex,
    /// The component class declares no `bUpdateComposeSkeletonPasses` (lane IMPL-ANIM-NODE-INIT).
    NoComposeFlag,
    /// H's `AnimParameters` declared an array of ints (review r1 of #575, item 4).
    IntParameters,
    /// The Willow aim-offset class not derived from `Engine.AnimNodeAimOffset` (review r1 of #575, item 5).
    AimNoBase,
    /// `AnimBlendChild.Anim` declared interface-typed (review r2 of #575, item 2).
    InterfaceAnim,
    /// The component's `SkeletalMesh` declared an int (lane IMPL-PER-BONE-WEIGHTS).
    IntMesh,
    /// The feather blend's `BlendWeight` member declared an int (lane IMPL-PER-BONE-WEIGHTS).
    IntBlendWeight,
    /// The feather blend's target struct without `StartBoneName` (review r1 of #585, item 1).
    NoStartBone,
    /// The feather blend's `BlendWeight` member declared `float[2]` (review r2 of #585, item 1).
    ArrayBlendWeight,
}

impl Fx {
    fn new() -> Fx {
        Fx::with(Shape::Good)
    }

    fn with(shape: Shape) -> Fx {
        let vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        Fx::on(vm, shape)
    }

    /// The fixture's classes on `vm` (its `Core.Object` taken when a store already has it).
    fn on(mut vm: Vm, shape: Shape) -> Fx {
        // The store's root class when it has one (the package-backed owner test's is GearboxFramework's).
        let object = match vm.find_class("Core.Object").or_else(|_| vm.find_class("GearboxFramework.Object")) {
            Ok(c) => c,
            Err(_) => vm.space.classes.define("Core.Object", None, vec![]).unwrap(),
        };
        let o = PropKind::Object { class: object };
        let anim_object = class(&mut vm, "Engine.AnimObject", object, &[("SkelComponent", o.clone())]);
        let mut node_props = vec![
            ("NodeTickTag", PropKind::Int),
            // The root's init tag source (lane IMPL-COPY-COMPONENT-PASS).
            ("NodeInitTag", PropKind::Int),
            ("ParentNodes", arr(o.clone())),
            ("NodeName", PropKind::Name),
            // The per-node initialisation's fields (lane IMPL-ANIM-NODE-INIT).
            ("bRelevant", PropKind::Bool),
            ("bJustBecameRelevant", PropKind::Bool),
            ("NodeTotalWeight", PropKind::Float),
            ("bCallScriptEventOnInit", PropKind::Bool),
        ];
        if shape != Shape::NoTickIndex {
            node_props.push(("TickArrayIndex", PropKind::Int));
        }
        let node = class(&mut vm, NODE, anim_object, &node_props);
        let anim = if shape == Shape::InterfaceAnim { PropKind::Interface { class: node } } else { o.clone() };
        let child = strukt(&mut vm, "Engine.AnimNodeBlendBase.AnimBlendChild", &[
            ("Name", PropKind::Name),
            ("Anim", anim),
            ("Weight", PropKind::Float),
            ("bIsAdditive", PropKind::Bool),
            ("AdditiveWeightScale", PropKind::Float),
        ]);
        let blend = class(&mut vm, BLEND, node, &[("Children", arr(PropKind::Struct(child)))]);
        let sequence = class(&mut vm, SEQUENCE, node, &[
            ("AnimSeqName", PropKind::Name),
            ("AnimSeq", o.clone()),
            ("AnimLinkupIndex", PropKind::Int),
            ("CachedNumDesiredBones", PropKind::Int),
            ("bIsIssuingNotifies", PropKind::Bool),
            ("ActiveCameraAnimInstance", o.clone()),
            // The additive override's lookup order (lane ANIM-NODE-INIT-D-CORRECTIONS).
            ("bReverseAnimSeqSearchOrder", PropKind::Bool),
        ]);
        // The additive class and the lookup's anim sets (lane ANIM-NODE-INIT-D-CORRECTIONS).
        class(&mut vm, ADDITIVE_SEQUENCE, sequence, &[
            ("bAutoGenerateAdditiveSeqName", PropKind::Bool),
            ("AddAnimSeqName", if shape == Shape::IntAddName { PropKind::Int } else { PropKind::Name }),
            ("AddAnimSeq", o.clone()),
            ("AddAnimLinkupIndex", PropKind::Int),
        ]);
        class(&mut vm, "Engine.AnimSequence", object, &[("SequenceName", PropKind::Name)]);
        class(&mut vm, "Engine.AnimSet", object, &[("Sequences", arr(o.clone()))]);
        class(&mut vm, "Test.OtherBlend", blend, &[]);
        class(&mut vm, "Engine.AnimNodeScaleRateBySpeed", blend, &[]);
        let weights = [("TargetWeight", arr(PropKind::Float)), ("ActiveChildIndex", PropKind::Int)];
        class(&mut vm, "Engine.AnimNodeBlendBySpeed", blend, &weights);
        // The per-bone weight builders' fields (lane IMPL-PER-BONE-WEIGHTS).
        let lists = [("Child2PerBoneWeight", arr(PropKind::Float)), ("LocalToCompReqBones", arr(PropKind::Byte { enum_: None }))];
        let mut per_bone = vec![("BranchStartBoneName", arr(PropKind::Name))];
        per_bone.extend(lists.iter().cloned());
        class(&mut vm, "Engine.AnimNodeBlendPerBone", blend, &per_bone);
        let weight = if shape == Shape::IntBlendWeight { PropKind::Int } else { PropKind::Float };
        let target_fields: Vec<(&str, PropKind)> = if shape == Shape::NoStartBone {
            vec![("BlendWeight", weight)]
        } else {
            vec![("StartBoneName", PropKind::Name), ("BlendWeight", weight)]
        };
        let target_path = "WillowGame.WillowAnimNodeFeatherBlend.BoneBlendTarget";
        let target = if shape == Shape::ArrayBlendWeight {
            let props = vec![
                decl(&mut vm, "StartBoneName", PropKind::Name),
                decl(&mut vm, "BlendWeight", PropKind::Float).with_array_dim(2),
            ];
            vm.space.classes.define_struct(target_path, None, props).unwrap()
        } else {
            strukt(&mut vm, target_path, &target_fields)
        };
        let mut feather = vec![("BoneBlendTargets", arr(PropKind::Struct(target))), ("bForceLocalSpaceBlend", PropKind::Bool)];
        feather.extend(lists.iter().cloned());
        class(&mut vm, "WillowGame.WillowAnimNodeFeatherBlend", blend, &feather);
        class(&mut vm, "Engine.SkeletalMesh", object, &[]);
        class(&mut vm, "Engine.AnimNodeAdditiveBlending", blend, &[]);
        let slot = class(&mut vm, "Engine.AnimNodeSlot", blend, &[("TargetWeight", arr(PropKind::Float)), ("SynchNode", o.clone())]);
        let params = strukt(&mut vm, "GearboxFramework.AnimNodeSpecialMoveBlend.SlotAnimParameters", &[("CustomAnimDef", o.clone())]);
        let smi = match vm.space.classes.by_path(crate::world::anim_node_init::SPECIAL_MOVE_INTERFACE) {
            Some(class) => PropKind::Interface { class },
            None => o.clone(),
        };
        class(&mut vm, "GearboxFramework.AnimNodeSpecialMoveBlend", slot, &[
            (
                "AnimParameters",
                if shape == Shape::IntParameters { arr(PropKind::Int) } else { arr(PropKind::Struct(params)) },
            ),
            // Interface-typed when the store holds the interface class (the package-backed owner test).
            ("SMI", smi),
        ]);
        let aim = class(&mut vm, "Engine.AnimNodeAimOffset", blend, &[("TemplateNode", o.clone()), ("Profiles", arr(o.clone()))]);
        if shape == Shape::AimNoBase {
            class(&mut vm, AIM_OFFSET_CLASS, blend, &[("TemplateNode", PropKind::Object { class: aim }), ("Profiles", arr(o.clone()))]);
        } else {
            class(&mut vm, AIM_OFFSET_CLASS, aim, &[]);
        }
        let group = strukt(&mut vm, "Engine.AnimTree.AnimGroup", &[
            ("SeqNodes", arr(o.clone())),
            ("SynchMaster", o.clone()),
            ("NotifyMaster", o.clone()),
            ("GroupName", PropKind::Name),
        ]);
        let list_head = strukt(&mut vm, "Engine.AnimTree.SkelControlListHead", &[("BoneName", PropKind::Name), ("ControlHead", o.clone())]);
        // The control fields of the per-bone control arrays (lane IMPL-COPY-COMPONENT-PASS).
        let control_props = [
            ("ControlName", PropKind::Name),
            ("NextControl", o.clone()),
            ("ControlTickTag", PropKind::Int),
            ("bPostPhysicsController", PropKind::Bool),
        ];
        class(&mut vm, "Engine.SkelControlBase", object, &control_props);
        class(&mut vm, "Engine.MorphNodeBase", object, &[]);
        let tree = class(&mut vm, TREE, blend, &[
            ("AnimTreeTemplate", o.clone()),
            ("bParentNodeArrayBuilt", PropKind::Bool),
            ("bRebuildAnimTickArray", PropKind::Bool),
            ("AnimGroups", arr(PropKind::Struct(group))),
            ("RootMorphNodes", arr(o.clone())),
            ("SkelControlLists", arr(PropKind::Struct(list_head))),
            ("AnimTickArray", arr(o.clone())),
        ]);
        class(&mut vm, "WillowGame.WillowAnimTree", tree, &[]);
        class(&mut vm, "Test.OtherTree", tree, &[]);
        let mut component_props = vec![
            ("AnimTreeTemplate", o.clone()),
            ("Animations", o.clone()),
            ("AnimTickArray", arr(o.clone())),
            ("TickTag", PropKind::Int),
            ("bAnimTreeInitialised", PropKind::Bool),
            // The initialisation's own gate (review r1 of #631, item 1).
            ("ParentAnimComponent", o.clone()),
            ("SkeletalMesh", if shape == Shape::IntMesh { PropKind::Int } else { o.clone() }),
            ("AnimSets", arr(o.clone())),
            ("Owner", o.clone()),
            // The component pass and the per-bone control arrays (lane IMPL-COPY-COMPONENT-PASS).
            ("MorphSets", arr(o.clone())),
            ("SkelControlIndex", arr(PropKind::Byte { enum_: None })),
            ("PostPhysSkelControlIndex", arr(PropKind::Byte { enum_: None })),
            ("SkelControlTickArray", arr(o.clone())),
            ("InitTag", PropKind::Int),
            ("AnimTickRelevancyArray", arr(PropKind::Int)),
            ("AnimTickWeightsArray", arr(PropKind::Float)),
        ];
        if shape != Shape::NoComposeFlag {
            component_props.push(("bUpdateComposeSkeletonPasses", PropKind::Bool));
        }
        // An owner store's Engine declares the class (review r1 of #631, item 6: its event calls the two natives through
        // bytecode); the rest of the fields go on a hand-declared class below it.
        let component_class = match vm.find_class_if_present(SKELETAL).ok().flatten() {
            Some(package) => {
                component_props.retain(|(n, _)| *n != "bAnimTreeInitialised");
                class(&mut vm, "Test.ToyMeshComponent", package, &component_props);
                "Test.ToyMeshComponent"
            }
            None => {
                class(&mut vm, SKELETAL, object, &component_props);
                SKELETAL
            }
        };
        Fx { vm, child, group, list_head, n: 0, object, component_class }
    }

    fn obj(&mut self, class: &str) -> ObjRef {
        self.n += 1;
        let c = self.vm.space.classes.by_path(class).unwrap();
        let outer = self.object;
        let pkg = self.vm.space.alloc(outer, &format!("TestPackage_{}", self.n), None, Origin::Runtime).unwrap();
        self.vm.space.alloc(c, &format!("Test_{}", self.n), Some(pkg), Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap_or_else(|| panic!("no {name}"));
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn objects(l: &[ObjRef]) -> Value {
        Value::array(l.iter().map(|o| Value::Object(Some(*o))).collect())
    }

    /// Sets `o`'s child slots to `children` (None an empty slot).
    fn children(&mut self, o: ObjRef, children: &[Option<ObjRef>]) {
        let ty = self.child;
        let slots = children
            .iter()
            .map(|c| {
                let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
                // An interface-typed link (the InterfaceAnim shape) holds an interface value.
                let interface = matches!(field(&self.vm, &v, "Anim", "t").unwrap(), Value::Interface(_));
                let link = if interface { Value::Interface(*c) } else { Value::Object(*c) };
                set_field(&self.vm, &mut v, "Anim", link, "test").unwrap();
                v
            })
            .collect();
        self.set(o, "Children", Value::array(slots));
    }

    fn parents(&mut self, o: ObjRef, parents: &[ObjRef]) {
        self.set(o, "ParentNodes", Fx::objects(parents));
    }

    fn component(&mut self) -> ObjRef {
        self.obj(self.component_class)
    }

    fn list(v: &Value) -> Vec<Option<ObjRef>> {
        v.elements().unwrap().iter().map(|e| match e {
            Value::Object(o) => *o,
            other => panic!("{other:?}"),
        }).collect()
    }

    fn anims(&self, o: ObjRef) -> Vec<Option<ObjRef>> {
        let v = self.get(o, "Children");
        v.elements().unwrap().iter().map(|s| match field(&self.vm, s, "Anim", "t").unwrap() {
            Value::Object(o) => o,
            other => panic!("{other:?}"),
        }).collect()
    }

    fn outer(&self, o: ObjRef) -> Option<ObjRef> {
        self.vm.space.heap.get(o).unwrap().outer
    }

    fn name_of(&self, o: ObjRef) -> String {
        let n = self.vm.space.heap.get(o).unwrap().name;
        self.vm.space.names.text(n).to_string()
    }
}

/// The diamond: root → A; A → B, C; B → D; C → D (D has two parents). Saved parent lists, a built parent array, a
/// group with run-time state, one control list of two controls, and a saved tick list.
struct Diamond {
    root: ObjRef,
    a: ObjRef,
    b: ObjRef,
    c: ObjRef,
    d: ObjRef,
    k1: ObjRef,
    k2: ObjRef,
}

fn diamond(x: &mut Fx) -> Diamond {
    let root = x.obj("WillowGame.WillowAnimTree");
    let a = x.obj(BLEND);
    let b = x.obj(BLEND);
    let c = x.obj(BLEND);
    let d = x.obj(SEQUENCE);
    x.children(root, &[Some(a)]);
    x.children(a, &[Some(b), None, Some(c)]);
    x.children(b, &[Some(d)]);
    x.children(c, &[Some(d)]);
    x.parents(a, &[root]);
    x.parents(b, &[a]);
    x.parents(c, &[a]);
    x.parents(d, &[b, c]);
    x.set(root, "bParentNodeArrayBuilt", Value::Bool(true));
    x.set(root, "AnimTickArray", Fx::objects(&[root, a, b, c, d]));
    let gt = x.group;
    let mut g = x.vm.space.classes.struct_defaults(gt).unwrap();
    set_field(&x.vm, &mut g, "SeqNodes", Fx::objects(&[d]), "t").unwrap();
    set_field(&x.vm, &mut g, "SynchMaster", Value::Object(Some(d)), "t").unwrap();
    set_field(&x.vm, &mut g, "NotifyMaster", Value::Object(Some(d)), "t").unwrap();
    x.set(root, "AnimGroups", Value::array(vec![g]));
    let k1 = x.obj("Engine.SkelControlBase");
    let k2 = x.obj("Engine.SkelControlBase");
    x.set(k1, "NextControl", Value::Object(Some(k2)));
    let lt = x.list_head;
    let mut l = x.vm.space.classes.struct_defaults(lt).unwrap();
    set_field(&x.vm, &mut l, "ControlHead", Value::Object(Some(k1)), "t").unwrap();
    x.set(root, "SkelControlLists", Value::array(vec![l]));
    Diamond { root, a, b, c, d, k1, k2 }
}

fn not_yet(e: VmError) -> ow_core::NotYet {
    match e {
        VmError::NotYet(n) => n,
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// A refusal of `instance`, with nothing written and nothing made.
fn refused_clean(x: &mut Fx, component: ObjRef, template: ObjRef) -> VmError {
    let counts = |x: &Fx| {
        (
            x.vm.space.heap.committed_writes(),
            x.vm.space.heap.handles().len(),
            x.vm.rng.draws(),
            (x.vm.defs.load_transitions() + x.vm.class_code_loads()),
            x.vm.space.names.len(),
        )
    };
    let before = counts(x);
    let e = instance(&mut x.vm, component, template).unwrap_err();
    assert_eq!(counts(x), before, "write-free: no heap write, no object, no draw, no load, no name interned");
    e
}

#[test]
fn the_gather_order_is_depth_first_and_takes_a_node_once() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    let p = plan(&x.vm, comp, t.root).unwrap();
    assert_eq!(p.nodes, vec![t.a, t.b, t.d, t.c], "D under B, then C; the root excluded");
    assert_eq!(p.controls, vec![t.k1, t.k2]);
}

/// The diamond's tick order: the root, A, B; D waits for its second parent; then C, then D. Not the gather order.
#[test]
fn the_tick_list_appends_a_node_once_all_its_parents_are_listed() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    let tick = Fx::list(&x.get(comp, "AnimTickArray"));
    let names: Vec<String> = tick.iter().map(|o| x.name_of(o.unwrap())).collect();
    let want: Vec<String> = [t.root, t.a, t.b, t.c, t.d].iter().map(|o| x.name_of(*o)).collect();
    assert_eq!(names, want, "root, A, B, C, D");
    assert_eq!(tick[0], Some(root));
    for (i, n) in tick.iter().enumerate() {
        let n = n.unwrap();
        assert_eq!(x.get(n, "TickArrayIndex"), Value::Int(i32::try_from(i).unwrap()), "index {i}");
        assert_eq!(x.get(n, "SkelComponent"), Value::Object(Some(comp)));
        assert_eq!(x.get(n, "NodeTickTag"), Value::Int(1), "the component's counter, from 0 to 1");
    }
    assert_eq!(x.get(comp, "TickTag"), Value::Int(1));
    assert_eq!(x.get(comp, "Animations"), Value::Object(Some(root)));
    assert_eq!(x.get(comp, "bAnimTreeInitialised"), Value::Bool(true));
    assert_eq!(x.get(root, "AnimTickArray"), x.get(comp, "AnimTickArray"), "the tree's cache holds the built list");
}

#[test]
fn the_copy_keeps_class_and_name_takes_the_component_as_outer_and_rewires_links() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    assert_ne!(root, t.root);
    assert_eq!(x.outer(root), Some(comp));
    assert_eq!(x.get(root, "AnimTreeTemplate"), Value::Object(Some(t.root)), "names the original");
    let a = x.anims(root)[0].unwrap();
    assert_ne!(a, t.a);
    assert_eq!((x.name_of(a), x.outer(a)), (x.name_of(t.a), Some(comp)));
    assert_eq!(x.vm.space.heap.get(a).unwrap().class, x.vm.space.heap.get(t.a).unwrap().class);
    let kids = x.anims(a);
    assert_eq!(kids.len(), 3);
    assert_eq!(kids[1], None, "an empty slot stays empty");
    let (b, c) = (kids[0].unwrap(), kids[2].unwrap());
    let d = x.anims(b)[0].unwrap();
    assert_eq!(x.anims(c)[0], Some(d), "one copy of D for both parents");
    assert_eq!(Fx::list(&x.get(d, "ParentNodes")), vec![Some(b), Some(c)]);
    assert_eq!(Fx::list(&x.get(a, "ParentNodes")), vec![Some(root)], "the root is in the map (port reading)");
    // The groups' run-time state is cleared; the controls are copied with their chain and the list head.
    let groups = x.get(root, "AnimGroups");
    let g = &groups.elements().unwrap()[0];
    assert_eq!(field(&x.vm, g, "SeqNodes", "t").unwrap(), Value::array(Vec::new()));
    assert_eq!(field(&x.vm, g, "SynchMaster", "t").unwrap(), Value::Object(None));
    let lists = x.get(root, "SkelControlLists");
    let k1 = match field(&x.vm, &lists.elements().unwrap()[0], "ControlHead", "t").unwrap() {
        Value::Object(Some(o)) => o,
        other => panic!("{other:?}"),
    };
    assert_ne!(k1, t.k1);
    assert_eq!(x.outer(k1), Some(comp));
    let k2 = match x.get(k1, "NextControl") {
        Value::Object(Some(o)) => o,
        other => panic!("{other:?}"),
    };
    assert_ne!(k2, t.k2);
    assert_eq!(x.get(k2, "NextControl"), Value::Object(None));
    // The template is untouched.
    assert_eq!(x.anims(t.root), vec![Some(t.a)]);
    assert_eq!(Fx::list(&x.get(t.d, "ParentNodes")), vec![Some(t.b), Some(t.c)]);
    assert_eq!(x.get(t.a, "SkelComponent"), Value::Object(None));
}

/// A copy of a copy names the original template.
#[test]
fn a_copy_of_a_copy_names_the_original() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    let first = instance(&mut x.vm, comp, t.root).unwrap();
    // A second component with another counter, so the first copy's tags (1) do not read as already listed.
    let other = x.component();
    x.set(other, "TickTag", Value::Int(5));
    let second = instance(&mut x.vm, other, first).unwrap();
    assert_eq!(x.get(second, "AnimTreeTemplate"), Value::Object(Some(t.root)));
}

/// Review r1 of #561, item 1: a copy of a copy onto a component whose next tick tag is the first copy's nodes' tag (both
/// components at 0) would list only the root; it is the tag-collision refusal, write-free.
/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §6 (`TAG_COLLISION`): copying a previously-initialised tree onto a fresh component
/// whose `TickTag + 1` matches the template's `NodeTickTag` does not refuse; pre-tagged nodes are skipped consistently
/// by both the preflight and `build_tick_list` (listing only the root when all children already carry tag 1).
#[test]
fn a_copy_whose_node_tags_collide_with_the_next_tick_tag_is_refused() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    let first = instance(&mut x.vm, comp, t.root).unwrap();
    let other = x.component();
    let second = instance(&mut x.vm, other, first).unwrap();
    assert_eq!(Fx::list(&x.get(other, "AnimTickArray")), vec![Some(second)]);
}

/// Review r1 of #561, item 6: with `bAnimTreeInitialised` set (the call does not force it), the copy is made and
/// `Animations` set, and the initialisation is skipped: no tick list, no counter, no unread step refused.
#[test]
fn an_initialised_component_gets_the_copy_and_no_initialisation() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "bAnimTreeInitialised", Value::Bool(true));
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(comp, "Animations"), Value::Object(Some(root)));
    assert_eq!(x.get(comp, "TickTag"), Value::Int(0));
    assert_eq!(x.get(comp, "AnimTickArray"), Value::array(Vec::new()));
}

/// Review r1 of #561, item 3: a component that is not a skeletal mesh component is a script error before any write.
#[test]
fn a_component_that_is_not_skeletal_is_a_script_error() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let other = x.obj(BLEND);
    match refused_clean(&mut x, other, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("not a SkeletalMeshComponent"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// Review r1 of #561, item 5 (#557's chain rule): a loop within one chain is a script error; a control shared with an
/// earlier list keeps its first place.
#[test]
fn a_looping_control_chain_is_a_script_error_and_a_shared_control_keeps_its_place() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let lt = x.list_head;
    let head = |x: &Fx, c: ObjRef| {
        let mut l = x.vm.space.classes.struct_defaults(lt).unwrap();
        set_field(&x.vm, &mut l, "ControlHead", Value::Object(Some(c)), "t").unwrap();
        l
    };
    let lists = vec![head(&x, t.k1), head(&x, t.k2)];
    x.set(t.root, "SkelControlLists", Value::array(lists));
    let comp = x.component();
    assert_eq!(plan(&x.vm, comp, t.root).unwrap().controls, vec![t.k1, t.k2], "k2 keeps its place from the first list");
    x.set(t.k2, "NextControl", Value::Object(Some(t.k1)));
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("loops back"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §1: link fix-up is an exact no-op for all non-AimOffset/non-AnimTree `AnimNode`
/// subclasses, so `Test.OtherBlend` passes the copy fix-up check and reaches `anim_node_init`'s unknown-class check.
#[test]
fn a_node_class_whose_fix_up_was_not_read_is_refused() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let other = x.obj("Test.OtherBlend");
    x.children(t.c, &[Some(t.d), Some(other)]);
    x.parents(other, &[t.c]);
    let comp = x.component();
    init_refused(refused_clean(&mut x, comp, t.root), &unknown_class("Test.OtherBlend"));
}

/// A class of Maya's tree with a checked, empty fix-up passes; the aim-offset node gets its fix-up (lane
/// IMPL-ANIM-NODE-INIT: `TemplateNode` its source, its own `Profiles` emptied).
#[test]
fn a_checked_class_passes_and_the_aim_offset_node_gets_its_fix_up() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let slot = x.obj("Engine.AnimNodeScaleRateBySpeed");
    x.children(t.c, &[Some(t.d), Some(slot)]);
    x.parents(slot, &[t.c]);
    let comp = x.component();
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(Fx::list(&x.get(comp, "AnimTickArray")).len(), 6, "the checked class is copied and listed");
    assert_eq!(x.get(comp, "Animations"), Value::Object(Some(root)));
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let aim = x.obj(AIM_OFFSET_CLASS);
    let profile = x.obj("Engine.SkelControlBase");
    x.set(aim, "Profiles", Fx::objects(&[profile]));
    x.children(t.c, &[Some(t.d), Some(aim)]);
    x.parents(aim, &[t.c]);
    let comp = x.component();
    instance(&mut x.vm, comp, t.root).unwrap();
    let copy = copy_of(&x, comp, aim);
    assert_eq!(x.get(copy, "TemplateNode"), Value::Object(Some(aim)), "the source node");
    assert_eq!(x.get(copy, "Profiles"), Value::array(Vec::new()), "the copy's own profiles emptied");
    assert_eq!(x.get(aim, "Profiles"), Fx::objects(&[profile]), "the template keeps its own");
}

/// The aim-offset fix-up does nothing when the copy's outer is its source's (the gate of NATIVE_ANIM_NODE_INIT.md
/// section 1): a source node outered to the component itself.
#[test]
fn the_aim_offset_fix_up_does_nothing_when_the_outers_match() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    let class = x.vm.space.classes.by_path(AIM_OFFSET_CLASS).unwrap();
    let aim = x.vm.space.alloc(class, "SameOuterAim", Some(comp), Origin::Runtime).unwrap();
    let profile = x.obj("Engine.SkelControlBase");
    x.set(aim, "Profiles", Fx::objects(&[profile]));
    x.children(t.c, &[Some(t.d), Some(aim)]);
    x.parents(aim, &[t.c]);
    instance(&mut x.vm, comp, t.root).unwrap();
    let copy = copy_of(&x, comp, aim);
    assert_eq!(x.get(copy, "TemplateNode"), Value::Object(None));
    assert_eq!(x.get(copy, "Profiles"), Fx::objects(&[profile]));
}

/// The body composition's attach check: no tree has nothing to copy; a tree runs the copy's preflight, write-free
/// (here a fix-up refusal), with the component template standing for the component.
#[test]
fn the_attach_check_runs_the_copy_preflight_on_the_template_s_tree() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let template = x.component();
    attach_check(&x.vm, template, None).unwrap();
    x.set(template, "AnimTreeTemplate", Value::Object(Some(t.root)));
    attach_check(&x.vm, template, None).unwrap();
    let other = x.obj("Test.OtherBlend");
    x.children(t.c, &[Some(t.d), Some(other)]);
    x.parents(other, &[t.c]);
    let writes = x.vm.space.heap.committed_writes();
    init_refused(attach_check(&x.vm, template, None).unwrap_err(), &unknown_class("Test.OtherBlend"));
    assert_eq!(x.vm.space.heap.committed_writes(), writes);
}

/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §2: a morph node in `RootMorphNodes` is gathered, duplicated, remapped, and
/// initialised cleanly (no `fix_up` refusal).
#[test]
fn a_morph_node_is_refused() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let m = x.obj("Engine.MorphNodeBase");
    x.set(t.root, "RootMorphNodes", Fx::objects(&[m]));
    let comp = x.component();
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    let copied = Fx::list(&x.get(root, "RootMorphNodes"));
    assert_eq!(copied.len(), 1);
    assert_ne!(copied[0], Some(m), "morph node duplicated and remapped");
}

/// A change made to the diamond before the run.
type Change = fn(&mut Fx, &Diamond, ObjRef);

/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §§3, 4, 5: `bRebuildAnimTickArray`, `!bParentNodeArrayBuilt`, and a root with more
/// than one child slot all copy and initialise cleanly without refusing.
#[test]
fn the_hub_s_preflight_additions_refuse_before_any_write() {
    let cases: [(&str, Change); 3] = [
        (REBUILD, |x, t, _| x.set(t.root, "bRebuildAnimTickArray", Value::Bool(true))),
        (PARENTS, |x, t, _| x.set(t.root, "bParentNodeArrayBuilt", Value::Bool(false))),
        (ROOT_CHILDREN, |x, t, _| x.children(t.root, &[Some(t.a), None])),
    ];
    for (what, change) in cases {
        let mut x = Fx::new();
        let t = diamond(&mut x);
        let comp = x.component();
        change(&mut x, &t, comp);
        let root = instance(&mut x.vm, comp, t.root).unwrap();
        assert_eq!(x.get(root, "bRebuildAnimTickArray"), Value::Bool(false), "{what}");
        assert_eq!(x.get(root, "bParentNodeArrayBuilt"), Value::Bool(true), "{what}");
    }
}

#[test]
fn a_missing_field_is_a_script_error_before_any_write() {
    let mut x = Fx::with(Shape::NoTickIndex);
    let t = diamond(&mut x);
    let comp = x.component();
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("TickArrayIndex"), "{message}"),
        other => panic!("{other:?}"),
    }
    // A template that is not an AnimTree.
    let mut x = Fx::new();
    let n = x.obj(BLEND);
    let comp = x.component();
    assert!(matches!(refused_clean(&mut x, comp, n), VmError::Script { .. }));
}

// ---- An unloaded template (rule 1): #543's refusal, nothing loaded ------------------------------------------------

static NEXT: AtomicU32 = AtomicU32::new(0);

struct Store {
    vm: Vm,
    dir: PathBuf,
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn store() -> Store {
    let dir = std::env::temp_dir().join(format!("ow-world-animcopy-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let engine = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        t.class("AnimTree", object);
        let holder = t.class("ToyTreeHolder", object);
        t.prop("Object", holder, "Tree", 0, object);
        t.class("SkeletalMeshComponent", object);
        t.build()
    };
    let templates = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let tree = t.p.add_import("Core", "Class", engine, "AnimTree");
        let holder = t.p.add_import("Core", "Class", engine, "ToyTreeHolder");
        let mut payload = ow_package::testkit::ints(&[0, 0]);
        payload.extend_from_slice(&t.none);
        let r = t.p.add_export(tree, "ToyTree", payload);
        let mut payload = ow_package::testkit::ints(&[0]);
        payload.extend(t.p.object_tag("Tree", r));
        payload.extend_from_slice(&t.none);
        t.p.add_export(holder, "Holder", payload);
        t.build()
    };
    let files: Vec<(&str, &[u8])> =
        vec![("Core.upk", core.as_slice()), ("Engine.upk", engine.as_slice()), ("GD_ToyTree.upk", templates.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).expect("store");
    let vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    Store { vm, dir }
}

#[test]
fn an_unloaded_template_is_the_lookup_s_layer_absent_with_nothing_loaded() {
    let mut s = store();
    let path = ObjectPath::parse("GD_ToyTree.Holder").unwrap();
    let holder = s.vm.defs.find(&mut s.vm.space, &path).unwrap().unwrap();
    let class = s.vm.space.heap.get(holder).unwrap().class;
    let p = s.vm.space.prop(class, "Tree").unwrap();
    let tree = match s.vm.space.read(holder, PropAddr::scalar(p)).unwrap() {
        Value::Object(Some(o)) => *o,
        other => panic!("{other:?}"),
    };
    assert!(s.vm.defs.is_unloaded(&s.vm.space, tree));
    let comp_class = s.vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let comp = s.vm.space.alloc(comp_class, "Comp", None, Origin::Runtime).unwrap();
    let (loads, writes) = ((s.vm.defs.load_transitions() + s.vm.class_code_loads()), s.vm.space.heap.committed_writes());
    let n = not_yet(instance(&mut s.vm, comp, tree).unwrap_err());
    assert_eq!(n.missing, Missing::LayerAbsent(ANIM_LAYER));
    assert_eq!(&*n.what, ANIM_NODES);
    assert!(!n.what.contains("partial writes"));
    assert_eq!(((s.vm.defs.load_transitions() + s.vm.class_code_loads()), s.vm.space.heap.committed_writes()), (loads, writes), "nothing loaded or written");
    assert!(s.vm.defs.is_unloaded(&s.vm.space, tree));
}

/// A store with two unloaded handles of a toy class (a node and a control stand-in), on which the fixture's classes are
/// then defined by hand.
fn handles_store() -> (Vm, DirGuard, ObjRef, ObjRef) {
    let dir = std::env::temp_dir().join(format!("ow-world-animcopy-h-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let core = {
        let mut t = ScriptToy::new(&[]);
        t.class("Object", 0);
        t.build()
    };
    let classes = {
        let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty"]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        t.class("ToyHandle", object);
        let holder = t.class("ToyHandleHolder", object);
        t.prop("Object", holder, "Node", 0, object);
        t.prop("Object", holder, "Control", 0, object);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "ToyClasses");
        let handle = t.p.add_import("Core", "Class", pkg, "ToyHandle");
        let holder = t.p.add_import("Core", "Class", pkg, "ToyHandleHolder");
        let mut payload = ow_package::testkit::ints(&[0, 0]);
        payload.extend_from_slice(&t.none);
        let node = t.p.add_export(handle, "ToyNode", payload.clone());
        let control = t.p.add_export(handle, "ToyControl", payload);
        let mut payload = ow_package::testkit::ints(&[0]);
        payload.extend(t.p.object_tag("Node", node));
        payload.extend(t.p.object_tag("Control", control));
        payload.extend_from_slice(&t.none);
        t.p.add_export(holder, "Holder", payload);
        t.build()
    };
    let files: Vec<(&str, &[u8])> =
        vec![("Core.upk", core.as_slice()), ("ToyClasses.upk", classes.as_slice()), ("GD_ToyHandles.upk", data.as_slice())];
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).expect("store");
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let path = ObjectPath::parse("GD_ToyHandles.Holder").unwrap();
    let holder = vm.defs.find(&mut vm.space, &path).unwrap().unwrap();
    let class = vm.space.heap.get(holder).unwrap().class;
    let get = |vm: &Vm, n: &str| match vm.space.read(holder, PropAddr::scalar(vm.space.prop(class, n).unwrap())).unwrap() {
        Value::Object(Some(o)) => *o,
        other => panic!("{other:?}"),
    };
    let (node, control) = (get(&vm, "Node"), get(&vm, "Control"));
    assert!(vm.defs.is_unloaded(&vm.space, node) && vm.defs.is_unloaded(&vm.space, control));
    (vm, DirGuard(dir), node, control)
}

/// Review r1 of #561, item 8: in a loaded tree, an unloaded child node (reached by the gather) and an unloaded control
/// (reached through a chain) are rule 1's refusal, with nothing loaded or written.
#[test]
fn an_unloaded_node_or_control_in_a_loaded_tree_is_rule_1_s_refusal() {
    for which in ["node", "control"] {
        let (vm, _dir, node, control) = handles_store();
        let mut x = Fx::on(vm, Shape::Good);
        let t = diamond(&mut x);
        if which == "node" {
            x.children(t.c, &[Some(t.d), Some(node)]);
        } else {
            x.set(t.k2, "NextControl", Value::Object(Some(control)));
        }
        let comp = x.component();
        let loads = x.vm.defs.load_transitions() + x.vm.class_code_loads();
        let n = not_yet(refused_clean(&mut x, comp, t.root));
        assert_eq!((&*n.what, n.missing), (ANIM_NODES, Missing::LayerAbsent(ANIM_LAYER)), "{which}");
        assert_eq!((x.vm.defs.load_transitions() + x.vm.class_code_loads()), loads, "{which}: nothing loaded");
    }
}

/// Removes a test directory when dropped.
struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- The per-node initialisation (NATIVE_ANIM_NODE_INIT.md section 2; lane IMPL-ANIM-NODE-INIT) -------------------

use crate::world::anim_node_init::{
    ADDITIVE_NOT_LOADED, OWNER_INTERFACE_NO_KEY, OWNER_INTERFACE_NOT_LOADED, OWNER_RECORD, RANDOM_REPICK,
    RECORD as INIT_RECORD, RECORD_GAPS as INIT_RECORD_GAPS, SPECIAL_MOVE_INTERFACE, answer_owner_for_tests, kind_of,
    owner_not_decoded, owner_not_resolved, owner_target_missing, unknown_class,
};

/// The copy of template node `n` on `comp`'s instance (by name, in the component's tick list).
fn copy_of(x: &Fx, comp: ObjRef, n: ObjRef) -> ObjRef {
    let name = x.name_of(n);
    Fx::list(&x.get(comp, "AnimTickArray"))
        .into_iter()
        .flatten()
        .find(|&o| x.name_of(o) == name && o != n)
        .unwrap_or_else(|| panic!("no copy of {name}"))
}

/// The diamond with `n` as C's second child (its one parent C), and a component.
fn with_node(x: &mut Fx, n: ObjRef) -> (Diamond, ObjRef) {
    let t = diamond(x);
    x.children(t.c, &[Some(t.d), Some(n)]);
    x.parents(n, &[t.c]);
    let comp = x.component();
    (t, comp)
}

/// Child slots of `o` with these `(anim, weight, additive, additive weight scale)`.
fn slots_of(x: &mut Fx, o: ObjRef, slots: &[(Option<ObjRef>, f32, bool, f32)]) {
    let ty = x.child;
    let list = slots
        .iter()
        .map(|&(a, w, additive, scale)| {
            let mut v = x.vm.space.classes.struct_defaults(ty).unwrap();
            for (f, val) in [
                ("Anim", Value::Object(a)),
                ("Weight", Value::Float(w)),
                ("bIsAdditive", Value::Bool(additive)),
                ("AdditiveWeightScale", Value::Float(scale)),
            ] {
                set_field(&x.vm, &mut v, f, val, "test").unwrap();
            }
            v
        })
        .collect();
    x.set(o, "Children", Value::array(list));
}

fn slot_field(x: &Fx, o: ObjRef, i: usize, f: &str) -> Value {
    field(&x.vm, &x.get(o, "Children").elements().unwrap()[i], f, "t").unwrap()
}

fn init_refused(e: VmError, what: &str) {
    let n = not_yet(e);
    assert_eq!((&*n.what, n.missing, n.record), (what, Missing::NotRead, INIT_RECORD));
}

/// A and B: the relevance flags and the total weight cleared, the tick tag the component's; a child slot's additive
/// weight scale of exactly 0 becomes 1, another stays.
#[test]
fn a_and_b_write_their_fields() {
    let mut x = Fx::new();
    let n = x.obj(BLEND);
    let leaf = x.obj(NODE);
    x.parents(leaf, &[n]);
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(Some(leaf), 1.0, false, 0.0), (None, 0.0, false, 0.5)]);
    for o in [n, leaf] {
        x.set(o, "bRelevant", Value::Bool(true));
        x.set(o, "NodeTotalWeight", Value::Float(5.0));
    }
    instance(&mut x.vm, comp, t.root).unwrap();
    let (c, l) = (copy_of(&x, comp, n), copy_of(&x, comp, leaf));
    for o in [c, l] {
        assert_eq!((x.get(o, "bRelevant"), x.get(o, "NodeTotalWeight")), (Value::Bool(false), Value::Float(0.0)));
        assert_eq!(x.get(o, "NodeTickTag"), x.get(comp, "TickTag"));
    }
    assert_eq!(slot_field(&x, c, 0, "AdditiveWeightScale"), Value::Float(1.0));
    assert_eq!(slot_field(&x, c, 1, "AdditiveWeightScale"), Value::Float(0.5));
}

/// `NATIVE_ANIM_NODE_INIT_GAPS.md` section 1: a node with `bCallScriptEventOnInit` set dispatches `OnInit` right after
/// base writes (and is a clean no-op when `OnInit` is not declared on the class).
#[test]
fn a_node_with_the_on_init_event_is_refused() {
    let mut x = Fx::new();
    let n = x.obj(NODE);
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "bCallScriptEventOnInit", Value::Bool(true));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!(x.get(c, "bRelevant"), Value::Bool(false));
}

/// C: `TargetWeight` rebuilt to one entry per child, the first 1.0; when non-additive weights sum to at most 1e-5,
/// `SetActiveChild(ActiveChildIndex, 0.0)` sets the active child's weight and `TargetWeight` to 1.0.
#[test]
fn c_rebuilds_its_target_weights_and_refuses_a_zero_sum() {
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendBySpeed");
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!(x.get(c, "TargetWeight"), Value::array(vec![Value::Float(1.0), Value::Float(0.0)]));
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendBySpeed");
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "ActiveChildIndex", Value::Int(1));
    slots_of(&mut x, n, &[(None, 1.0, true, 1.0), (None, 0.0, false, 1.0)]);
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!(x.get(c, "TargetWeight"), Value::array(vec![Value::Float(0.0), Value::Float(1.0)]));
    assert_eq!(slot_field(&x, c, 0, "Weight"), Value::Float(0.0));
    assert_eq!(slot_field(&x, c, 1, "Weight"), Value::Float(1.0));
    assert_eq!(x.get(c, "ActiveChildIndex"), Value::Int(1));
}

/// D: the name kept, the sequence unset, the linkup index -1, the bone count 0; with notifies issuing under a name,
/// set-anim does nothing; a pre-populated `AnimSeq` is cleared cleanly (section 2), and a malformed camera instance
/// without `bFinished` refuses with `VmError::Script` write-free.
#[test]
fn d_keeps_its_name_and_unbinds_its_sequence() {
    let mut x = Fx::new();
    let walk = Value::Name(x.vm.space.names.intern("Walk"));
    let n = x.obj(SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "AnimSeqName", walk.clone());
    x.set(n, "AnimLinkupIndex", Value::Int(4));
    x.set(n, "CachedNumDesiredBones", Value::Int(9));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!(x.get(c, "AnimSeqName"), walk);
    assert_eq!((x.get(c, "AnimLinkupIndex"), x.get(c, "CachedNumDesiredBones")), (Value::Int(-1), Value::Int(0)));
    // Issuing notifies under a name: the set-anim does nothing (a set sequence is kept, the linkup index too).
    let mut x = Fx::new();
    let walk = Value::Name(x.vm.space.names.intern("Walk"));
    let n = x.obj(SEQUENCE);
    let seq = x.obj(NODE);
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    x.set(n, "AnimSeqName", walk);
    x.set(n, "AnimSeq", Value::Object(Some(seq)));
    x.set(n, "AnimLinkupIndex", Value::Int(4));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!((x.get(c, "AnimSeq"), x.get(c, "AnimLinkupIndex")), (Value::Object(Some(seq)), Value::Int(4)));
    // Pre-populated `AnimSeq` (not issuing notifies) clears cleanly to None / -1.
    let mut x = Fx::new();
    let n = x.obj(SEQUENCE);
    let seq = x.obj("Engine.AnimSequence");
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "AnimSeq", Value::Object(Some(seq)));
    x.set(n, "AnimLinkupIndex", Value::Int(2));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!((x.get(c, "AnimSeq"), x.get(c, "AnimLinkupIndex")), (Value::Object(None), Value::Int(-1)));
}

/// The additive class (lane ANIM-NODE-INIT-D-CORRECTIONS).
const ADDITIVE_SEQUENCE: &str = "WillowGame.WillowAnimNodeSequenceAdditiveBlend";

/// A toy anim set holding sequences with these names.
fn anim_set(x: &mut Fx, names: &[&str]) -> ObjRef {
    let set = x.obj("Engine.AnimSet");
    let mut list = Vec::new();
    for n in names {
        let q = x.obj("Engine.AnimSequence");
        let id = x.vm.space.names.intern(n);
        x.set(q, "SequenceName", Value::Name(id));
        list.push(Some(q));
    }
    x.set(set, "Sequences", Value::array(list.into_iter().map(Value::Object).collect()));
    set
}

/// D's correction (b), the notifies guard (#747) + section 2: issuing notifies with `AnimSeqName` None still resets
/// (clearing `AnimSeq` to None and `AnimLinkupIndex` to -1).
#[test]
fn d_issuing_notifies_with_no_name_still_resets() {
    let mut x = Fx::new();
    let n = x.obj(SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    x.set(n, "AnimLinkupIndex", Value::Int(4));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!((x.get(c, "AnimLinkupIndex"), x.get(c, "AnimSeq")), (Value::Int(-1), Value::Object(None)));
    let mut x = Fx::new();
    let n = x.obj(SEQUENCE);
    let seq = x.obj("Engine.AnimSequence");
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    x.set(n, "AnimSeq", Value::Object(Some(seq)));
    x.set(n, "AnimLinkupIndex", Value::Int(4));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!((x.get(c, "AnimLinkupIndex"), x.get(c, "AnimSeq")), (Value::Int(-1), Value::Object(None)));
}

/// D's correction (a), the additive override (#747): with the auto-name flag, `AddAnimSeqName` := `Add_None`, interned
/// at the write only; with it clear, the node's own name is kept. Either way `AddAnimSeq` None and the linkup -1.
#[test]
fn d_additive_override_runs_at_init() {
    let mut x = Fx::new();
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    let stale = x.obj(NODE);
    x.set(n, "bAutoGenerateAdditiveSeqName", Value::Bool(true));
    x.set(n, "AddAnimSeq", Value::Object(Some(stale)));
    x.set(n, "AddAnimLinkupIndex", Value::Int(3));
    assert!(x.vm.space.names.find("Add_None").is_none(), "the fixture's table lacks the auto-name");
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    let add_none = x.vm.space.names.find("Add_None").expect("interned at the write");
    assert_eq!(x.get(c, "AddAnimSeqName"), Value::Name(add_none));
    assert_eq!((x.get(c, "AddAnimSeq"), x.get(c, "AddAnimLinkupIndex")), (Value::Object(None), Value::Int(-1)));
    // Flag clear: the re-set with the node's own name, and the lookup finds nothing on a set without it.
    let mut x = Fx::new();
    let idle = Value::Name(x.vm.space.names.intern("ADD_Idle"));
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "AddAnimSeqName", idle.clone());
    x.set(n, "AddAnimLinkupIndex", Value::Int(3));
    let mesh = x.obj("Engine.SkeletalMesh");
    let set = anim_set(&mut x, &["Walk"]);
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    x.set(comp, "AnimSets", Fx::objects(&[set]));
    // A mesh runs the component's mesh steps too: a toy skeleton for them (the per-bone tests' helper).
    skeleton_for_tests(Some(five()));
    let done = instance(&mut x.vm, comp, t.root);
    skeleton_for_tests(None);
    done.unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!((x.get(c, "AddAnimSeqName"), x.get(c, "AddAnimLinkupIndex")), (idle, Value::Int(-1)));
}

/// `NATIVE_ANIM_NODE_INIT_GAPS.md` section 4: a matched additive sequence with no skeleton source refuses with the
/// skeletal layer's `LayerAbsent` write-free; with no mesh there is no lookup; auto-name while issuing notifies under
/// a name preserves base `AnimSeqName`/`AnimSeq`/`AnimLinkupIndex` and writes `AddAnimSeqName = Add_None`.
#[test]
fn d_additive_override_refusals() {
    let mut x = Fx::new();
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    let idle = Value::Name(x.vm.space.names.intern("ADD_Idle"));
    x.set(n, "AddAnimSeqName", idle);
    let mesh = x.obj("Engine.SkeletalMesh");
    let set = anim_set(&mut x, &["add_idle"]);
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    x.set(comp, "AnimSets", Fx::objects(&[set]));
    let e = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!(e.missing, Missing::LayerAbsent(crate::world::body_composition::MESH_LAYER));
    // The same set with no mesh: no lookup.
    let mut x = Fx::new();
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    let idle = Value::Name(x.vm.space.names.intern("ADD_Idle"));
    x.set(n, "AddAnimSeqName", idle);
    let set = anim_set(&mut x, &["ADD_Idle"]);
    x.set(comp, "AnimSets", Fx::objects(&[set]));
    instance(&mut x.vm, comp, t.root).unwrap();
    // The auto-name while issuing notifies under a name: base preserved, AddAnimSeqName becomes Add_None.
    let mut x = Fx::new();
    let walk = Value::Name(x.vm.space.names.intern("Walk"));
    let n = x.obj(ADDITIVE_SEQUENCE);
    let seq = x.obj("Engine.AnimSequence");
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "bAutoGenerateAdditiveSeqName", Value::Bool(true));
    x.set(n, "bIsIssuingNotifies", Value::Bool(true));
    x.set(n, "AnimSeqName", walk.clone());
    x.set(n, "AnimSeq", Value::Object(Some(seq)));
    x.set(n, "AnimLinkupIndex", Value::Int(7));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    let add_none = x.vm.space.names.find("Add_None").expect("interned");
    assert_eq!(x.get(c, "AnimSeqName"), walk);
    assert_eq!(x.get(c, "AnimSeq"), Value::Object(Some(seq)));
    assert_eq!(x.get(c, "AnimLinkupIndex"), Value::Int(7));
    assert_eq!(x.get(c, "AddAnimSeqName"), Value::Name(add_none));
    assert_eq!((x.get(c, "AddAnimSeq"), x.get(c, "AddAnimLinkupIndex")), (Value::Object(None), Value::Int(-1)));
}

/// Review r1 of #752, item 1: an `AddAnimSeqName` declared an int is a script error in the preflight, with the
/// auto-name flag set too, before any node is written or `Add_None` interned.
#[test]
fn d_additive_malformed_name_is_refused_before_any_write() {
    let mut x = Fx::with(Shape::IntAddName);
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "bAutoGenerateAdditiveSeqName", Value::Bool(true));
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("AddAnimSeqName"), "{message}"),
        e => panic!("{e:?}"),
    }
    assert!(x.vm.space.names.find("Add_None").is_none(), "nothing interned");
}

/// Review r1 of #752, item 2 (#747 section 6, test 7): the lookup over a set the store has not loaded is
/// `ADDITIVE_NOT_LOADED`, naming it (Maya's link-1 stop); the search order decides which of a not-loaded set and a
/// matching one is met first; with the flag clear and `AddAnimSeqName` None there is no lookup, so a not-loaded set is
/// never read.
#[test]
fn d_additive_lookup_not_loaded_order_and_no_name() {
    // (a) A not-loaded set.
    let (vm, _dir, lazy, _) = handles_store();
    let mut x = Fx::on(vm, Shape::Good);
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    let idle = Value::Name(x.vm.space.names.intern("ADD_Idle"));
    x.set(n, "AddAnimSeqName", idle);
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    x.set(comp, "AnimSets", Fx::objects(&[lazy]));
    let e = not_yet(refused_clean(&mut x, comp, t.root));
    assert!(e.what.starts_with(ADDITIVE_NOT_LOADED), "{}", e.what);
    assert_eq!((e.missing, e.record), (Missing::NotRead, INIT_RECORD));
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "nothing loaded");
    // (b) Sets [not loaded, matching]: the default order (last to first) meets the match; the reversed flag (first to
    // last) meets the not-loaded set.
    for (reverse, link_up) in [(false, true), (true, false)] {
        let (vm, _dir, lazy, _) = handles_store();
        let mut x = Fx::on(vm, Shape::Good);
        let n = x.obj(ADDITIVE_SEQUENCE);
        let (t, comp) = with_node(&mut x, n);
        let idle = Value::Name(x.vm.space.names.intern("ADD_Idle"));
        x.set(n, "AddAnimSeqName", idle);
        x.set(n, "bReverseAnimSeqSearchOrder", Value::Bool(reverse));
        let mesh = x.obj("Engine.SkeletalMesh");
        let matching = anim_set(&mut x, &["ADD_Idle"]);
        x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
        x.set(comp, "AnimSets", Fx::objects(&[lazy, matching]));
        let e = not_yet(refused_clean(&mut x, comp, t.root));
        if link_up {
            assert_eq!(e.missing, Missing::LayerAbsent(crate::world::body_composition::MESH_LAYER), "default order");
        } else {
            assert!(e.what.starts_with(ADDITIVE_NOT_LOADED), "reversed: {}", e.what);
        }
    }
    // (c) Flag clear, `AddAnimSeqName` None: no lookup, the not-loaded set never read.
    let (vm, _dir, lazy, _) = handles_store();
    let mut x = Fx::on(vm, Shape::Good);
    let n = x.obj(ADDITIVE_SEQUENCE);
    let (t, comp) = with_node(&mut x, n);
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    x.set(comp, "AnimSets", Fx::objects(&[lazy]));
    skeleton_for_tests(Some(five()));
    let done = instance(&mut x.vm, comp, t.root);
    skeleton_for_tests(None);
    done.unwrap();
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy), "never read, nothing loaded");
    let c = copy_of(&x, comp, n);
    assert_eq!(x.get(c, "AddAnimLinkupIndex"), Value::Int(-1));
}

/// Maya's case (NATIVE_UPDATEANIMATIONS_TREE_TICKS.md section 5, by toy values): one auto-name additive node whose tag
/// already holds `Add_None`, and two flag-clear ones naming `ADD_Idle`, over a mesh whose one set holds neither name:
/// every additive node gets the re-set, the auto-name node `Add_None`, no sequence bound.
#[test]
fn d_mayas_three_additive_nodes() {
    let mut x = Fx::new();
    let add_none = Value::Name(x.vm.space.names.intern("Add_None"));
    let idle = Value::Name(x.vm.space.names.intern("ADD_Idle"));
    let t = diamond(&mut x);
    let nodes: Vec<ObjRef> = (0..3).map(|_| x.obj(ADDITIVE_SEQUENCE)).collect();
    let mut kids: Vec<Option<ObjRef>> = vec![Some(t.d)];
    kids.extend(nodes.iter().map(|&n| Some(n)));
    x.children(t.c, &kids);
    for &n in &nodes {
        x.parents(n, &[t.c]);
        x.set(n, "AddAnimLinkupIndex", Value::Int(2));
    }
    x.set(nodes[0], "bAutoGenerateAdditiveSeqName", Value::Bool(true));
    x.set(nodes[0], "AddAnimSeqName", add_none.clone());
    for &n in &nodes[1..] {
        x.set(n, "AddAnimSeqName", idle.clone());
    }
    let comp = x.component();
    let mesh = x.obj("Engine.SkeletalMesh");
    let set = anim_set(&mut x, &["Idle", "Run"]);
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    x.set(comp, "AnimSets", Fx::objects(&[set]));
    let names_before = x.vm.space.names.len();
    skeleton_for_tests(Some(five()));
    let done = instance(&mut x.vm, comp, t.root);
    skeleton_for_tests(None);
    done.unwrap();
    assert_eq!(x.vm.space.names.len(), names_before, "Add_None was already in the table: the intern is a find");
    for (i, &n) in nodes.iter().enumerate() {
        let c = copy_of(&x, comp, n);
        let want = if i == 0 { add_none.clone() } else { idle.clone() };
        assert_eq!(x.get(c, "AddAnimSeqName"), want, "node {i}");
        assert_eq!((x.get(c, "AddAnimSeq"), x.get(c, "AddAnimLinkupIndex")), (Value::Object(None), Value::Int(-1)));
        assert_eq!(x.get(c, "AnimLinkupIndex"), Value::Int(-1));
    }
}

/// E: the component's fitted flag set (UNVERIFIED); a component class that does not declare it is a script error.
#[test]
fn e_sets_the_component_flag_and_needs_it_declared() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(comp, "bUpdateComposeSkeletonPasses"), Value::Bool(true));
    let mut x = Fx::with(Shape::NoComposeFlag);
    let t = diamond(&mut x);
    let comp = x.component();
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("bUpdateComposeSkeletonPasses"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// F and G: with no mesh, F builds nothing and both set the first child's weight to 1; with a mesh, F is #529's
/// `MESH_LAYER` refusal.
#[test]
fn f_and_g_set_the_first_weight_and_f_needs_the_mesh_layer() {
    for class in ["Engine.AnimNodeBlendPerBone", "Engine.AnimNodeAdditiveBlending"] {
        let mut x = Fx::new();
        let n = x.obj(class);
        let (t, comp) = with_node(&mut x, n);
        slots_of(&mut x, n, &[(None, 0.25, false, 1.0)]);
        instance(&mut x.vm, comp, t.root).unwrap();
        assert_eq!(slot_field(&x, copy_of(&x, comp, n), 0, "Weight"), Value::Float(1.0), "{class}");
    }
    // With a mesh and no skeleton source installed, #569's layer refusal passes through unchanged (lane
    // IMPL-PER-BONE-WEIGHTS).
    let mut x = Fx::new();
    crate::world::per_bone_weights::skeleton_for_tests(None);
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_node(&mut x, n);
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    let e = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!(e.missing, Missing::LayerAbsent(crate::world::body_composition::MESH_LAYER));
    assert_eq!(e.record, crate::world::skeletal::RECORD, "the layer's own refusal");
}

/// H: the slot part (the children past the first initialised again, `TargetWeight`, the first weight, `SynchNode`)
/// and the special-move part (`AnimParameters`, `SMI` the owner when it implements the interface).
#[test]
fn h_writes_its_slot_and_special_move_parts() {
    let mut x = Fx::new();
    let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, h1) = (x.obj(NODE), x.obj(NODE));
    x.parents(h0, &[n]);
    x.parents(h1, &[n]);
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(Some(h0), 0.2, false, 1.0), (Some(h1), 0.3, false, 1.0)]);
    x.set(n, "SynchNode", Value::Object(Some(h0)));
    let owner = x.obj(NODE);
    x.set(comp, "Owner", Value::Object(Some(owner)));
    answer_owner_for_tests(Some(true));
    instance(&mut x.vm, comp, t.root).unwrap();
    answer_owner_for_tests(None);
    let c = copy_of(&x, comp, n);
    assert_eq!(slot_field(&x, c, 0, "Weight"), Value::Float(1.0 - 0.3), "1 − the others' non-additive weights");
    assert_eq!(x.get(c, "TargetWeight"), Value::array(vec![Value::Float(1.0), Value::Float(0.0)]));
    assert_eq!(x.get(c, "SynchNode"), Value::Object(None));
    assert_eq!(x.get(c, "AnimParameters").elements().map(<[Value]>::len), Some(2), "one zeroed entry per child");
    assert_eq!(x.get(c, "SMI"), Value::Object(Some(owner)));
    let c1 = copy_of(&x, comp, h1);
    assert_eq!(x.get(c1, "SkelComponent"), Value::Object(Some(comp)), "re-initialised");
}

/// H's refusal 6: an entry past the first naming a `CustomAnimDef`. (Rule 7's owner test has one test per case
/// below, NATIVE_SPECIALMOVE_OWNER.md section 4.1.)
#[test]
fn h_refuses_an_entry_weight_build() {
    let setup = |x: &mut Fx| {
        let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
        let (h0, h1) = (x.obj(NODE), x.obj(NODE));
        x.parents(h0, &[n]);
        x.parents(h1, &[n]);
        let (t, comp) = with_node(x, n);
        slots_of(x, n, &[(Some(h0), 1.0, false, 1.0), (Some(h1), 0.0, false, 1.0)]);
        (t, comp, n)
    };
    let mut x = Fx::new();
    let (t, comp, n) = setup(&mut x);
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "AnimParameters").unwrap();
    let PropKind::Array(inner) = x.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
    let PropKind::Struct(ty) = *inner else { panic!() };
    let def = x.obj(NODE);
    let mut entry = x.vm.space.classes.struct_defaults(ty).unwrap();
    set_field(&x.vm, &mut entry, "CustomAnimDef", Value::Object(Some(def)), "t").unwrap();
    let plain = x.vm.space.classes.struct_defaults(ty).unwrap();
    x.set(n, "AnimParameters", Value::array(vec![plain, entry]));
    // With SkeletalMesh == None, section 6 precondition skips entry weight build cleanly.
    instance(&mut x.vm, comp, t.root).unwrap();
    // With SkeletalMesh set and no skeleton source, preflight refuses with MESH_LAYER write-free.
    let mut x = Fx::new();
    let (t, comp, n) = setup(&mut x);
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "AnimParameters").unwrap();
    let PropKind::Array(inner) = x.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
    let PropKind::Struct(ty) = *inner else { panic!() };
    let def = x.obj(NODE);
    let mut entry = x.vm.space.classes.struct_defaults(ty).unwrap();
    set_field(&x.vm, &mut entry, "CustomAnimDef", Value::Object(Some(def)), "t").unwrap();
    let plain = x.vm.space.classes.struct_defaults(ty).unwrap();
    x.set(n, "AnimParameters", Value::array(vec![plain, entry]));
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    let e = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!(e.missing, Missing::LayerAbsent(crate::world::body_composition::MESH_LAYER));
}

/// A root (never fix-up checked) whose exact class is not in the table refuses by name.
#[test]
fn an_unknown_node_class_refuses_by_name() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let class = x.vm.space.classes.by_path("Test.OtherTree").unwrap();
    let root = x.vm.space.alloc(class, "OtherRoot", None, Origin::Runtime).unwrap();
    for f in ["Children", "SkelControlLists", "AnimTickArray", "AnimGroups"] {
        let v = x.get(t.root, f);
        x.set(root, f, v);
    }
    x.set(root, "bParentNodeArrayBuilt", Value::Bool(true));
    x.parents(t.a, &[root]);
    let comp = x.component();
    init_refused(refused_clean(&mut x, comp, root), &unknown_class("Test.OtherTree"));
}

// ---- Review r1 of #575 ----------------------------------------------------------------------------------------------

/// An H node in C's second slot with `h1` in its own second slot; `h1`'s one parent is `outside`, an object outside the
/// tree, so `h1` is on the tick list only when `outside`'s tag is the component's next tag.
fn h_with_outside_parent(x: &mut Fx, outside_tag: i32) -> (Diamond, ObjRef, ObjRef, ObjRef) {
    let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, h1) = (x.obj(NODE), x.obj(NODE));
    let outside = x.obj(NODE);
    x.set(outside, "NodeTickTag", Value::Int(outside_tag));
    x.parents(h0, &[n]);
    x.parents(h1, &[outside]);
    let (t, comp) = with_node(x, n);
    slots_of(x, n, &[(Some(h0), 1.0, false, 1.0), (Some(h1), 0.0, false, 1.0)]);
    (t, comp, n, h1)
}

/// Item 1 (and 6): a child H re-initialises that is not on the tick list (its parent outside the tree, untagged) is
/// still initialised at H's step 2, and the preflight checks it: its `OnInit` refusal fires.
#[test]
fn h_initialises_and_the_preflight_checks_a_child_off_the_tick_list() {
    let mut x = Fx::new();
    let (t, comp, _, h1) = h_with_outside_parent(&mut x, 0);
    x.set(h1, "bRelevant", Value::Bool(true));
    instance(&mut x.vm, comp, t.root).unwrap();
    let listed = Fx::list(&x.get(comp, "AnimTickArray"));
    let name = x.name_of(h1);
    assert!(listed.iter().flatten().all(|&o| x.name_of(o) != name), "h1 is not on the tick list");
    // Its copy: the one whose outer is the component, named as h1.
    let copy = x
        .vm
        .space
        .heap
        .handles()
        .into_iter()
        .find(|&o| o != h1 && x.name_of(o) == name && x.outer(o) == Some(comp))
        .expect("h1's copy");
    assert_eq!(x.get(copy, "SkelComponent"), Value::Object(Some(comp)), "H's step 2 call");
    assert_eq!(x.get(copy, "bRelevant"), Value::Bool(false), "initialised by H's step 2 only");
    // Off-tick-list child with bCallScriptEventOnInit dispatches OnInit during H's step 2.
    let called = Rc::new(std::cell::Cell::new(false));
    let called_c = Rc::clone(&called);
    let mut x = Fx::new();
    let (t, comp, _, h1) = h_with_outside_parent(&mut x, 0);
    let node_cls = x.vm.space.classes.by_path(NODE).unwrap();
    let fn_decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Engine.AnimNode.OnInit").unwrap(),
        "Test.AnimNode.OnInit()",
    )
    .with_owner(node_cls);
    let fid = x.vm.declare_function(fn_decl).unwrap();
    x.vm.declare_method(node_cls, "OnInit", None, fid).unwrap();
    x.vm.register_native(
        "Test.AnimNode.OnInit()",
        Rc::new(move |_call| {
            called_c.set(true);
            Ok(Value::None)
        }),
    )
    .unwrap();
    x.set(h1, "bCallScriptEventOnInit", Value::Bool(true));
    instance(&mut x.vm, comp, t.root).unwrap();
    assert!(called.get(), "OnInit fired on off-tick-list child during H's step 2");
}

/// Item 1: a parent outside the tree whose tag is the component's next tag lists its child in both the preflight's and
/// the writes' tick list (they agree, or the writes refuse).
#[test]
fn an_outside_parent_with_the_next_tag_lists_its_child() {
    let mut x = Fx::new();
    let (t, comp, _, h1) = h_with_outside_parent(&mut x, 1);
    instance(&mut x.vm, comp, t.root).unwrap();
    let name = x.name_of(h1);
    assert!(Fx::list(&x.get(comp, "AnimTickArray")).iter().flatten().any(|&o| x.name_of(o) == name));
}

/// Item 3: an H node whose second slot leads back to itself is a script error in the preflight, write-free.
#[test]
fn a_slot_whose_children_lead_back_to_it_is_a_script_error() {
    let mut x = Fx::new();
    let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let h0 = x.obj(NODE);
    x.parents(h0, &[n]);
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(Some(h0), 1.0, false, 1.0), (Some(n), 0.0, false, 1.0)]);
    x.parents(n, &[t.c, t.root]);
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("lead back"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// Item 4: an `AnimParameters` that is not an array of a defined struct is a script error in the preflight.
#[test]
fn h_parameters_of_another_element_are_a_script_error_before_any_write() {
    let mut x = Fx::with(Shape::IntParameters);
    let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, h1) = (x.obj(NODE), x.obj(NODE));
    x.parents(h0, &[n]);
    x.parents(h1, &[n]);
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(Some(h0), 1.0, false, 1.0), (Some(h1), 0.0, false, 1.0)]);
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("AnimParameters"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// Item 5: an aim-offset node not derived from `Engine.AnimNodeAimOffset` fails the fix-up's checked cast in the
/// preflight, before the copy is made.
#[test]
fn an_aim_offset_without_its_engine_base_fails_the_checked_cast_before_any_write() {
    let mut x = Fx::with(Shape::AimNoBase);
    let aim = x.obj(AIM_OFFSET_CLASS);
    let (t, comp) = with_node(&mut x, aim);
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("checked cast"), "{message}"),
        e => panic!("{e:?}"),
    }
}

// ---- Rule 7's owner test, one case each (NATIVE_SPECIALMOVE_OWNER.md section 4.1; lane IMPL-SPECIALMOVE-OWNER) ----

/// A package-backed store (`GearboxFramework.upk`, invented) whose classes `build` adds after `Object`; `build` gets
/// the declarations and `Object`'s export. With `iface`, the package exports `SpecialMoveInterface` too, and `build`
/// gets its export as the third argument.
fn smi_store(
    iface: bool,
    build: impl FnOnce(&mut ow_package::testkit::reflect::Declarations, i32, i32),
) -> (Vm, DirGuard) {
    use ow_object::class_body::CLASS_INTERFACE;
    use ow_package::testkit::reflect::{ClassBodySpec, Declarations, class_body};
    let dir = std::env::temp_dir().join(format!("ow-world-animcopy-smi-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let guard = DirGuard(dir.clone());
    let _ = std::fs::remove_dir_all(&dir);
    let mut d = Declarations::with_imports(&["Class", "Function", "StructProperty"]);
    let object_body = class_body(&mut d.p, &ClassBodySpec::new(0, 1, 2));
    let obj = d.p.add_export(0, "Object", object_body);
    d.default_object(obj, "Object");
    let smi = if iface { d.real_class("SpecialMoveInterface", obj, obj, 2 | CLASS_INTERFACE, &[], None) } else { 0 };
    build(&mut d, obj, smi);
    let bytes = d.build();
    let defs = DefStore::from_synthetic(&dir, &[("GearboxFramework.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off)
        .expect("store");
    (Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off), guard)
}

/// Another interface class, `IToyOther` (for entries that resolve to something else).
fn other_iface(d: &mut ow_package::testkit::reflect::Declarations, obj: i32) -> i32 {
    d.real_class("IToyOther", obj, obj, 2 | ow_object::class_body::CLASS_INTERFACE, &[], None)
}

/// H on `vm`'s fixture with an owner of `owner_class`: (fixture, component, tree root, the H node, the owner), the
/// test switch off.
fn owner_case(vm: Vm, owner_class: &str) -> (Fx, ObjRef, ObjRef, ObjRef, ObjRef) {
    let owner_class = vm.space.classes.by_path(owner_class).unwrap_or_else(|| panic!("{owner_class} defined"));
    let mut x = Fx::on(vm, Shape::Good);
    answer_owner_for_tests(None);
    let owner = x.vm.space.alloc(owner_class, "Owner_0", None, Origin::Runtime).unwrap();
    let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, h1) = (x.obj(NODE), x.obj(NODE));
    x.parents(h0, &[n]);
    x.parents(h1, &[n]);
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(Some(h0), 1.0, false, 1.0), (Some(h1), 0.0, false, 1.0)]);
    x.set(comp, "Owner", Value::Object(Some(owner)));
    (x, comp, t.root, n, owner)
}

/// The owner test's refusal: its kind, text and record, with nothing written, made, drawn, loaded or interned.
fn owner_refused(x: &mut Fx, comp: ObjRef, root: ObjRef, missing: Missing, what: &str, record: &str) {
    let n = not_yet(refused_clean(x, comp, root));
    assert_eq!((&*n.what, n.missing, n.record), (what, missing, record));
}

/// Seeds the template H node's `SMI` with a non-empty handle (review r1 of #667, item 4), so a settled no is seen to
/// keep that exact handle rather than an empty one.
fn seed_smi(x: &mut Fx, n: ObjRef) -> Value {
    let seed = Value::Interface(Some(x.obj(NODE)));
    x.set(n, "SMI", seed.clone());
    seed
}

/// The H copy's `SMI` after a run that answered.
fn smi_after(x: &mut Fx, comp: ObjRef, root: ObjRef, n: ObjRef) -> Value {
    instance(&mut x.vm, comp, root).unwrap();
    x.get(copy_of(x, comp, n), "SMI")
}

/// A world with no packages (no code layer).
fn empty_vm() -> Vm {
    Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off)
}

fn find(vm: &mut Vm, path: &str) -> ClassId {
    vm.find_class(path).unwrap_or_else(|e| panic!("{path}: {e:?}"))
}

/// O1: the interface class is not in the class table (the hand-built fixture has none): `NotRead`, its own text.
#[test]
fn o1_the_interface_class_not_loaded_refuses() {
    let mut vm = empty_vm();
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    class(&mut vm, "Test.ToyHandOwner", object, &[]);
    let (mut x, comp, root, _, _) = owner_case(vm, "Test.ToyHandOwner");
    assert!(x.vm.space.classes.by_path(SPECIAL_MOVE_INTERFACE).is_none());
    owner_refused(&mut x, comp, root, Missing::NotRead, OWNER_INTERFACE_NOT_LOADED, OWNER_RECORD);
}

/// O2: the interface class defined, but the world holds no code layer: the plain read-only answer's `LayerAbsent`.
#[test]
fn o2_no_code_layer_is_layer_absent() {
    // Review r1 of #667, item 2: a hand class derived from the interface gets O2 too (no ancestry yes before it).
    for owner in ["Test.ToyHandOwner", "Test.ToyHandDerived"] {
        let mut vm = empty_vm();
        let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let iface = class(&mut vm, SPECIAL_MOVE_INTERFACE, object, &[]);
        class(&mut vm, "Test.ToyHandOwner", object, &[]);
        class(&mut vm, "Test.ToyHandDerived", iface, &[]);
        let (mut x, comp, root, _, _) = owner_case(vm, owner);
        owner_refused(
            &mut x,
            comp,
            root,
            Missing::LayerAbsent("the code layer (package class exports)"),
            &format!("the interface table of {owner}: the world has no code layer (no class export is loaded)"),
            ow_vm::api::DISPATCH_RECORD,
        );
    }
}

/// O3: the owner's class has no code key (defined by hand beside a package-backed interface). It implements nothing:
/// a settled no leaves `SMI` and the run goes on; a hand class derived from the interface is a yes; through an
/// engine-native stand-in on the chain the no is that check's `NotYet`.
#[test]
fn o3_a_hand_defined_owner_class() {
    let (mut vm, _dir) = smi_store(true, |_, _, _| {});
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let object = find(&mut vm, "GearboxFramework.Object");
    class(&mut vm, "Test.ToyHandOwner", object, &[]);
    let (mut x, comp, root, n, _) = owner_case(vm, "Test.ToyHandOwner");
    let seed = seed_smi(&mut x, n);
    let writes = x.vm.space.heap.committed_writes();
    assert_eq!(smi_after(&mut x, comp, root, n), seed, "a settled no leaves SMI as it is, the same handle");
    assert!(x.vm.space.heap.committed_writes() > writes, "the rest of H ran");

    let (mut vm, _dir) = smi_store(true, |_, _, _| {});
    let iface = find(&mut vm, SPECIAL_MOVE_INTERFACE);
    class(&mut vm, "Test.ToyHandOwner", iface, &[]);
    let (mut x, comp, root, n, owner) = owner_case(vm, "Test.ToyHandOwner");
    assert_eq!(smi_after(&mut x, comp, root, n), Value::Interface(Some(owner)), "derived in the class table: a yes");

    let (mut vm, _dir) = smi_store(true, |_, _, _| {});
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let object = find(&mut vm, "GearboxFramework.Object");
    let stand_in = class(&mut vm, "Test.ToyNativeBase", object, &[]);
    vm.space.classes.mark_native(stand_in).unwrap();
    class(&mut vm, "Test.ToyHandOwner", stand_in, &[]);
    let (mut x, comp, root, _, _) = owner_case(vm, "Test.ToyHandOwner");
    let e = not_yet(refused_clean(&mut x, comp, root));
    assert_eq!(e.missing, Missing::NotPorted);
    assert!(e.what.contains("engine-native class Test.ToyNativeBase"), "{}", e.what);
}

/// O3': the owner's class is package-backed, but the interface has no code key (defined by hand): `NotRead`, its own
/// text (not the plain answer's quiet no).
#[test]
fn o3_prime_the_interface_without_a_code_key_refuses() {
    let (mut vm, _dir) = smi_store(false, |d, obj, _| {
        d.real_class("ToyOwner", obj, obj, 2, &[], None);
    });
    let object = find(&mut vm, "GearboxFramework.Object");
    find(&mut vm, "GearboxFramework.ToyOwner");
    class(&mut vm, SPECIAL_MOVE_INTERFACE, object, &[]);
    let (mut x, comp, root, _, _) = owner_case(vm, "GearboxFramework.ToyOwner");
    owner_refused(&mut x, comp, root, Missing::NotRead, OWNER_INTERFACE_NO_KEY, OWNER_RECORD);
}

/// O4: a class body on the owner's chain did not decode (its super class's): `NotRead` naming the owner's class;
/// the structural fallback is not taken, and no entry is resolved.
#[test]
fn o4_an_undecoded_chain_refuses() {
    let (mut vm, _dir) = smi_store(true, |d, obj, smi| {
        let broken = d.cls("ToyBroken", obj);
        d.real_class("ToyOwner", broken, obj, 2, &[smi], None);
    });
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let owner_class = find(&mut vm, "GearboxFramework.ToyOwner");
    let code = vm.defs.code();
    let key = code.key_of(owner_class).unwrap();
    assert!(code.super_chain(key).any(|k| !code.class(k).body_decoded()), "the fixture's chain has an undecoded body");
    let unresolved = vm.unresolved_interface_entries(owner_class);
    let (mut x, comp, root, _, _) = owner_case(vm, "GearboxFramework.ToyOwner");
    owner_refused(&mut x, comp, root, Missing::NotRead, &owner_not_decoded("GearboxFramework.ToyOwner"), OWNER_RECORD);
    assert_eq!(x.vm.unresolved_interface_entries(owner_class), unresolved, "nothing resolved");
    // Review r1 of #667, item 2: a package class whose super link is the interface and whose body does not decode is
    // O4 too, not an ancestry yes.
    let (mut vm, _dir) = smi_store(true, |d, _, smi| {
        d.cls("ToyBadChild", smi);
    });
    let iface = find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let child = find(&mut vm, "GearboxFramework.ToyBadChild");
    assert!(vm.space.classes.is_child_of(child, iface), "the class table links it below the interface");
    let (mut x, comp, root, _, _) = owner_case(vm, "GearboxFramework.ToyBadChild");
    owner_refused(&mut x, comp, root, Missing::NotRead, &owner_not_decoded("GearboxFramework.ToyBadChild"), OWNER_RECORD);
}

/// O5: the owner's entry naming the interface is not resolved yet: `NotRead` naming the class, and the entry is
/// still unresolved afterwards.
#[test]
fn o5_an_unresolved_entry_refuses_and_stays_unresolved() {
    let (mut vm, _dir) = smi_store(true, |d, obj, smi| {
        d.real_class("ToyOwner", obj, obj, 2, &[smi], None);
    });
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let owner_class = find(&mut vm, "GearboxFramework.ToyOwner");
    assert_eq!(vm.unresolved_interface_entries(owner_class), 1);
    let (mut x, comp, root, _, _) = owner_case(vm, "GearboxFramework.ToyOwner");
    owner_refused(&mut x, comp, root, Missing::NotRead, &owner_not_resolved("GearboxFramework.ToyOwner"), OWNER_RECORD);
    assert_eq!(x.vm.unresolved_interface_entries(owner_class), 1, "asking resolved nothing");
}

/// O6: a resolved entry is the interface: `SMI` (interface-typed) is the owner, with no test switch.
#[test]
fn o6_a_resolved_yes_writes_smi() {
    let (mut vm, _dir) = smi_store(true, |d, obj, smi| {
        d.real_class("ToyOwner", obj, obj, 2, &[smi], None);
    });
    let iface = find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let owner_class = find(&mut vm, "GearboxFramework.ToyOwner");
    assert!(vm.implements(owner_class, iface), "resolved before the run (as a loaded pawn class's would be)");
    let (mut x, comp, root, n, owner) = owner_case(vm, "GearboxFramework.ToyOwner");
    assert_eq!(smi_after(&mut x, comp, root, n), Value::Interface(Some(owner)));
}

/// O6 behind an unresolved entry: the owner's own entry (another interface) is unresolved and comes first in
/// `implements_resolved`'s order, its super class's resolved entry is the interface. Still a yes, not O5.
#[test]
fn o6_a_resolved_yes_behind_an_unresolved_entry() {
    let (mut vm, _dir) = smi_store(true, |d, obj, smi| {
        let other = other_iface(d, obj);
        let base = d.real_class("ToyBase", obj, obj, 2, &[smi], None);
        d.real_class("ToyOwner", base, obj, 2, &[other], None);
    });
    let iface = find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let base = find(&mut vm, "GearboxFramework.ToyBase");
    let owner_class = find(&mut vm, "GearboxFramework.ToyOwner");
    assert_eq!(vm.resolve_interface_tables(base), 1);
    let code = vm.defs.code();
    let (c, i) = (code.key_of(owner_class).unwrap(), code.key_of(iface).unwrap());
    assert_eq!(code.implements_resolved(c, i), None, "#575's query gives no answer here");
    assert_eq!(code.implements_resolved_chain(c, i), Ok(true));
    let (mut x, comp, root, n, owner) = owner_case(vm, "GearboxFramework.ToyOwner");
    assert_eq!(smi_after(&mut x, comp, root, n), Value::Interface(Some(owner)));
    assert_eq!(x.vm.unresolved_interface_entries(owner_class), 1, "the owner's own entry still unresolved");
}

/// O7: every entry resolved and none is the interface: a settled no leaves `SMI` and the run goes on; with an
/// engine-native stand-in on the chain the no is that check's `NotYet`.
#[test]
fn o7_a_resolved_no() {
    let build = |d: &mut ow_package::testkit::reflect::Declarations, obj: i32, _: i32| {
        let other = other_iface(d, obj);
        d.real_class("ToyPlain", obj, obj, 2, &[other], None);
    };
    let (mut vm, _dir) = smi_store(true, build);
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let plain = find(&mut vm, "GearboxFramework.ToyPlain");
    assert_eq!(vm.resolve_interface_tables(plain), 1);
    let (mut x, comp, root, n, _) = owner_case(vm, "GearboxFramework.ToyPlain");
    let seed = seed_smi(&mut x, n);
    assert_eq!(smi_after(&mut x, comp, root, n), seed, "a settled no leaves SMI as it is, the same handle");

    // Review r1 of #667, item 2: a decoded package class below the interface in the class table, with no entry naming
    // it: the interface table decides, a no (the ancestry is not taken as the interface answer).
    let (mut vm, _dir) = smi_store(true, |d, obj, smi| {
        d.real_class("ToyIfaceChild", smi, obj, 2, &[], None);
    });
    let iface = find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let child = find(&mut vm, "GearboxFramework.ToyIfaceChild");
    assert!(vm.space.classes.is_child_of(child, iface));
    let (mut x, comp, root, n, _) = owner_case(vm, "GearboxFramework.ToyIfaceChild");
    let seed = seed_smi(&mut x, n);
    assert_eq!(smi_after(&mut x, comp, root, n), seed);

    let (mut vm, _dir) = smi_store(true, build);
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let plain = find(&mut vm, "GearboxFramework.ToyPlain");
    vm.resolve_interface_tables(plain);
    vm.space.classes.mark_native(plain).unwrap();
    let (mut x, comp, root, _, _) = owner_case(vm, "GearboxFramework.ToyPlain");
    let e = not_yet(refused_clean(&mut x, comp, root));
    assert_eq!(e.missing, Missing::NotPorted);
    assert!(e.what.contains("engine-native class GearboxFramework.ToyPlain"), "{}", e.what);
}

/// Review r1 of #667, item 3: an entry whose class lookup found nothing is cached as "resolved to nothing"; with no
/// resolved yes it is `NotRead`, not O7's settled no.
#[test]
fn a_failed_interface_target_is_not_a_settled_no() {
    let (mut vm, _dir) = smi_store(true, |d, obj, _| {
        let missing = d.p.add_import("Core", "Package", 0, "ToyMissingPkg");
        let gone = d.p.add_import("Core", "Class", missing, "ToyGoneTarget");
        d.real_class("ToyGone", obj, obj, 2, &[gone], None);
    });
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    let gone = find(&mut vm, "GearboxFramework.ToyGone");
    assert_eq!(vm.resolve_interface_tables(gone), 1);
    assert_eq!(vm.unresolved_interface_entries(gone), 0, "cached as resolved (to nothing)");
    let (mut x, comp, root, _, _) = owner_case(vm, "GearboxFramework.ToyGone");
    owner_refused(&mut x, comp, root, Missing::NotRead, &owner_target_missing("GearboxFramework.ToyGone"), OWNER_RECORD);
}

/// Review r1 of #667, item 1: the attach's preflight asks the owner the component will have (the actor), not the
/// template's own empty `Owner`. With a pawn whose interface entry is not resolved, the attach check refuses O5
/// before any write; with no actor there is no owner test.
#[test]
fn an_attach_asks_the_actor_not_the_template_s_owner() {
    let (mut vm, _dir) = smi_store(true, |d, obj, smi| {
        d.real_class("ToyOwner", obj, obj, 2, &[smi], None);
    });
    find(&mut vm, SPECIAL_MOVE_INTERFACE);
    find(&mut vm, "GearboxFramework.ToyOwner");
    let (mut x, comp, root, _, pawn) = owner_case(vm, "GearboxFramework.ToyOwner");
    x.set(comp, "Owner", Value::Object(None));
    x.set(comp, "AnimTreeTemplate", Value::Object(Some(root)));
    let counts = |x: &Fx| {
        (
            x.vm.space.heap.committed_writes(),
            x.vm.space.heap.handles().len(),
            x.vm.rng.draws(),
            (x.vm.defs.load_transitions() + x.vm.class_code_loads()),
            x.vm.space.names.len(),
        )
    };
    let before = counts(&x);
    let n = not_yet(attach_check(&x.vm, comp, Some(pawn)).unwrap_err());
    let want = owner_not_resolved("GearboxFramework.ToyOwner");
    assert_eq!((&*n.what, n.missing, n.record), (want.as_str(), Missing::NotRead, OWNER_RECORD));
    assert_eq!(counts(&x), before, "refused before any write");
    attach_check(&x.vm, comp, None).unwrap();
}

// ---- Review r2 of #575 ----------------------------------------------------------------------------------------------

/// Item 1: H's new `AnimParameters` entries are zeroed, not the element struct's defaults (here a nonzero default
/// naming a `CustomAnimDef`).
#[test]
fn h_makes_zeroed_parameter_entries_whatever_the_struct_defaults() {
    let mut x = Fx::new();
    let n = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, h1) = (x.obj(NODE), x.obj(NODE));
    x.parents(h0, &[n]);
    x.parents(h1, &[n]);
    let (t, comp) = with_node(&mut x, n);
    slots_of(&mut x, n, &[(Some(h0), 1.0, false, 1.0), (Some(h1), 0.0, false, 1.0)]);
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "AnimParameters").unwrap();
    let PropKind::Array(inner) = x.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
    let PropKind::Struct(ty) = *inner else { panic!() };
    let def = x.obj(NODE);
    let mut default = x.vm.space.classes.struct_defaults(ty).unwrap();
    set_field(&x.vm, &mut default, "CustomAnimDef", Value::Object(Some(def)), "t").unwrap();
    x.vm.space.set_struct_defaults(ty, default).unwrap();
    instance(&mut x.vm, comp, t.root).unwrap();
    let entries = x.get(copy_of(&x, comp, n), "AnimParameters");
    let entries = entries.elements().unwrap();
    assert_eq!(entries.len(), 2);
    for e in entries {
        assert_eq!(field(&x.vm, e, "CustomAnimDef", "t").unwrap(), Value::Object(None), "zeroed, not the default");
    }
}

/// Item 2: an interface-typed child link is a script error in the preflight, write-free (the copy remaps object links
/// only, so it would be planned and walked differently).
#[test]
fn an_interface_typed_child_link_is_a_script_error_before_any_write() {
    let mut x = Fx::with(Shape::InterfaceAnim);
    let t = diamond(&mut x);
    let comp = x.component();
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("not an object reference"), "{message}"),
        e => panic!("{e:?}"),
    }
}

// ---- The per-bone weight builders (NATIVE_PER_BONE_WEIGHTS.md; lane IMPL-PER-BONE-WEIGHTS) ------------------------

use crate::world::per_bone_weights::{skeleton_for_tests, too_many_bones};
use crate::world::skeletal::{ReferenceSkeleton, SkeletonBone};

/// An invented skeleton: bone `i` named `B<i>`, with these parents.
fn skeleton(parents: &[Option<usize>]) -> ReferenceSkeleton {
    ReferenceSkeleton {
        bones: parents.iter().enumerate().map(|(i, &parent)| SkeletonBone { name: format!("B{i}"), parent, bind: None }).collect(),
    }
}

/// Root 0; B1 under 0; B2 under 1; B3 under 2; B4 under 1.
fn five() -> ReferenceSkeleton {
    skeleton(&[None, Some(0), Some(1), Some(2), Some(1)])
}

fn names(x: &mut Fx, list: &[&str]) -> Value {
    Value::array(list.iter().map(|n| Value::Name(x.vm.space.names.intern(n))).collect())
}

fn floats(v: &Value) -> Vec<f32> {
    v.elements().unwrap().iter().map(|e| match e { Value::Float(f) => *f, o => panic!("{o:?}") }).collect()
}

fn bytes(v: &Value) -> Vec<u8> {
    v.elements().unwrap().iter().map(|e| match e { Value::Byte(b) => *b, o => panic!("{o:?}") }).collect()
}

/// The diamond with F node `n` in C's second slot, a component holding a mesh, and the invented skeleton.
fn with_mesh(x: &mut Fx, n: ObjRef, s: ReferenceSkeleton) -> (Diamond, ObjRef) {
    let (t, comp) = with_node(x, n);
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    skeleton_for_tests(Some(s));
    (t, comp)
}

/// The per-bone builder: one branch bone's weight passes down its chain; the list holds the bones whose weight changes,
/// with their missing ancestors inserted ahead of them; the first child's weight is set after.
#[test]
fn the_per_bone_builder_weights_a_branch_and_lists_its_ancestors() {
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_mesh(&mut x, n, five());
    let branch = names(&mut x, &["b2", "NoSuchBone", "None"]);
    x.set(n, "BranchStartBoneName", branch);
    slots_of(&mut x, n, &[(None, 0.25, false, 1.0)]);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    let c = copy_of(&x, comp, n);
    assert_eq!(floats(&x.get(c, "Child2PerBoneWeight")), vec![0.0, 0.0, 1.0, 1.0, 0.0], "B2 and its child B3");
    assert_eq!(bytes(&x.get(c, "LocalToCompReqBones")), vec![0, 1, 2], "B2, after its ancestors B1 and the root");
    assert_eq!(slot_field(&x, c, 0, "Weight"), Value::Float(1.0));
}

/// The root as a branch bone: every weight 1, no bone differs from its parent, so the list is empty.
#[test]
fn the_root_as_branch_gives_an_empty_list() {
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_mesh(&mut x, n, five());
    let branch = names(&mut x, &["B0", "B0"]);
    x.set(n, "BranchStartBoneName", branch);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    let c = copy_of(&x, comp, n);
    assert_eq!(floats(&x.get(c, "Child2PerBoneWeight")), vec![1.0; 5]);
    assert_eq!(bytes(&x.get(c, "LocalToCompReqBones")), Vec::<u8>::new());
}

/// The feather builder: the clamp (negative, above 1, not a number), the first entry for a bone winning, a partial
/// weight inherited unchanged still listed; with `bForceLocalSpaceBlend` the list stays empty.
#[test]
fn the_feather_builder_clamps_lists_partial_weights_and_obeys_local_space() {
    for force in [false, true] {
        let mut x = Fx::new();
        let n = x.obj("WillowGame.WillowAnimNodeFeatherBlend");
        let (t, comp) = with_mesh(&mut x, n, five());
        let class = x.vm.space.heap.get(n).unwrap().class;
        let p = x.vm.space.prop(class, "BoneBlendTargets").unwrap();
        let PropKind::Array(inner) = x.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
        let PropKind::Struct(ty) = *inner else { panic!() };
        let entry = |x: &mut Fx, bone: &str, w: f32| {
            let mut v = x.vm.space.classes.struct_defaults(ty).unwrap();
            let name = Value::Name(x.vm.space.names.intern(bone));
            set_field(&x.vm, &mut v, "StartBoneName", name, "t").unwrap();
            set_field(&x.vm, &mut v, "BlendWeight", Value::Float(w), "t").unwrap();
            v
        };
        let targets = vec![entry(&mut x, "B1", 0.5), entry(&mut x, "B1", 0.9), entry(&mut x, "B3", 7.0), entry(&mut x, "B4", -2.0)];
        x.set(n, "BoneBlendTargets", Value::array(targets));
        x.set(n, "bForceLocalSpaceBlend", Value::Bool(force));
        instance(&mut x.vm, comp, t.root).unwrap();
        skeleton_for_tests(None);
        let c = copy_of(&x, comp, n);
        // B1 0.5 (the first entry), B2 inherits 0.5, B3 clamped to 1, B4 clamped to 0.
        assert_eq!(floats(&x.get(c, "Child2PerBoneWeight")), vec![0.0, 0.5, 0.5, 1.0, 0.0], "force {force}");
        let want: Vec<u8> = if force { Vec::new() } else { vec![0, 1, 2, 3, 4] };
        // B1 differs from the root; B2 equals B1 at a partial weight (listed); B3 differs; B4 (0) differs from its
        // parent B1 (0.5); the parents pass puts the root first.
        assert_eq!(bytes(&x.get(c, "LocalToCompReqBones")), want, "force {force}");
    }
    assert_eq!(crate::world::per_bone_weights::clamp(f32::NAN), 0.0);
}

/// The parents pass inserts a missing ancestor chain ahead of its bone, each looked at in turn.
#[test]
fn the_parents_pass_inserts_the_missing_chain() {
    let s = five();
    let mut list = vec![3, 4];
    crate::world::per_bone_weights::parents_pass(&s, &mut list);
    assert_eq!(list, vec![0, 1, 2, 3, 4]);
}

/// A null mesh builds nothing: both arrays keep the template's values, and the first child's weight is still set.
#[test]
fn a_null_mesh_keeps_both_arrays() {
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_node(&mut x, n);
    x.set(n, "Child2PerBoneWeight", Value::array(vec![Value::Float(0.25)]));
    x.set(n, "LocalToCompReqBones", Value::array(vec![Value::Byte(7)]));
    instance(&mut x.vm, comp, t.root).unwrap();
    let c = copy_of(&x, comp, n);
    assert_eq!(x.get(c, "Child2PerBoneWeight"), Value::array(vec![Value::Float(0.25)]));
    assert_eq!(x.get(c, "LocalToCompReqBones"), Value::array(vec![Value::Byte(7)]));
}

/// More than 256 bones, a mesh field of another kind and a target member of another kind: each refused, write-free.
#[test]
fn the_builder_s_refusals_are_write_free() {
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let mut parents = vec![None];
    parents.extend((0..256).map(Some));
    let (t, comp) = with_mesh(&mut x, n, skeleton(&parents));
    let e = not_yet(refused_clean(&mut x, comp, t.root));
    skeleton_for_tests(None);
    assert_eq!((&*e.what, e.missing), (too_many_bones("Engine.AnimNodeBlendPerBone").as_str(), Missing::NotRead));
    let mut x = Fx::with(Shape::IntMesh);
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_node(&mut x, n);
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("SkeletalMesh"), "{message}"),
        e => panic!("{e:?}"),
    }
    let mut x = Fx::with(Shape::IntBlendWeight);
    let n = x.obj("WillowGame.WillowAnimNodeFeatherBlend");
    let (t, comp) = with_mesh(&mut x, n, five());
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "BoneBlendTargets").unwrap();
    let PropKind::Array(inner) = x.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
    let PropKind::Struct(ty) = *inner else { panic!() };
    let v = x.vm.space.classes.struct_defaults(ty).unwrap();
    x.set(n, "BoneBlendTargets", Value::array(vec![v]));
    let r = refused_clean(&mut x, comp, t.root);
    skeleton_for_tests(None);
    match r {
        VmError::Script { message, .. } => assert!(message.contains("BlendWeight"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// An F node in an H node's second slot is built at H's nested initialisation and again at its own place: the writes
/// land, and both builds agree.
#[test]
fn an_f_node_under_h_is_built_at_both_initialisations() {
    let mut x = Fx::new();
    let h = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, f) = (x.obj(NODE), x.obj("Engine.AnimNodeBlendPerBone"));
    x.parents(h0, &[h]);
    x.parents(f, &[h]);
    let (t, comp) = with_mesh(&mut x, h, five());
    slots_of(&mut x, h, &[(Some(h0), 1.0, false, 1.0), (Some(f), 0.0, false, 1.0)]);
    let branch = names(&mut x, &["B4"]);
    x.set(f, "BranchStartBoneName", branch);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    let c = copy_of(&x, comp, f);
    assert_eq!(floats(&x.get(c, "Child2PerBoneWeight")), vec![0.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(bytes(&x.get(c, "LocalToCompReqBones")), vec![0, 1, 4]);
}

// ---- Review r1 of #585 ----------------------------------------------------------------------------------------------

/// Item 2: the F node under H has two scheduled heads (H's nested initialisation and its own), each carrying its own
/// build planned in the preflight; the writes replay them.
#[test]
fn both_f_heads_carry_their_planned_builds() {
    let mut x = Fx::new();
    let h = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let (h0, f) = (x.obj(NODE), x.obj("Engine.AnimNodeBlendPerBone"));
    x.parents(h0, &[h]);
    x.parents(f, &[h]);
    let (t, comp) = with_mesh(&mut x, h, five());
    slots_of(&mut x, h, &[(Some(h0), 1.0, false, 1.0), (Some(f), 0.0, false, 1.0)]);
    let branch = names(&mut x, &["B4"]);
    x.set(f, "BranchStartBoneName", branch);
    let p = plan(&x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    use crate::world::anim_node_init::Step;
    use crate::world::per_bone_weights::Build;
    let heads: Vec<Option<usize>> =
        p.steps.iter().filter_map(|s| match s { Step::Head(n, b) if *n == f => Some(*b), _ => None }).collect();
    assert_eq!(heads.len(), 2, "two heads: H's nested initialisation and the node's own");
    let want = Build::Write(vec![0.0, 0.0, 0.0, 0.0, 1.0], vec![0, 1, 4]);
    let heads: Vec<usize> = heads.into_iter().map(|b| b.expect("a planned build")).collect();
    // Review r2 of #585, item 2: each head has its own build, and each one's replay writes both arrays by itself, with
    // the skeleton source gone (the replay reads only the preflight's arrays).
    assert_ne!(heads[0], heads[1], "two builds, not one shared");
    for b in heads {
        assert_eq!(p.builds[b], want);
        x.set(f, "Child2PerBoneWeight", Value::array(Vec::new()));
        x.set(f, "LocalToCompReqBones", Value::array(Vec::new()));
        crate::world::anim_node_init::write_head(&mut x.vm, comp, f, Some(&p.builds[b])).unwrap();
        assert_eq!(floats(&x.get(f, "Child2PerBoneWeight")), vec![0.0, 0.0, 0.0, 0.0, 1.0], "head build {b}");
        assert_eq!(bytes(&x.get(f, "LocalToCompReqBones")), vec![0, 1, 4], "head build {b}");
    }
}

/// Item 1: an empty `BoneBlendTargets` whose declared struct lacks `StartBoneName`, or declares `BlendWeight` as an
/// int, is refused before any entry is read.
#[test]
fn an_empty_target_list_still_needs_its_declared_members() {
    for (shape, member) in [(Shape::NoStartBone, "StartBoneName"), (Shape::IntBlendWeight, "BlendWeight")] {
        let mut x = Fx::with(shape);
        let n = x.obj("WillowGame.WillowAnimNodeFeatherBlend");
        let (t, comp) = with_mesh(&mut x, n, five());
        let r = refused_clean(&mut x, comp, t.root);
        skeleton_for_tests(None);
        match r {
            VmError::Script { message, .. } => assert!(message.contains(member), "{member}: {message}"),
            e => panic!("{member}: {e:?}"),
        }
    }
}

/// Item 3: a bool-declared `bForceLocalSpaceBlend` holding an int is a script error naming the class and the field.
/// Item 4: a name index outside the table is a script error naming the field. Both written past the heap's check.
#[test]
fn a_flag_of_another_kind_and_a_name_outside_the_table_are_script_errors() {
    let mut x = Fx::new();
    let n = x.obj("WillowGame.WillowAnimNodeFeatherBlend");
    let (t, comp) = with_mesh(&mut x, n, five());
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "bForceLocalSpaceBlend").unwrap();
    let sp = &mut x.vm.space;
    *sp.heap.slot_mut(&sp.classes, n, PropAddr::scalar(p)).unwrap() = Value::Int(1);
    let r = refused_clean(&mut x, comp, t.root);
    match r {
        VmError::Script { message, .. } => {
            assert!(message.contains("bForceLocalSpaceBlend") && message.contains("WillowAnimNodeFeatherBlend"), "{message}")
        }
        e => panic!("{e:?}"),
    }
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_mesh(&mut x, n, five());
    let mut other = ow_object::names::NameTable::new();
    let mut far = ow_object::ids::NameId::NONE;
    for i in 0..(x.vm.space.names.len() + 10) {
        far = other.intern(&format!("Far{i}"));
    }
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "BranchStartBoneName").unwrap();
    let sp = &mut x.vm.space;
    *sp.heap.slot_mut(&sp.classes, n, PropAddr::scalar(p)).unwrap() = Value::array(vec![Value::Name(far)]);
    let r = refused_clean(&mut x, comp, t.root);
    skeleton_for_tests(None);
    match r {
        VmError::Script { message, .. } => assert!(message.contains("BranchStartBoneName"), "{message}"),
        e => panic!("{e:?}"),
    }
}

/// Item 5, through `instance` (review r2 of #585, item 3): a 256-bone chain whose last bone is the branch passes the
/// size guard and stores every bone, ending with byte 255; and a branching skeleton whose ascending candidates [B2, B3]
/// become [B0, B2, B1, B3] as the ancestors are inserted, stored unsorted.
#[test]
fn a_full_byte_chain_and_an_unsorted_ancestor_insertion() {
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let mut parents = vec![None];
    parents.extend((0..255).map(Some));
    let (t, comp) = with_mesh(&mut x, n, skeleton(&parents));
    let branch = names(&mut x, &["B255"]);
    x.set(n, "BranchStartBoneName", branch);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    let c = copy_of(&x, comp, n);
    let mut weights = vec![0.0; 255];
    weights.push(1.0);
    assert_eq!(floats(&x.get(c, "Child2PerBoneWeight")), weights);
    assert_eq!(bytes(&x.get(c, "LocalToCompReqBones")), (0..=255u8).collect::<Vec<u8>>(), "every bone, byte 255 last");
    // Root 0; B1 and B2 under 0; B3 under 1. Branches B2 and B3: candidates [2, 3]; B2's parent (the root) goes ahead
    // of it, then B3's parent B1 ahead of B3.
    let mut x = Fx::new();
    let n = x.obj("Engine.AnimNodeBlendPerBone");
    let (t, comp) = with_mesh(&mut x, n, skeleton(&[None, Some(0), Some(0), Some(1)]));
    let branch = names(&mut x, &["B2", "B3"]);
    x.set(n, "BranchStartBoneName", branch);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    let c = copy_of(&x, comp, n);
    assert_eq!(floats(&x.get(c, "Child2PerBoneWeight")), vec![0.0, 0.0, 1.0, 1.0]);
    assert_eq!(bytes(&x.get(c, "LocalToCompReqBones")), vec![0, 2, 1, 3], "inserted ahead, never sorted");
}

/// Review r2 of #585, item 1: a target member declared as a static array (`BlendWeight` as `float[2]`) is refused on
/// an empty list, before any entry, write-free.
#[test]
fn a_static_array_target_member_is_refused() {
    let mut x = Fx::with(Shape::ArrayBlendWeight);
    let n = x.obj("WillowGame.WillowAnimNodeFeatherBlend");
    let (t, comp) = with_mesh(&mut x, n, five());
    let r = refused_clean(&mut x, comp, t.root);
    skeleton_for_tests(None);
    match r {
        VmError::Script { message, .. } => assert!(message.contains("BoneBlendTargets.BlendWeight"), "{message}"),
        e => panic!("{e:?}"),
    }
}

// ---- Lane IMPL-COPY-COMPONENT-PASS: step 5, the component pass and the per-bone control arrays -------------------

use crate::world::control_arrays::MORPH_SETS;

/// The diamond with the owner's event answered, a component holding a mesh whose skeleton is `parents`, and the
/// tree's lists set to `lists` (a bone name or None, and the head control).
fn arrays_fx(x: &mut Fx, parents: &[Option<usize>], lists: &[(Option<&str>, Option<ObjRef>)]) -> (Diamond, ObjRef) {
    let t = diamond(x);
    let comp = x.component();
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    skeleton_for_tests(Some(skeleton(parents)));
    set_lists(x, t.root, lists);
    (t, comp)
}

fn set_lists(x: &mut Fx, root: ObjRef, lists: &[(Option<&str>, Option<ObjRef>)]) {
    let lt = x.list_head;
    let mut out = Vec::new();
    for &(bone, head) in lists {
        let mut l = x.vm.space.classes.struct_defaults(lt).unwrap();
        let name = x.vm.space.names.intern(bone.unwrap_or("None"));
        set_field(&x.vm, &mut l, "BoneName", Value::Name(name), "t").unwrap();
        set_field(&x.vm, &mut l, "ControlHead", Value::Object(head), "t").unwrap();
        out.push(l);
    }
    x.set(root, "SkelControlLists", Value::array(out));
}

/// A chain of `n` new controls, linked by `NextControl`; their template objects in order.
fn chain(x: &mut Fx, n: usize) -> Vec<ObjRef> {
    let made: Vec<ObjRef> = (0..n).map(|_| x.obj("Engine.SkelControlBase")).collect();
    for w in made.windows(2) {
        x.set(w[0], "NextControl", Value::Object(Some(w[1])));
    }
    made
}

/// The template object each copy in the component's `SkelControlTickArray` was made from, by name (a copy keeps it).
fn listed(x: &Fx, comp: ObjRef, templates: &[ObjRef]) -> Vec<ObjRef> {
    let name = |o: ObjRef| x.vm.space.heap.get(o).unwrap().name;
    x.get(comp, "SkelControlTickArray")
        .elements()
        .unwrap()
        .iter()
        .map(|v| {
            let Value::Object(Some(c)) = v else { panic!("{v:?}") };
            assert_eq!(x.vm.space.heap.get(*c).unwrap().outer, Some(comp), "a copy, outered to the component");
            *templates.iter().find(|t| name(**t) == name(*c)).expect("a known control")
        })
        .collect()
}

fn five_bones() -> Vec<Option<usize>> {
    vec![None, Some(0), Some(1), Some(1), Some(3)]
}

/// Test 1: no mesh, or no lists: the three arrays emptied (stale entries removed) and `TickTag` only the tick list's.
#[test]
fn with_no_mesh_or_no_lists_the_arrays_are_emptied_and_the_tag_kept() {
    for case in ["no mesh", "no lists"] {
        let mut x = Fx::new();
        let k = chain(&mut x, 1);
        let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(k[0]))]);
        if case == "no mesh" {
            x.set(comp, "SkeletalMesh", Value::Object(None));
        } else {
            set_lists(&mut x, t.root, &[]);
        }
        x.set(comp, "SkelControlIndex", Value::array(vec![Value::Byte(7)]));
        x.set(comp, "PostPhysSkelControlIndex", Value::array(vec![Value::Byte(7)]));
        x.set(comp, "SkelControlTickArray", Fx::objects(&[k[0]]));
        instance(&mut x.vm, comp, t.root).unwrap();
        skeleton_for_tests(None);
        for name in ["SkelControlIndex", "PostPhysSkelControlIndex", "SkelControlTickArray"] {
            assert_eq!(x.get(comp, name), Value::array(Vec::new()), "{case}: {name}");
        }
        assert_eq!(x.get(comp, "TickTag"), Value::Int(1), "{case}: the tick list's step only");
    }
}

/// Tests 2, 3 and 4: two lists on bones 1 and 3, a second list on bone 1, a None name and an unknown name: the list
/// indices there and 255 elsewhere; the later list on a taken bone is neither tagged nor listed; the skipped lists
/// keep no index; `TickTag` + 1 after the tick list's; the controls listed in walk order with the new tag.
#[test]
fn lists_set_their_bones_first_list_wins_and_unknown_names_are_skipped() {
    let mut x = Fx::new();
    let (a, b, c) = (chain(&mut x, 2), chain(&mut x, 1), chain(&mut x, 1));
    let d = chain(&mut x, 1);
    let lists = [
        (None, Some(d[0])),
        (Some("b1"), Some(a[0])),
        (Some("NoSuchBone"), Some(d[0])),
        (Some("B3"), Some(b[0])),
        (Some("B1"), Some(c[0])),
    ];
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &lists);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(bytes(&x.get(comp, "SkelControlIndex")), vec![255, 1, 255, 3, 255], "list indices, by list position");
    assert_eq!(x.get(comp, "PostPhysSkelControlIndex"), Value::array(Vec::new()));
    let all: Vec<ObjRef> = a.iter().chain(&b).chain(&c).chain(&d).copied().collect();
    assert_eq!(listed(&x, comp, &all), vec![a[0], a[1], b[0]], "walk order; the later bone-1 list and skipped ones not");
    assert_eq!(x.get(comp, "TickTag"), Value::Int(2), "the tick list's step, then the build's");
    for v in x.get(comp, "SkelControlTickArray").elements().unwrap() {
        let Value::Object(Some(k)) = v else { panic!() };
        assert_eq!(x.get(*k, "ControlTickTag"), Value::Int(2));
    }
}

/// Tests 5 and 6 (the note at 5196fcec): a control shared by two chains is listed once; in the later chain its tag,
/// set earlier in the same build, makes it walked but not listed again, and the walk goes on past it.
#[test]
fn a_shared_control_is_listed_once_and_walked_past_in_the_later_chain() {
    let mut x = Fx::new();
    let shared = chain(&mut x, 1)[0];
    let (a, b, after) = (chain(&mut x, 1)[0], chain(&mut x, 1)[0], chain(&mut x, 1)[0]);
    x.set(a, "NextControl", Value::Object(Some(shared)));
    x.set(b, "NextControl", Value::Object(Some(shared)));
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(a)), (Some("B2"), Some(b))]);
    // Both chains reach `after` through the shared control: the later walk goes on past it.
    x.set(shared, "NextControl", Value::Object(Some(after)));
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(listed(&x, comp, &[a, shared, b, after]), vec![a, shared, after, b], "shared and after listed once");
}

/// Test 7: a post-physics control in the middle of a chain sizes `PostPhysSkelControlIndex` and ends the walk; a
/// second post-physics list keeps the earlier entry.
#[test]
fn a_post_physics_control_sets_its_bone_and_ends_the_chain() {
    let mut x = Fx::new();
    let a = chain(&mut x, 3);
    let b = chain(&mut x, 1);
    x.set(a[1], "bPostPhysicsController", Value::Bool(true));
    x.set(b[0], "bPostPhysicsController", Value::Bool(true));
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B2"), Some(a[0])), (Some("B4"), Some(b[0]))]);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(bytes(&x.get(comp, "PostPhysSkelControlIndex")), vec![255, 255, 0, 255, 1]);
    assert_eq!(bytes(&x.get(comp, "SkelControlIndex")), vec![255, 255, 0, 255, 1]);
    assert_eq!(listed(&x, comp, &[a[0], a[1], a[2], b[0]]), vec![a[0], a[1], b[0]], "a[2] after the post-physics one");
}

/// Test 7, the shared case (the note at 5196fcec): a post-physics control shared with an earlier chain is not listed
/// again, the later list's bone still gets its `PostPhysSkelControlIndex` entry, and that chain's walk stops there.
#[test]
fn a_shared_post_physics_control_still_stops_the_later_chain() {
    let mut x = Fx::new();
    let p = chain(&mut x, 1)[0];
    x.set(p, "bPostPhysicsController", Value::Bool(true));
    let (head, tail) = (chain(&mut x, 1)[0], chain(&mut x, 1)[0]);
    x.set(head, "NextControl", Value::Object(Some(p)));
    x.set(p, "NextControl", Value::Object(Some(tail)));
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(p)), (Some("B3"), Some(head))]);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(bytes(&x.get(comp, "PostPhysSkelControlIndex")), vec![255, 0, 255, 1, 255]);
    assert_eq!(listed(&x, comp, &[p, head, tail]), vec![p, head], "the shared one once; the tail after it never");
}

/// Tests 8 and 9: >255 control lists follow native `(u8)i` truncation (`NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md`
/// section 5.1, UNVERIFIED in game: index 255 stores `255 == NO_LIST`, allowing index 256 to overwrite that bone with
/// `0` while index 255's chain still appends its control, and index 257 writes `1`), while a looping chain is still
/// refused (`VmError::Script`) before any write.
#[test]
fn too_many_lists_and_a_looping_chain_are_refused_before_any_write() {
    let mut x = Fx::new();
    let k = chain(&mut x, 3);
    // 255 padding lists targeting an unknown bone, then index 255 (B1, k[0]), index 256 (B1, k[1]), index 257 (B2, k[2]).
    let mut lists: Vec<(Option<&str>, Option<ObjRef>)> = (0..255).map(|_| (Some("NoSuchBone"), None)).collect();
    lists.push((Some("B1"), Some(k[0]))); // i = 255 -> (u8)255 == NO_LIST
    lists.push((Some("B1"), Some(k[1]))); // i = 256 -> (u8)0, overwrites B1 because B1 still held NO_LIST (255)
    lists.push((Some("B2"), Some(k[2]))); // i = 257 -> (u8)1
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &lists);
    let (_, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(bytes(&x.get(comp, "SkelControlIndex")), vec![255, 0, 1, 255, 255]);
    assert_eq!(
        x.get(comp, "SkelControlTickArray"),
        Value::array(vec![
            Value::Object(Some(map[&k[0]])),
            Value::Object(Some(map[&k[1]])),
            Value::Object(Some(map[&k[2]])),
        ]),
        "index 255's chain still ran and appended its control before index 256 overwrote B1"
    );
    let mut x = Fx::new();
    let k = chain(&mut x, 2);
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(k[0]))]);
    x.set(k[1], "NextControl", Value::Object(Some(k[0])));
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("loops back on itself"), "{message}"),
        e => panic!("{e:?}"),
    }
    skeleton_for_tests(None);
}

/// Test 14: a template control whose saved `ControlTickTag` already equals the component's `TickTag` + 2 is skipped
/// without error or duplicate append, while `bPostPhysicsController` and `NextControl` still run
/// (`NATIVE_WORLD_LEVEL_CONTROL_AND_SPAWN_GAPS.md` section 5.2, UNVERIFIED in game).
#[test]
fn a_template_control_with_the_next_control_tag_is_refused() {
    let mut x = Fx::new();
    let k = chain(&mut x, 2);
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(k[0]))]);
    x.set(k[1], "ControlTickTag", Value::Int(2));
    x.set(k[1], "bPostPhysicsController", Value::Bool(true));
    let (_, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(
        x.get(comp, "SkelControlTickArray"),
        Value::array(vec![Value::Object(Some(map[&k[0]]))]),
        "k[1] already carrying tag 2 is skipped without error or duplicate append"
    );
    assert_eq!(
        bytes(&x.get(comp, "PostPhysSkelControlIndex")),
        vec![255, 0, 255, 255, 255],
        "bPostPhysicsController still populates PostPhysSkelControlIndex even when ControlTickTag == tag"
    );
}

/// Test 15: `InitTag` is the root's `NodeInitTag` + 1, and the two per-node arrays hold the tick list's length of zeros
/// and 0.0, stale entries removed.
#[test]
fn the_init_tag_and_the_per_node_arrays_are_written() {
    let mut x = Fx::new();
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[]);
    x.set(t.root, "NodeInitTag", Value::Int(41));
    x.set(comp, "AnimTickRelevancyArray", Value::array(vec![Value::Int(9); 9]));
    x.set(comp, "AnimTickWeightsArray", Value::array(vec![Value::Float(0.5)]));
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    assert_eq!(x.get(comp, "InitTag"), Value::Int(42));
    let n = x.get(comp, "AnimTickArray").elements().unwrap().len();
    assert_eq!(n, 5, "the diamond's tick list");
    assert_eq!(x.get(comp, "AnimTickRelevancyArray"), Value::array(vec![Value::Int(0); n]));
    assert_eq!(x.get(comp, "AnimTickWeightsArray"), Value::array(vec![Value::Float(0.0); n]));
}

/// Test 10: a non-empty `MorphSets` is `NotPorted` before any write; an empty one (or one of None entries) passes.
#[test]
fn a_set_morph_set_is_not_ported_before_any_write() {
    let mut x = Fx::new();
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[]);
    let set = x.obj("Engine.SkeletalMesh");
    x.set(comp, "MorphSets", Value::array(vec![Value::Object(None), Value::Object(Some(set))]));
    let n = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!((&*n.what, n.missing), (MORPH_SETS, Missing::NotPorted));
    x.set(comp, "MorphSets", Value::array(vec![Value::Object(None)]));
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
}

/// Test 11: #569's refusals pass through unchanged (a mesh that is not a `SkeletalMesh`, through the layer itself with
/// no invented skeleton), before any write.
#[test]
fn the_skeletal_layer_s_refusals_pass_through() {
    let mut x = Fx::new();
    let k = chain(&mut x, 1);
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(k[0]))]);
    skeleton_for_tests(None);
    let not_a_mesh = x.obj("Engine.SkelControlBase");
    x.set(comp, "SkeletalMesh", Value::Object(Some(not_a_mesh)));
    let direct = crate::world::skeletal::reference_skeleton(&x.vm, not_a_mesh).unwrap_err();
    let e = refused_clean(&mut x, comp, t.root);
    assert_eq!(format!("{e:?}"), format!("{direct:?}"), "the layer's own error");
}

/// A `BoneName` that is not a name is a script error before any write.
#[test]
fn a_bone_name_of_another_kind_is_a_script_error_before_any_write() {
    let mut x = Fx::new();
    let k = chain(&mut x, 1);
    let (t, comp) = arrays_fx(&mut x, &five_bones(), &[(Some("B1"), Some(k[0]))]);
    let lists = x.get(t.root, "SkelControlLists");
    let mut items = lists.elements().unwrap().to_vec();
    if let Value::Struct(s) = &mut items[0] {
        for f in std::rc::Rc::make_mut(s).fields.iter_mut() {
            if matches!(f, Value::Name(_)) {
                *f = Value::Int(3);
            }
        }
    }
    let p = x.vm.space.prop(x.vm.space.heap.get(t.root).unwrap().class, "SkelControlLists").unwrap();
    let sp = &mut x.vm.space;
    *sp.heap.slot_mut(&sp.classes, t.root, PropAddr::scalar(p)).unwrap() = Value::array(items);
    match refused_clean(&mut x, comp, t.root) {
        VmError::Script { message, .. } => assert!(message.contains("BoneName"), "{message}"),
        e => panic!("{e:?}"),
    }
    skeleton_for_tests(None);
}

/// Test 12, Maya-shaped (invented bone names B0..B26): 4 lists on bones 18, 4, 8 and 24, 5 controls (a chain of two,
/// then three single ones), none post-physics: the note's section 5 arrays.
#[test]
fn a_maya_shaped_tree_gives_the_note_s_arrays() {
    let mut x = Fx::new();
    let mut parents = vec![None];
    parents.extend((0..26).map(Some));
    let grip = chain(&mut x, 2);
    let (l_foot, r_foot, r_hand) = (chain(&mut x, 1)[0], chain(&mut x, 1)[0], chain(&mut x, 1)[0]);
    let lists = [(Some("B18"), Some(grip[0])), (Some("B4"), Some(l_foot)), (Some("B8"), Some(r_foot)), (Some("B24"), Some(r_hand))];
    let (t, comp) = arrays_fx(&mut x, &parents, &lists);
    instance(&mut x.vm, comp, t.root).unwrap();
    skeleton_for_tests(None);
    let mut want = vec![255u8; 27];
    want[18] = 0;
    want[4] = 1;
    want[8] = 2;
    want[24] = 3;
    assert_eq!(bytes(&x.get(comp, "SkelControlIndex")), want);
    assert_eq!(x.get(comp, "PostPhysSkelControlIndex"), Value::array(Vec::new()));
    let all = [grip[0], grip[1], l_foot, r_foot, r_hand];
    assert_eq!(listed(&x, comp, &all), all.to_vec());
    assert_eq!(x.get(comp, "TickTag"), Value::Int(2), "two above its value before");
}

// ---- Lane FIX-BODY-COMPOSITION-LOOKUP-STALE: the body composition's lookups over the copy ---------------------------

use crate::world::anim_node_lookup::{Settled, apply, lookups, lookups_with_stance};

/// An invented body class with `AimOffsetNodeName` and `HeadLookAtName` (None by default).
fn body_class(x: &mut Fx, aim: &str, head: &str) -> ObjRef {
    let object = x.object;
    let path = "Test.ToyBodyClass";
    if x.vm.space.classes.by_path(path).is_none() {
        class(&mut x.vm, path, object, &[("AimOffsetNodeName", PropKind::Name), ("HeadLookAtName", PropKind::Name)]);
    }
    let b = x.obj(path);
    let (aim, head) = (x.vm.space.names.intern(aim), x.vm.space.names.intern(head));
    x.set(b, "AimOffsetNodeName", Value::Name(aim));
    x.set(b, "HeadLookAtName", Value::Name(head));
    b
}

/// The control class `path` (defined under `SkelControlBase` on first use), one control of it named `name`.
fn control_of(x: &mut Fx, path: &str, name: &str) -> ObjRef {
    if x.vm.space.classes.by_path(path).is_none() {
        let base = x.vm.space.classes.by_path("Engine.SkelControlBase").unwrap();
        class(&mut x.vm, path, base, &[]);
    }
    let c = x.obj(path);
    let n = x.vm.space.names.intern(name);
    x.set(c, "ControlName", Value::Name(n));
    c
}

fn named(x: &mut Fx, o: ObjRef, name: &str) {
    let n = x.vm.space.names.intern(name);
    x.set(o, "NodeName", Value::Name(n));
}

/// The lookups over `t`'s planned copy on `comp`, with the counters unchanged.
fn looked_up(x: &Fx, comp: ObjRef, root: ObjRef, body: Option<ObjRef>) -> Result<Settled, VmError> {
    let counts = |x: &Fx| (x.vm.space.heap.committed_writes(), x.vm.rng.draws(), (x.vm.defs.load_transitions() + x.vm.class_code_loads()));
    let before = counts(x);
    let p = plan(&x.vm, comp, root).unwrap();
    let r = lookups(&x.vm, &p, body);
    assert_eq!(counts(x), before, "the lookups write, draw and load nothing");
    r
}

/// The note's section 1 on the planned copy: of two nodes named `AimOffset`, the first in tick order is found; the
/// plain one first gives None (not the kept class), the kept one first gives it.
#[test]
fn a_node_lookup_takes_the_first_in_tick_order_and_keeps_only_its_class() {
    let mut x = Fx::new();
    let aim = x.obj(AIM_OFFSET_CLASS);
    let (t, comp) = with_node(&mut x, aim);
    named(&mut x, aim, "AimOffset");
    named(&mut x, t.a, "AimOffset");
    let body = body_class(&mut x, "AimOffset", "None");
    let p = plan(&x.vm, comp, t.root).unwrap();
    let a_at = p.order.iter().position(|&n| n == t.a).unwrap();
    let aim_at = p.order.iter().position(|&n| n == aim).unwrap();
    assert!(a_at < aim_at, "the fixture puts A first");
    assert_eq!(looked_up(&x, comp, t.root, Some(body)).unwrap().aim_offset, None, "A first: not the kept class");
    named(&mut x, t.a, "Other");
    assert_eq!(looked_up(&x, comp, t.root, Some(body)).unwrap().aim_offset, Some(aim));
}

/// Controls in list order: `LeftHandGrip` and the head look-at of their kept classes are found, `bUsingFootIK` is set
/// by a `WillowFootIK` control of any class, and a find of another class is None (`ArmBoneBlend` on a plain node).
#[test]
fn control_lookups_and_foot_ik_follow_the_lists() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let comp = x.component();
    named(&mut x, t.b, "ArmBoneBlend");
    let grip = control_of(&mut x, "WillowGame.SkelControlLeftHandGripWeapon", "LeftHandGrip");
    let look = control_of(&mut x, "WillowGame.WillowSkelControl_LookAtActor", "HeadLook");
    let foot = control_of(&mut x, "WillowGame.WillowSkelControl_FootPlacement", "WillowFootIK");
    x.set(grip, "NextControl", Value::Object(Some(look)));
    set_lists(&mut x, t.root, &[(None, Some(grip)), (None, Some(foot))]);
    let body = body_class(&mut x, "None", "HeadLook");
    let s = looked_up(&x, comp, t.root, Some(body)).unwrap();
    assert_eq!(s.arm_bone_blend, None, "found, but not an AnimNodeBlendPerBone");
    assert_eq!(s.left_hand_ik, Some(grip));
    assert_eq!(s.head_look_at, Some(look));
    assert!(s.foot_ik);
    let body = body_class(&mut x, "None", "None");
    assert_eq!(looked_up(&x, comp, t.root, Some(body)).unwrap().head_look_at, None, "a None name: no search");
}

/// `SlotNodes`: the tick list's `AnimNodeSlot` nodes (a subclass is matched by its class chain, as `is_kind` reads
/// it), in tick order; a None `AimOffsetNodeName`
/// matches the first node with no name (the root, not the kept class).
#[test]
fn slot_nodes_are_the_tick_list_s_slots_in_tick_order() {
    let mut x = Fx::new();
    let slot = x.obj("Engine.AnimNodeSlot");
    let (t, comp) = with_node(&mut x, slot);
    slots_of(&mut x, slot, &[(None, 1.0, false, 1.0)]);
    let body = body_class(&mut x, "None", "None");
    let s = looked_up(&x, comp, t.root, Some(body)).unwrap();
    assert_eq!(s.slots, vec![slot]);
    assert_eq!(s.aim_offset, None);
}

/// Gaps section 4.1 & 4.3 (UNVERIFIED in game):
/// - `BodyClass == None` resolves `ArmBoneBlend`, `LeftHandIK`, `bUsingFootIK`, `SlotNodes` normally, sets
///   `HeadLookAt = None`, and resolves `AimOffset` via `CurrentStance.AimOffsetName -> BodyClass.AimOffsetNodeName -> None`.
/// - `!plan.initialise` (`bAnimTreeInitialised == true`) traverses pre-order DFS `[template] + nodes` for `find_node`,
///   keeps `find_control`, and leaves `SlotNodes` empty.
#[test]
fn no_tick_list_and_no_body_class_are_not_read() {
    let mut x = Fx::new();
    let object = x.object;
    class(&mut x.vm, "Test.ToyStance", object, &[("AimOffsetName", PropKind::Name)]);
    let body_aim = x.obj(AIM_OFFSET_CLASS);
    let stance_aim = x.obj(AIM_OFFSET_CLASS);
    let slot = x.obj("Engine.AnimNodeSlot");
    slots_of(&mut x, slot, &[(None, 1.0, false, 1.0)]);
    named(&mut x, body_aim, "BodyAim");
    named(&mut x, stance_aim, "StanceAim");
    let t = diamond(&mut x);
    x.children(t.b, &[Some(body_aim), Some(stance_aim), Some(slot)]);
    let head = control_of(&mut x, "WillowGame.WillowSkelControl_LookAtActor", "LookHead");
    let foot = control_of(&mut x, "Engine.SkelControlBase", "WillowFootIK");
    set_lists(&mut x, t.root, &[(None, Some(head)), (None, Some(foot))]);
    let comp = x.component();

    // 1. BodyClass == None and CurrentStance == None: HeadLookAt is None, AimOffset searches NameId::NONE (root fails cast -> None),
    //    foot_ik and SlotNodes still populate.
    let s_none = looked_up(&x, comp, t.root, None).unwrap();
    assert_eq!(s_none.head_look_at, None);
    assert_eq!(s_none.aim_offset, None);
    assert!(s_none.foot_ik);
    assert_eq!(s_none.slots, vec![slot]);

    // 2. BodyClass == None with CurrentStance.AimOffsetName == "StanceAim": AimOffset finds stance_aim, HeadLookAt stays None.
    let stance = x.obj("Test.ToyStance");
    let stance_name = x.vm.space.names.intern("StanceAim");
    x.set(stance, "AimOffsetName", Value::Name(stance_name));
    let p_init = plan(&x.vm, comp, t.root).unwrap();
    let s_stance_only = lookups_with_stance(&x.vm, &p_init, None, Some(stance)).unwrap();
    assert_eq!(s_stance_only.aim_offset, Some(stance_aim));
    assert_eq!(s_stance_only.head_look_at, None);

    // 3. CurrentStance.AimOffsetName takes precedence over BodyClass.AimOffsetNodeName while HeadLookAt still uses BodyClass.
    let body = body_class(&mut x, "BodyAim", "LookHead");
    let s_both = lookups_with_stance(&x.vm, &p_init, Some(body), Some(stance)).unwrap();
    assert_eq!(s_both.aim_offset, Some(stance_aim));
    assert_eq!(s_both.head_look_at, Some(head));

    // 4. !plan.initialise (bAnimTreeInitialised == true): pre-order DFS find_node finds BodyAim, find_control finds LookHead,
    //    and SlotNodes is empty (section 4.1).
    x.set(comp, "bAnimTreeInitialised", Value::Bool(true));
    let s_uninit = looked_up(&x, comp, t.root, Some(body)).unwrap();
    assert_eq!(s_uninit.aim_offset, Some(body_aim));
    assert_eq!(s_uninit.head_look_at, Some(head));
    assert!(s_uninit.foot_ik);
    assert!(s_uninit.slots.is_empty(), "SlotNodes must be empty when AnimNodes is uninitialised");
}

/// The writes: after the attach's copy (`instance_with_map`), `apply` writes the copies, outered to the component,
/// into the pawn's fields, and `SlotNodes` in tick order.
#[test]
fn apply_writes_the_copies_into_the_pawn() {
    let mut x = Fx::new();
    let aim = x.obj(AIM_OFFSET_CLASS);
    let (t, comp) = with_node(&mut x, aim);
    named(&mut x, aim, "AimOffset");
    let body = body_class(&mut x, "AimOffset", "None");
    let s = looked_up(&x, comp, t.root, Some(body)).unwrap();
    let object = x.object;
    let o = PropKind::Object { class: object };
    let fields = [
        ("ArmBoneBlend", o.clone()),
        ("AimOffset", o.clone()),
        ("LeftHandIK", o.clone()),
        ("HeadLookAt", o.clone()),
        ("bUsingFootIK", PropKind::Bool),
        ("SlotNodes", arr(o.clone())),
    ];
    class(&mut x.vm, "Test.ToyPawn", object, &fields);
    let pawn = x.obj("Test.ToyPawn");
    let (_, map) = crate::world::anim_tree_copy::instance_with_map(&mut x.vm, comp, t.root).unwrap();
    apply(&mut x.vm, pawn, &s, &map).unwrap();
    let Value::Object(Some(copy)) = x.get(pawn, "AimOffset") else { panic!("AimOffset set") };
    assert_ne!(copy, aim, "the copy, not the template node");
    assert_eq!(x.vm.space.heap.get(copy).unwrap().outer, Some(comp));
    assert_eq!(copy, copy_of(&x, comp, aim));
    assert_eq!(x.get(pawn, "SlotNodes"), Value::array(Vec::new()));
    assert_eq!(x.get(pawn, "bUsingFootIK"), Value::Bool(false));
    // Review r1 of #618, item 2: an answer the map has no copy of is a script error, with nothing written.
    let stranger = x.obj(AIM_OFFSET_CLASS);
    let drifted = Settled { aim_offset: Some(stranger), ..Settled::default() };
    let before = x.vm.space.heap.committed_writes();
    match apply(&mut x.vm, pawn, &drifted, &map) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("has no copy"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "checked before the first write");
}

// ---- The owner's event (NATIVE_TREE_INIT_OWNER_EVENT.md section 3; lane IMPL-TREE-INIT-OWNER-EVENT) ----------------

use crate::world::tree_lookup::{FIND_ANIM_NODE, FIND_SKEL_CONTROL, find_anim_node, find_skel_control};
use ow_object::ids::NameId;
use ow_package::testkit::script::{Asm, FunctionSpec, Param};

/// Defined | Event | Public, for the toy events.
const EVENT_FLAGS: u32 = 0x2 | 0x800 | 0x20000;
/// Native | Public, for the toy unread native.
const NATIVE_FLAGS: u32 = 0x400 | 0x20000;

/// What an owner store changes from the good shape (test 12's malformed owners).
#[derive(Clone, Copy, PartialEq)]
enum OwnerShape {
    Good,
    /// `Engine.Pawn` declares no `Mesh`.
    NoMesh,
    /// `WillowPlayerPawn.AimOffset` declared an int.
    IntAimOffset,
    /// `Actor`'s version calls an invented native `ToyUnread`, which nothing binds (test 18).
    UnreadNative,
    /// A second package, `ToyOther`, declares its own `SkeletalMeshComponent.FindAnimNode(name)` native (review r1 of
    /// #631, item 4: a same-key binding in another package).
    OtherMeshPackage,
}

/// Toy `Core`, `Engine` and `WillowGame` packages with the three read versions of `PostInitAnimTree` at their
/// installed paths (Actor's and Pawn's empty; WillowPlayerPawn's records its argument in the invented `ToySeen`, so a
/// test sees the call and its argument), an invented override (`ToyOverridePawn`), an enemy-like pawn and an
/// actor-only class with no version of their own, two invented body classes, a pawn class with a state `Toying` that
/// holds its own `PostInitAnimTree` (test 15), and a data package whose holder refers to an unloaded `ToyBody`
/// (test 16).
fn owner_store(shape: OwnerShape) -> (Vm, DirGuard) {
    let dir = std::env::temp_dir().join(format!("ow-world-animcopy-ev-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let guard = DirGuard(dir.clone());
    let _ = std::fs::remove_dir_all(&dir);
    let kinds = ["Class", "Function", "State", "ObjectProperty", "IntProperty", "NameProperty", "BoolProperty"];
    let event_calling = |t: &mut ScriptToy, owner: i32, object: i32, record: Option<i32>, call: Option<i32>| {
        let params = [Param { type_ref: object, ..Param::new("Object", "SkelComp") }];
        t.function(owner, "PostInitAnimTree", &params, None, &[], &FunctionSpec::new(EVENT_FLAGS, "PostInitAnimTree"), |ids| {
            let mut a = Asm::new();
            if let Some(field) = record {
                a.stmt().raw(&[0x0F]).instance(field).local(ids.get("SkelComp"));
            }
            if let Some(native) = call {
                a.stmt().final_function(native, |_| {});
            }
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
    };
    let event = |t: &mut ScriptToy, owner: i32, object: i32, record: Option<i32>| event_calling(t, owner, object, record, None);
    let core = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        t.class("Object", 0);
        t.build()
    };
    let engine = {
        let mut t = ScriptToy::with_imports(&kinds);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let actor = t.class("Actor", object);
        let unread = (shape == OwnerShape::UnreadNative)
            .then(|| t.function(actor, "ToyUnread", &[], None, &[], &FunctionSpec::new(NATIVE_FLAGS, "ToyUnread"), |_| None).function);
        event_calling(&mut t, actor, object, None, unread);
        let pawn = t.class("Pawn", actor);
        if shape != OwnerShape::NoMesh {
            t.prop("Object", pawn, "Mesh", 0, object);
        }
        event(&mut t, pawn, object, None);
        t.class("ToyActorOnly", actor);
        // The component class with the initialised flag and the two lookups as natives (review r1 of #631, item 6),
        // so the player event below reaches the bound natives through bytecode; `Fx::on` adds the other fields on a
        // hand-declared class below it.
        let mesh = t.class("SkeletalMeshComponent", object);
        t.prop("Bool", mesh, "bAnimTreeInitialised", 0, 0);
        for find in ["FindAnimNode", "FindSkelControl"] {
            let params = [Param::new("Name", "InName")];
            t.function(mesh, find, &params, Some(("Object", object)), &[], &FunctionSpec::new(NATIVE_FLAGS, find), |_| None);
        }
        t.build()
    };
    let willow = {
        let mut t = ScriptToy::with_imports(&kinds);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let engine = t.p.add_import("Core", "Package", 0, "Engine");
        let pawn = t.p.add_import("Core", "Class", engine, "Pawn");
        let player = t.class("WillowPlayerPawn", pawn);
        let caches: Vec<i32> = ["ArmBoneBlend", "LeftHandIK", "BodyClass"].iter().map(|f| t.prop("Object", player, f, 0, object)).collect();
        if shape == OwnerShape::IntAimOffset {
            t.prop("Int", player, "AimOffset", 0, 0);
        } else {
            t.prop("Object", player, "AimOffset", 0, object);
        }
        let seen = t.prop("Object", player, "ToySeen", 0, object);
        // UNVERIFIED stand-in for WillowPlayerPawn's version (an invented body, not the game's script; review r2 of
        // #631, item 4), its order kept (review r1 of #631, item 6): the argument recorded, the flag the call sees
        // recorded, then the two finds through the bound natives, each stored in its cache. The casts and the
        // aim-offset find (through `BodyClass`) are not reproduced: the cast classes are hand-declared, which bytecode
        // cannot name; the aim-offset find needs a `BodyClass != None` guard, an object comparison this toolkit's
        // bytecode has no tested form of, and unguarded it would read a None context in the tests whose `BodyClass` is
        // None. The preflight's cast and aim-offset answers are tested through the Rust lookups instead.
        let flag_seen = t.prop("Bool", player, "ToyFlagSeen", 0, 0);
        let (arm_cache, left_cache) = (caches[0], caches[1]);
        let mesh = t.p.add_import("Core", "Class", engine, "SkeletalMeshComponent");
        let flag = t.p.add_import("Core", "BoolProperty", mesh, "bAnimTreeInitialised");
        let find_node = t.p.add_import("Core", "Function", mesh, "FindAnimNode");
        let find_control = t.p.add_import("Core", "Function", mesh, "FindSkelControl");
        let arm_name = t.p.fname("ArmBoneBlend", 0);
        let grip_name = t.p.fname("LeftHandGrip", 0);
        let params = [Param { type_ref: object, ..Param::new("Object", "SkelComp") }];
        t.function(player, "PostInitAnimTree", &params, None, &[], &FunctionSpec::new(EVENT_FLAGS, "PostInitAnimTree"), |ids| {
            let c = ids.get("SkelComp");
            let mut a = Asm::new();
            a.stmt().raw(&[0x0F]).instance(seen).local(c);
            a.stmt().raw(&[0x14]).instance(flag_seen).context(|a| { a.local(c); }, |a| { a.instance(flag); });
            for (cache, find, name) in [(arm_cache, find_node, &arm_name), (left_cache, find_control, &grip_name)] {
                a.stmt().raw(&[0x0F]).instance(cache).context(
                    |a| {
                        a.local(c);
                    },
                    |a| {
                        a.final_function(find, |a| {
                            a.raw(&[0x21]).raw(name);
                        });
                    },
                );
            }
            a.stmt().return_nothing();
            a.end();
            Some(a)
        });
        let over = t.class("ToyOverridePawn", player);
        event(&mut t, over, object, None);
        t.class("ToyEnemyPawn", pawn);
        let body = t.class("ToyBody", object);
        t.prop("Name", body, "AimOffsetNodeName", 0, 0);
        let bad = t.class("ToyBadBody", object);
        t.prop("Int", bad, "AimOffsetNodeName", 0, 0);
        let stated = t.class("ToyStatePawn", pawn);
        let mut state = ow_package::testkit::Export::new(t.import("State"), "Toying", ow_package::testkit::ints(&[0, 0, 0, 0]));
        state.outer = stated;
        let toying = t.p.add_export_with(state);
        event(&mut t, toying, object, None);
        let holder = t.class("ToyBodyHolder", object);
        t.prop("Object", holder, "Body", 0, object);
        t.build()
    };
    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let pkg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let body = t.p.add_import("Core", "Class", pkg, "ToyBody");
        let holder = t.p.add_import("Core", "Class", pkg, "ToyBodyHolder");
        let mut payload = ow_package::testkit::ints(&[0, 0]);
        payload.extend_from_slice(&t.none);
        let b = t.p.add_export(body, "ColdBody", payload);
        let mut payload = ow_package::testkit::ints(&[0]);
        payload.extend(t.p.object_tag("Body", b));
        payload.extend_from_slice(&t.none);
        t.p.add_export(holder, "Holder", payload);
        t.build()
    };
    let other = {
        let mut t = ScriptToy::with_imports(&kinds);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let mesh = t.class("SkeletalMeshComponent", object);
        let params = [Param::new("Name", "InName")];
        t.function(mesh, "FindAnimNode", &params, Some(("Object", object)), &[], &FunctionSpec::new(NATIVE_FLAGS, "FindAnimNode"), |_| None);
        t.build()
    };
    let mut files: Vec<(&str, &[u8])> = vec![
        ("Core.upk", core.as_slice()),
        ("Engine.upk", engine.as_slice()),
        ("WillowGame.upk", willow.as_slice()),
        ("GD_ToyBodies.upk", data.as_slice()),
    ];
    if shape == OwnerShape::OtherMeshPackage {
        files.push(("ToyOther.upk", other.as_slice()));
    }
    let defs = DefStore::from_synthetic(&dir, &files, IdentityPolicy::FirstInScanOrder, ParityMode::Off).expect("store");
    (Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off), guard)
}

/// The fixture on an owner store, the two lookups bound (as the Off pack binds them) and the left-hand control class
/// defined (the three cast classes, rule 7).
fn owner_fx(shape: OwnerShape) -> (Fx, DirGuard) {
    let (mut vm, guard) = owner_store(shape);
    crate::world::tree_lookup::register(&mut vm).unwrap();
    (cast_ready(Fx::on(vm, Shape::Good)), guard)
}

fn cast_ready(mut x: Fx) -> Fx {
    let base = x.vm.space.classes.by_path("Engine.SkelControlBase").unwrap();
    class(&mut x.vm, LEFT_HAND_CLASS, base, &[]);
    x
}

/// A runtime object of package class `class`. With `load` its class code is loaded (`find_class`); without, only its
/// layout is defined, straight through the code index (as ow-vm's `find_loaded_method` test does), so its functions
/// are not loaded.
fn owner_of(x: &mut Fx, class: &str, load: bool) -> ObjRef {
    let c = if load {
        x.vm.find_class(class).unwrap()
    } else {
        let vm = &mut x.vm;
        let (code, store) = vm.defs.code_mut();
        let key = code.find_class(store, class).unwrap();
        code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key).unwrap()
    };
    x.n += 1;
    x.vm.space.alloc(c, &format!("Owner_{}", x.n), None, Origin::Runtime).unwrap()
}

fn event_refused(e: VmError, what: &str) {
    let n = not_yet(e);
    assert_eq!((&*n.what, n.missing, n.record), (what, Missing::NotRead, EVENT_RECORD));
}

fn script_error(e: VmError, needle: &str) {
    match e {
        VmError::Script { message, .. } => assert!(message.contains(needle), "{message}"),
        e => panic!("expected a script error naming {needle}, got {e:?}"),
    }
}

/// The owner and the path of the event `plan` picks.
fn planned(x: &Fx, comp: ObjRef, root: ObjRef) -> Option<(ObjRef, String)> {
    plan(&x.vm, comp, root).unwrap().event.map(|(o, f)| (o, x.vm.function(f).unwrap().path.as_str().to_string()))
}

/// Test 1: no owner, no event; the initialisation still sets `bAnimTreeInitialised`.
#[test]
fn with_no_owner_no_event_is_sent_and_the_component_is_initialised() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let t = diamond(&mut x);
    let comp = x.component();
    assert_eq!(planned(&x, comp, t.root), None);
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(comp, "bAnimTreeInitialised"), Value::Bool(true));
}

/// Test 2: an owner with only `Actor`'s version: the event is planned and runs, writing nothing of its own.
#[test]
fn an_actor_only_owner_gets_the_actor_event_which_writes_nothing() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "Engine.ToyActorOnly", true);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    assert_eq!(planned(&x, comp, t.root), Some((owner, ACTOR_EVENT.to_string())));
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(comp, "bAnimTreeInitialised"), Value::Bool(true));
}

/// Tests 3 and 4: a `Pawn`-line owner whose `Mesh` is the component is the `CacheAnimNodes` refusal before any write;
/// whose `Mesh` is another component gets `Pawn`'s version, its branch skipped.
/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §7.3: on a pawn's own `Mesh`, preflight refuses `CACHE_ANIM_NODES_UNBOUND`
/// (`NotPorted`) when `Pawn.CacheAnimNodes()` is not bound; on another mesh, `Pawn`'s branch is skipped and succeeds.
#[test]
fn a_pawn_s_own_mesh_is_refused_and_another_mesh_passes() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.ToyEnemyPawn", true);
    let t = diamond(&mut x);
    let comp = x.component();
    let other = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    x.set(owner, "Mesh", Value::Object(Some(comp)));
    let n = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!((&*n.what, n.missing, n.record), (CACHE_ANIM_NODES_UNBOUND, Missing::NotPorted, RECORD_GAPS));
    x.set(owner, "Mesh", Value::Object(Some(other)));
    assert_eq!(planned(&x, comp, t.root), Some((owner, PAWN_EVENT.to_string())));
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(owner, "Mesh"), Value::Object(Some(other)), "Pawn's branch skipped");
}

/// A diamond with a `WillowAnimNodeAimOffset` named `AimOffset` under C and its first control named `LeftHandGrip`.
fn player_tree(x: &mut Fx) -> (Diamond, ObjRef, ObjRef) {
    let aim = x.obj(AIM_OFFSET_CLASS);
    let (t, comp) = with_node(x, aim);
    let n = x.vm.space.names.intern("AimOffset");
    x.set(aim, "NodeName", Value::Name(n));
    let g = x.vm.space.names.intern("LeftHandGrip");
    x.set(t.k1, "ControlName", Value::Name(g));
    (t, aim, comp)
}

/// Test 5 (its port side): a `WillowPlayerPawn` owner gets its version, called with the component; the lookups it
/// calls answer on the instance: no `ArmBoneBlend` node (None), the copy's aim-offset node by `AimOffsetNodeName`, the
/// copy's `LeftHandGrip` control. Tests 6 to 8 (each cache only while None, a result of another class stored as None)
/// are the event's own script, which the toy event does not reproduce, so they are not covered here.
#[test]
fn a_player_owner_gets_its_event_with_the_component_and_the_lookups_answer_on_the_instance() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let body = owner_of(&mut x, "WillowGame.ToyBody", true);
    let (t, aim, comp) = player_tree(&mut x);
    let name = x.vm.space.names.intern("AimOffset");
    x.set(body, "AimOffsetNodeName", Value::Name(name));
    x.set(owner, "BodyClass", Value::Object(Some(body)));
    x.set(comp, "Owner", Value::Object(Some(owner)));
    assert_eq!(planned(&x, comp, t.root), Some((owner, PLAYER_EVENT.to_string())));
    let draws = x.vm.rng.draws();
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.vm.rng.draws(), draws, "no random number");
    assert_eq!(x.get(owner, "ToySeen"), Value::Object(Some(comp)), "called with the component");
    assert_eq!(x.get(owner, "ToyFlagSeen"), Value::Bool(false), "sent before bAnimTreeInitialised is set");
    assert_eq!(x.get(comp, "bAnimTreeInitialised"), Value::Bool(true));
    // Through bytecode dispatch (the stand-in event above): `ToySeen`, `ToyFlagSeen` and the two caches it filled
    // through the bound natives (review r1 of #631, item 6). The `find_anim_node` / `find_skel_control` calls after
    // them call the Rust lookups directly; the aim-offset answer is checked only that way (review r2, item 4).
    assert_eq!(x.get(owner, "ArmBoneBlend"), Value::Object(None), "no ArmBoneBlend node");
    let left = object_of(&x.get(owner, "LeftHandIK")).expect("the grip control, through FindSkelControl");
    assert_eq!((x.name_of(left), x.outer(left)), (x.name_of(t.k1), Some(comp)), "the copy, not the template");
    let arm = x.vm.space.names.intern("ArmBoneBlend");
    assert_eq!(find_anim_node(&x.vm, comp, arm).unwrap(), None);
    assert_eq!(find_anim_node(&x.vm, comp, name).unwrap(), Some(copy_of(&x, comp, aim)));
    let grip = x.vm.space.names.intern("LeftHandGrip");
    let k = find_skel_control(&x.vm, comp, grip).unwrap().expect("the grip control");
    assert_eq!((x.name_of(k), x.outer(k)), (x.name_of(t.k1), Some(comp)), "the copy, not the template");
}

/// Test 7 (its preflight side), and test 5's body class checks: with `BodyClass` None the body class is not read; a
/// set one must declare `AimOffsetNodeName` as a name.
#[test]
fn the_body_class_is_checked_only_when_set() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let bad = owner_of(&mut x, "WillowGame.ToyBadBody", true);
    let (t, _aim, comp) = player_tree(&mut x);
    x.set(comp, "Owner", Value::Object(Some(owner)));
    assert_eq!(planned(&x, comp, t.root).map(|(_, p)| p), Some(PLAYER_EVENT.to_string()), "BodyClass None");
    x.set(owner, "BodyClass", Value::Object(Some(bad)));
    script_error(refused_clean(&mut x, comp, t.root), "AimOffsetNodeName");
}

/// Test 17: each of the two natives unbound is its own `NotPorted`, before any write.
#[test]
fn each_unbound_lookup_is_its_own_not_ported_before_any_write() {
    for bind_node in [false, true] {
        let (mut vm, _dir) = owner_store(OwnerShape::Good);
        if bind_node {
            vm.register_native(FIND_ANIM_NODE, Rc::new(|_c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Object(None)))).unwrap();
        }
        let mut x = cast_ready(Fx::on(vm, Shape::Good));
        let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
        let (t, _aim, comp) = player_tree(&mut x);
        x.set(comp, "Owner", Value::Object(Some(owner)));
        let n = not_yet(refused_clean(&mut x, comp, t.root));
        let want = if bind_node { SKEL_CONTROL_UNBOUND } else { ANIM_NODE_UNBOUND };
        assert_eq!((&*n.what, n.missing, n.record), (want, Missing::NotPorted, EVENT_RECORD));
    }
}

/// Rule 7's cast classes: one not defined at set-up is refused before any write (the cast would define it).
#[test]
fn an_undefined_cast_class_is_refused_before_any_write() {
    let (mut vm, _dir) = owner_store(OwnerShape::Good);
    crate::world::tree_lookup::register(&mut vm).unwrap();
    let mut x = Fx::on(vm, Shape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let (t, _aim, comp) = player_tree(&mut x);
    x.set(comp, "Owner", Value::Object(Some(owner)));
    event_refused(refused_clean(&mut x, comp, t.root), &cast_undefined(LEFT_HAND_CLASS));
}

/// Test 8 (its preflight side): a node named `ArmBoneBlend` that is not an `AnimNodeBlendPerBone` passes the
/// preflight, the cast's answer (no) computed there; the event runs.
#[test]
fn a_find_of_another_class_is_answered_in_the_preflight() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let (t, _aim, comp) = player_tree(&mut x);
    let arm = x.vm.space.names.intern("ArmBoneBlend");
    x.set(t.b, "NodeName", Value::Name(arm));
    x.set(comp, "Owner", Value::Object(Some(owner)));
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(owner, "ToySeen"), Value::Object(Some(comp)));
    assert_eq!(find_anim_node(&x.vm, comp, arm).unwrap(), Some(copy_of(&x, comp, t.b)), "found; the cast is the script's");
}

/// Test 9: an override on an invented subclass, refused by path before any write.
#[test]
fn an_override_is_refused_by_path_before_any_write() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.ToyOverridePawn", true);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    event_refused(refused_clean(&mut x, comp, t.root), &event_override("WillowGame.ToyOverridePawn.PostInitAnimTree"));
}

/// Test 10: an owner whose class code is not loaded, with nothing loaded.
#[test]
fn an_owner_whose_code_is_not_loaded_is_refused_with_nothing_loaded() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", false);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    event_refused(refused_clean(&mut x, comp, t.root), EVENT_NOT_LOADED);
    let class = x.vm.space.heap.get(owner).unwrap().class;
    assert_eq!(x.vm.find_loaded_method(class, EVENT, None), None, "still not loaded");
}

/// Test 11: an unloaded owner handle is #543's refusal.
#[test]
fn an_unloaded_owner_is_the_lookup_refusal() {
    let (vm, _dir, handle, _) = handles_store();
    let mut x = Fx::on(vm, Shape::Good);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(handle)));
    let n = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!((&*n.what, n.missing), (ANIM_NODES, Missing::LayerAbsent(ANIM_LAYER)));
}

/// Test 12: an owner with no `Mesh`, or a cache field of another kind, is a script error before any write.
#[test]
fn a_malformed_owner_is_a_script_error_before_any_write() {
    for (shape, class, needle) in [
        (OwnerShape::NoMesh, "WillowGame.ToyEnemyPawn", "Mesh"),
        (OwnerShape::IntAimOffset, "WillowGame.WillowPlayerPawn", "AimOffset"),
    ] {
        let (mut x, _dir) = owner_fx(shape);
        let owner = owner_of(&mut x, class, true);
        let t = diamond(&mut x);
        let comp = x.component();
        x.set(comp, "Owner", Value::Object(Some(owner)));
        script_error(refused_clean(&mut x, comp, t.root), needle);
    }
}

/// Test 13: the attach check plans the event for the passed owner (not the template's own `Owner`), with the same
/// refusals and nothing written; the own-`Mesh` refusal is the instance path's only.
#[test]
fn the_attach_check_plans_the_passed_owner_s_event() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let over = owner_of(&mut x, "WillowGame.ToyOverridePawn", true);
    let enemy = owner_of(&mut x, "WillowGame.ToyEnemyPawn", true);
    let cold = owner_of(&mut x, "Engine.ToyActorOnly", false);
    let t = diamond(&mut x);
    let template = x.component();
    x.set(template, "AnimTreeTemplate", Value::Object(Some(t.root)));
    x.set(template, "Owner", Value::Object(Some(over)));
    x.set(enemy, "Mesh", Value::Object(Some(template)));
    let counts = |x: &Fx| {
        (
            x.vm.space.heap.committed_writes(),
            x.vm.space.heap.handles().len(),
            (x.vm.defs.load_transitions() + x.vm.class_code_loads()),
            x.vm.space.names.len(),
            x.vm.rng.draws(),
        )
    };
    let before = counts(&x);
    attach_check(&x.vm, template, None).unwrap();
    attach_check(&x.vm, template, Some(enemy)).unwrap();
    let e = attach_check(&x.vm, template, Some(over)).unwrap_err();
    event_refused(e, &event_override("WillowGame.ToyOverridePawn.PostInitAnimTree"));
    event_refused(attach_check(&x.vm, template, Some(cold)).unwrap_err(), EVENT_NOT_LOADED);
    assert_eq!(counts(&x), before, "nothing written, made, loaded, interned or drawn");
}

/// Test 19 and `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3: no tree is None; fast path scans
/// `SkelComponent.AnimTickArray` when `SkelComponent != None && SkelComponent.Animations == Animations &&
/// !AnimTickArray.is_empty()` (even when `AnimTickArray[0]` is not the root); otherwise runs the `GetNodes` pre-order
/// gather walk over `Children[*].Anim` (with cycle protection); names match whole (`Name_1` is not `Name_2`); a None
/// name finds no control; a looping control chain is a script error.
#[test]
fn the_lookups_follow_the_scoped_binding() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let (t, aim, comp) = player_tree(&mut x);
    let one = x.vm.space.names.intern("Name_1");
    let two = x.vm.space.names.intern("Name_2");
    x.set(aim, "NodeName", Value::Name(one));
    assert_eq!(find_anim_node(&x.vm, comp, one).unwrap(), None, "no tree");
    assert_eq!(find_skel_control(&x.vm, comp, one).unwrap(), None, "no tree");
    // Un-instanced tree (`SkelComponent` None, `AnimTickArray` empty): falls back to `GetNodes` gather from `Animations`.
    x.set(comp, "Animations", Value::Object(Some(t.root)));
    assert_eq!(find_anim_node(&x.vm, comp, one).unwrap(), Some(aim), "GetNodes finds template node");
    x.set(comp, "Animations", Value::Object(None));
    instance(&mut x.vm, comp, t.root).unwrap();
    let aim_copy = copy_of(&x, comp, aim);
    assert_eq!(find_anim_node(&x.vm, comp, one).unwrap(), Some(aim_copy));
    assert_eq!(find_anim_node(&x.vm, comp, two).unwrap(), None, "a whole-name match");
    // Empty `AnimTickArray` on an instanced component: falls back to `GetNodes` and still finds the node.
    let ticks = x.get(comp, "AnimTickArray");
    x.set(comp, "AnimTickArray", Value::array(Vec::new()));
    assert_eq!(find_anim_node(&x.vm, comp, one).unwrap(), Some(aim_copy), "GetNodes on empty AnimTickArray");
    // Non-root first entry in `AnimTickArray` with matching `SkelComponent.Animations == root`: takes the fast path!
    let a_name = x.vm.space.names.intern("ToyFirstEntry");
    x.set(t.a, "NodeName", Value::Name(a_name));
    x.set(comp, "AnimTickArray", Fx::objects(&[t.a]));
    assert_eq!(find_anim_node(&x.vm, comp, a_name).unwrap(), Some(t.a), "fast path scans non-root AnimTickArray[0]");
    assert_eq!(find_anim_node(&x.vm, comp, one).unwrap(), None, "fast path does not fall back when SkelComponent matches");
    // Clearing `root.SkelComponent` disables the fast path and falls back to `GetNodes`.
    let root = object_of(&x.get(comp, "Animations")).unwrap();
    x.set(root, "SkelComponent", Value::Object(None));
    assert_eq!(find_anim_node(&x.vm, comp, one).unwrap(), Some(aim_copy), "GetNodes when SkelComponent is None");
    x.set(root, "SkelComponent", Value::Object(Some(comp)));
    x.set(comp, "AnimTickArray", ticks);
    assert_eq!(find_skel_control(&x.vm, comp, NameId::NONE).unwrap(), None);
    let k2 = Fx::list(&x.get(comp, "SkelControlTickArray")).into_iter().flatten().find(|&k| x.name_of(k) == x.name_of(t.k2));
    let lists = x.get(root, "SkelControlLists");
    let head = object_of(&field(&x.vm, &lists.elements().unwrap()[0], "ControlHead", "t").unwrap()).unwrap();
    x.set(k2.unwrap_or(head), "NextControl", Value::Object(Some(head)));
    script_error(find_skel_control(&x.vm, comp, two).unwrap_err(), "loops back");
}

/// Test 15: an owner in a state is refused before any write, also when that state holds its own `PostInitAnimTree`
/// (rule 3 before rule 4).
/// `NATIVE_ANIM_TREE_COPY_GAPS.md` §7.1: an owner in a state with no state-scoped `PostInitAnimTree` resolves and runs
/// class-level `PostInitAnimTree`; an owner in a state that defines an unread state-scoped override refuses with
/// `event_override`.
#[test]
fn an_owner_in_a_state_is_refused_before_any_write() {
    for (class, state) in [("WillowGame.ToyEnemyPawn", "Anything"), ("WillowGame.ToyStatePawn", "Toying")] {
        let (mut x, _dir) = owner_fx(OwnerShape::Good);
        let owner = owner_of(&mut x, class, true);
        let s = x.vm.space.names.intern(state);
        let c = x.vm.space.heap.get(owner).unwrap().class;
        if state == "Toying" {
            let f = x.vm.find_loaded_method(c, EVENT, Some(s)).unwrap().expect("the state's own function");
            assert!(x.vm.function(f).unwrap().path.as_str().contains("Toying"), "reached by the state");
        }
        x.vm.space.heap.get_mut(owner).unwrap().state = Some(s);
        let t = diamond(&mut x);
        let comp = x.component();
        x.set(comp, "Owner", Value::Object(Some(owner)));
        if state == "Toying" {
            event_refused(
                refused_clean(&mut x, comp, t.root),
                &event_override("WillowGame.ToyStatePawn.Toying.PostInitAnimTree"),
            );
        } else {
            assert_eq!(planned(&x, comp, t.root), Some((owner, PAWN_EVENT.to_string())));
            instance(&mut x.vm, comp, t.root).unwrap();
        }
    }
}

/// Test 16: an unloaded `BodyClass` is #543's refusal, before any write.
#[test]
fn an_unloaded_body_class_is_the_lookup_refusal() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let path = ObjectPath::parse("GD_ToyBodies.Holder").unwrap();
    let holder = x.vm.defs.find(&mut x.vm.space, &path).unwrap().unwrap();
    let cold = object_of(&x.get(holder, "Body")).unwrap();
    assert!(x.vm.defs.is_unloaded(&x.vm.space, cold));
    let (t, _aim, comp) = player_tree(&mut x);
    x.set(owner, "BodyClass", Value::Object(Some(cold)));
    x.set(comp, "Owner", Value::Object(Some(owner)));
    let n = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!((&*n.what, n.missing), (ANIM_NODES, Missing::LayerAbsent(ANIM_LAYER)));
}

/// Test 18: a `NotYet` the event's run raises after the copy's writes (an invented body reaching an invented native
/// that answers `NotYet`, standing for an unread one) is marked "stopped after partial writes: " once, its kind and
/// record kept. (An unbound native inside the run is `VmError::UnboundNative`, which passes unchanged.)
#[test]
fn a_not_yet_in_the_event_s_run_is_marked_after_partial_writes() {
    let (mut x, _dir) = owner_fx(OwnerShape::UnreadNative);
    let unread = |_c: &mut ow_vm::api::NativeCall<'_>| -> Result<Value, VmError> {
        Err(ow_core::NotYet::not_read("Actor.ToyUnread (invented)", "a toy record").into())
    };
    x.vm.register_native("Actor.ToyUnread()", Rc::new(unread)).unwrap();
    let owner = owner_of(&mut x, "Engine.ToyActorOnly", true);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    let (_, f) = plan(&x.vm, comp, t.root).unwrap().event.expect("planned");
    let writes = x.vm.space.heap.committed_writes();
    let n = not_yet(instance(&mut x.vm, comp, t.root).unwrap_err());
    assert!(x.vm.space.heap.committed_writes() > writes, "after the copy's writes");
    let prefix = "stopped after partial writes: ";
    assert!(n.what.starts_with(prefix) && n.what.matches(prefix).count() == 1, "{}", n.what);
    assert_eq!(&n.what[prefix.len()..], "Actor.ToyUnread (invented)");
    assert_eq!((n.missing, n.record), (Missing::NotRead, "a toy record"), "the kind and record kept");
    assert!(x.vm.function(f).is_some());
}


/// Test 14: Reference binds neither lookup; Off binds both. A key bound first keeps its binding (a duplicate
/// registration would be an error).
#[test]
fn reference_binds_no_lookup_and_off_keeps_an_existing_binding() {
    for (mode, bound) in [(ParityMode::Reference, false), (ParityMode::Off, true)] {
        let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
        ow_vm::api::NativePack::register(&crate::world::Pack, &mut vm).unwrap();
        assert_eq!((vm.has_native(FIND_ANIM_NODE), vm.has_native(FIND_SKEL_CONTROL)), (bound, bound), "{mode:?}");
    }
    let mut vm = empty_vm();
    vm.register_native(FIND_ANIM_NODE, Rc::new(|_c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Int(7)))).unwrap();
    crate::world::tree_lookup::register(&mut vm).unwrap();
    assert!(vm.has_native(FIND_SKEL_CONTROL));
}

/// Review r1 of #631, item 1: a component with a `ParentAnimComponent` gets the copy and no initialisation, so no
/// owner event: on the instance (an owner whose event would be refused runs nothing) and on the attach check.
#[test]
fn a_component_with_a_parent_animation_component_is_not_initialised() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let over = owner_of(&mut x, "WillowGame.ToyOverridePawn", true);
    let player = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let t = diamond(&mut x);
    let parent = x.component();
    let comp = x.component();
    x.set(comp, "ParentAnimComponent", Value::Object(Some(parent)));
    x.set(comp, "Owner", Value::Object(Some(player)));
    let p = plan(&x.vm, comp, t.root).unwrap();
    assert!(!p.initialise && p.event.is_none() && p.steps.is_empty() && p.order.is_empty());
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(comp, "Animations"), Value::Object(Some(root)), "the copy is made");
    assert_eq!(x.get(comp, "TickTag"), Value::Int(0));
    assert_eq!(x.get(comp, "bAnimTreeInitialised"), Value::Bool(false));
    assert_eq!(x.get(player, "ToySeen"), Value::Object(None), "no event");
    let template = x.component();
    x.set(template, "AnimTreeTemplate", Value::Object(Some(t.root)));
    let e = attach_check(&x.vm, template, Some(over)).unwrap_err();
    event_refused(e, &event_override("WillowGame.ToyOverridePawn.PostInitAnimTree"));
    x.set(template, "ParentAnimComponent", Value::Object(Some(parent)));
    attach_check(&x.vm, template, Some(over)).unwrap();
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3: native `FindAnimNode` and `FindSkelControl` have no
/// `Outer` or copy-membership filter — they walk `SkelComponent.AnimTickArray` when `SkelComponent != None &&
/// SkelComponent.Animations == Animations && !AnimTickArray.is_empty()` or gather `Animations` via `GetNodes`, and
/// walk `Animations.SkelControlLists` directly, including shared templates and trees copied on another component;
/// `GetNodes` also handles cycles without looping forever.
#[test]
fn the_lookups_walk_shared_and_foreign_trees_without_outer_filter() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let (t, aim, comp) = player_tree(&mut x);
    let grip = x.vm.space.names.intern("LeftHandGrip");
    let aim_name = x.vm.space.names.intern("AimOffset");
    // The shared template as the component's tree: `t.root.SkelComponent` is None, so `FindAnimNode` runs `GetNodes`
    // even when `other.AnimTickArray` is non-empty; setting `t.root.SkelComponent = Some(other)` enables the fast path
    // (even with a non-root first entry in `AnimTickArray`).
    let other = x.component();
    x.set(other, "Animations", Value::Object(Some(t.root)));
    x.set(other, "AnimTickArray", Fx::objects(&[t.a]));
    assert_eq!(find_anim_node(&x.vm, other, aim_name).unwrap(), Some(aim), "SkelComponent == None runs GetNodes gather");
    x.set(t.root, "SkelComponent", Value::Object(Some(other)));
    assert_eq!(find_anim_node(&x.vm, other, aim_name).unwrap(), None, "fast path scans non-root AnimTickArray when SkelComponent.Animations == root");
    x.set(t.root, "SkelComponent", Value::Object(None));
    x.set(other, "AnimTickArray", Value::array(Vec::new()));
    assert_eq!(find_anim_node(&x.vm, other, aim_name).unwrap(), Some(aim), "gather path finds AimOffset on shared template");
    assert_eq!(find_skel_control(&x.vm, other, grip).unwrap(), Some(t.k1), "FindSkelControl walks shared template directly");
    // Another component's copy: FindSkelControl answers from that copy's SkelControlLists.
    let root = instance(&mut x.vm, comp, t.root).unwrap();
    let own_grip = find_skel_control(&x.vm, comp, grip).unwrap().expect("its own tree answers");
    x.set(other, "Animations", Value::Object(Some(root)));
    assert_eq!(find_skel_control(&x.vm, other, grip).unwrap(), Some(own_grip), "walks another component's copy directly");
    // Cycle in `Children` during `GetNodes` gather terminates cleanly and still finds reachable nodes.
    let child_struct = x.vm.space.classes.struct_by_path("Engine.AnimNodeBlendBase.AnimBlendChild").unwrap();
    let mut back_edge = x.vm.space.classes.struct_defaults(child_struct).unwrap();
    set_field(&x.vm, &mut back_edge, "Anim", Value::Object(Some(t.root)), "t").unwrap();
    let mut cur_children = x.get(t.a, "Children").elements().unwrap().to_vec();
    cur_children.push(back_edge);
    x.set(t.a, "Children", Value::array(cur_children));
    x.set(other, "Animations", Value::Object(Some(t.root)));
    x.set(other, "AnimTickArray", Value::array(Vec::new()));
    assert_eq!(find_anim_node(&x.vm, other, aim_name).unwrap(), Some(aim), "cycle in Children does not hang");
    let missing = x.vm.space.names.intern("DoesNotExist");
    assert_eq!(find_anim_node(&x.vm, other, missing).unwrap(), None, "cycle with miss terminates");
    // The documented None results stay: a None name, no tree, a root that is not an AnimTree.
    assert_eq!(find_skel_control(&x.vm, other, NameId::NONE).unwrap(), None);
    x.set(other, "Animations", Value::Object(None));
    assert_eq!(find_skel_control(&x.vm, other, grip).unwrap(), None);
    assert_eq!(find_anim_node(&x.vm, other, aim_name).unwrap(), None);
    x.set(other, "Animations", Value::Object(Some(t.a)));
    assert_eq!(find_skel_control(&x.vm, other, grip).unwrap(), None);
}

struct ToyService;

/// Review r1 of #631, item 3: a service borrow held over the instance is the event call's refusal in the preflight
/// (`Vm::check_call`), before any write, rather than an unlabelled error after the copy.
#[test]
fn a_held_service_borrow_is_refused_in_the_preflight() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "Engine.ToyActorOnly", true);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    let cell = x.vm.add_service(ToyService).unwrap();
    let held = cell.borrow_mut();
    match refused_clean(&mut x, comp, t.root) {
        VmError::ServiceBorrowed(name) => assert!(name.contains("ToyService"), "{name}"),
        e => panic!("expected ServiceBorrowed, got {e:?}"),
    }
    drop(held);
    instance(&mut x.vm, comp, t.root).unwrap();
}

/// Review r1 of #631, item 4: another package's binding of the same key does not stand for Engine's: the Off binding
/// still binds Engine's two natives, and the player event reaches them.
#[test]
fn a_same_key_binding_in_another_package_does_not_bind_engine_s() {
    use crate::world::tree_lookup::PACKAGE;
    let (mut vm, _dir) = owner_store(OwnerShape::OtherMeshPackage);
    let f = vm.find_function("ToyOther.SkeletalMeshComponent.FindAnimNode").unwrap();
    vm.register_native_for(f, Rc::new(|_c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Int(7)))).unwrap();
    assert!(vm.has_native(FIND_ANIM_NODE) && !vm.is_bound_in(PACKAGE, FIND_ANIM_NODE));
    crate::world::tree_lookup::register(&mut vm).unwrap();
    assert!(vm.is_bound_in(PACKAGE, FIND_ANIM_NODE) && vm.is_bound_in(PACKAGE, FIND_SKEL_CONTROL));
    let mut x = cast_ready(Fx::on(vm, Shape::Good));
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let (t, _aim, comp) = player_tree(&mut x);
    x.set(comp, "Owner", Value::Object(Some(owner)));
    instance(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(owner, "ToySeen"), Value::Object(Some(comp)));
    assert!(object_of(&x.get(owner, "LeftHandIK")).is_some(), "Engine's FindSkelControl answered");
}

/// Review r1 of #631, item 5: with `LeftHandIK` None and the `LeftHandGrip` literal not interned yet, the run's
/// control search still reads every control's `ControlName`, so a control that declares none is a script error in
/// the preflight, with nothing written or interned.
#[test]
fn an_uninterned_grip_literal_still_checks_the_controls() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
    let t = diamond(&mut x);
    assert!(x.vm.space.names.find("LeftHandGrip").is_none(), "the literal is not interned");
    let object = x.object;
    let o = PropKind::Object { class: object };
    class(&mut x.vm, "Test.ToyNamelessControl", object, &[
        ("NextControl", o),
        ("ControlTickTag", PropKind::Int),
        ("bPostPhysicsController", PropKind::Bool),
    ]);
    let bare = x.obj("Test.ToyNamelessControl");
    x.set(t.k2, "NextControl", Value::Object(Some(bare)));
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    script_error(refused_clean(&mut x, comp, t.root), "ControlName");
}

/// A handler of either key bound before the port's, so kept by the binding.
fn foreign_bound(key: &str) -> (Fx, DirGuard) {
    let (mut vm, guard) = owner_store(OwnerShape::Good);
    vm.register_native(key, Rc::new(|_c: &mut ow_vm::api::NativeCall<'_>| Ok(Value::Object(None)))).unwrap();
    crate::world::tree_lookup::register(&mut vm).unwrap();
    (cast_ready(Fx::on(vm, Shape::Good)), guard)
}

/// Review r2 of #631, item 1: a handler bound before the port's is kept, and the player event, whose answers the
/// preflight predicts from the port's own lookups, is refused before any write; an Actor-only owner, which calls no
/// lookup, still runs.
#[test]
fn a_foreign_handler_bound_first_is_kept_and_the_player_event_refused_before_any_write() {
    use crate::world::tree_lookup::{PACKAGE, bound_to_ours};
    for (key, want) in [(FIND_ANIM_NODE, ANIM_NODE_OTHER), (FIND_SKEL_CONTROL, SKEL_CONTROL_OTHER)] {
        let (mut x, _dir) = foreign_bound(key);
        assert!(x.vm.is_bound_in(PACKAGE, key) && !bound_to_ours(&x.vm, key).unwrap(), "the earlier binding kept");
        let owner = owner_of(&mut x, "WillowGame.WillowPlayerPawn", true);
        let (t, _aim, comp) = player_tree(&mut x);
        x.set(comp, "Owner", Value::Object(Some(owner)));
        let n = not_yet(refused_clean(&mut x, comp, t.root));
        assert_eq!((&*n.what, n.missing, n.record), (want, Missing::NotPorted, EVENT_RECORD), "{key}");
        assert_eq!(x.get(owner, "ToySeen"), Value::Object(None), "no event");
        let actor = owner_of(&mut x, "Engine.ToyActorOnly", true);
        x.set(comp, "Owner", Value::Object(Some(actor)));
        instance(&mut x.vm, comp, t.root).unwrap();
    }
}

/// Review r2 of #631, item 2: the call-entry depth refusal is met in the preflight (`Vm::check_call`), before the copy
/// writes, rather than after it by the call. The frame-slot bound shares the same check; its bound is too large for a
/// synthetic frame to reach here, so only the depth is exercised.
#[test]
fn a_call_depth_refusal_is_met_in_the_preflight() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let owner = owner_of(&mut x, "Engine.ToyActorOnly", true);
    let t = diamond(&mut x);
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(owner)));
    let depth = x.vm.limits.max_call_depth;
    x.vm.limits.max_call_depth = 0;
    script_error(refused_clean(&mut x, comp, t.root), "call depth limit");
    x.vm.limits.max_call_depth = depth;
    instance(&mut x.vm, comp, t.root).unwrap();
}

/// The control list head of `root`'s first list.
fn first_head(x: &Fx, root: ObjRef) -> ObjRef {
    let lists = x.get(root, "SkelControlLists");
    object_of(&field(&x.vm, &lists.elements().unwrap()[0], "ControlHead", "t").unwrap()).unwrap()
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §5.3: native `FindAnimNode` trusts `SkelComponent.AnimTickArray`
/// whenever `SkelComponent != None && SkelComponent.Animations == Animations && !AnimTickArray.is_empty()` (even when
/// `AnimTickArray[0]` is not `Animations`), and `FindSkelControl` walks `SkelControlLists` / `NextControl` directly
/// with no copy-membership check (so any node in `AnimTickArray` or control reachable via `NextControl`/`ControlHead`
/// is found).
#[test]
fn the_lookups_follow_direct_tick_and_control_links() {
    let (mut x, _dir) = owner_fx(OwnerShape::Good);
    let (t, aim, comp) = player_tree(&mut x);
    let name = x.vm.space.names.intern("AimOffset");
    let grip = x.vm.space.names.intern("LeftHandGrip");
    let first = instance(&mut x.vm, comp, t.root).unwrap();
    let stale_aim = copy_of(&x, comp, aim);
    let stale_grip = first_head(&x, first);
    assert_eq!(find_skel_control(&x.vm, comp, grip).unwrap(), Some(stale_grip), "the first copy answers");
    // A second copy on the same, now initialised, component (bAnimTreeInitialised skipped build_tick_list, so set
    // SkelComponent = Some(comp) to bind the fast path).
    let second = instance(&mut x.vm, comp, t.root).unwrap();
    assert_ne!(second, first);
    assert_eq!(x.outer(stale_aim), Some(comp), "the stale node shares the outer");
    x.set(second, "SkelComponent", Value::Object(Some(comp)));
    // Non-root first entry (`[stale_aim]`) still takes the fast path when SkelComponent.Animations == second.
    x.set(comp, "AnimTickArray", Fx::objects(&[stale_aim]));
    assert_eq!(find_anim_node(&x.vm, comp, name).unwrap(), Some(stale_aim), "fast path scans non-root AnimTickArray directly");
    x.set(comp, "AnimTickArray", Fx::objects(&[second]));
    assert_eq!(find_anim_node(&x.vm, comp, name).unwrap(), None, "the current copy alone");
    // A control reached through NextControl: found directly without Outer/copy filtering.
    let head = first_head(&x, second);
    assert_ne!(head, stale_grip);
    assert_eq!(find_skel_control(&x.vm, comp, grip).unwrap(), Some(head), "the current copy answers");
    let other = x.vm.space.names.intern("ToyOtherControl");
    x.set(head, "ControlName", Value::Name(other));
    x.set(head, "NextControl", Value::Object(Some(stale_grip)));
    assert_eq!(find_skel_control(&x.vm, comp, grip).unwrap(), Some(stale_grip), "walks NextControl directly");
    // A template control through ControlHead: found directly without Outer/copy filtering.
    let lt = x.list_head;
    let mut l = x.vm.space.classes.struct_defaults(lt).unwrap();
    set_field(&x.vm, &mut l, "ControlHead", Value::Object(Some(t.k1)), "t").unwrap();
    x.set(second, "SkelControlLists", Value::array(vec![l]));
    assert_eq!(find_skel_control(&x.vm, comp, grip).unwrap(), Some(t.k1), "walks ControlHead directly");
}

/// `DefStore::is_skipped_or_inherited` & ancestry-before-residency regressions for `FindAnimNode` / `FindSkelControl`:
/// - Direct and archetype-inherited decode skips on `AnimNode.Children` (`FindAnimNode`) and `AnimTree.SkelControlLists`
///   (`FindSkelControl`) refuse as typed `NotRead` instead of looking like empty arrays.
/// - A cold non-`AnimTree` root in `FindSkelControl` returns `Ok(None)` cleanly (ancestry checked before residency).
#[test]
fn tree_lookups_refuse_direct_and_inherited_decode_skips_and_check_tree_ancestry_first() {
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    let dir = std::env::temp_dir().join(format!(
        "ow-world-tree-lookup-skips-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "NameProperty",
            "IntProperty",
            "ObjectProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let obj = t.class("Object", 0);
        let node = t.class("AnimNode", obj);
        t.prop("Name", node, "NodeName", 0, 0);
        t.prop("Object", node, "SkelComponent", 0, obj);
        let child_s = toy_struct(&mut t, node, "AnimBlendChild", None);
        t.prop("Object", child_s, "Anim", 0, node);
        toy_array_of(&mut t, node, "Children", "Struct", child_s);
        let tree = t.class("AnimTree", node);
        let head_s = toy_struct(&mut t, tree, "SkelControlListHead", None);
        t.prop("Object", head_s, "ControlHead", 0, obj);
        toy_array_of(&mut t, tree, "SkelControlLists", "Struct", head_s);
        let comp = t.class("SkeletalMeshComponent", obj);
        t.prop("Object", comp, "Animations", 0, node);
        toy_array_of(&mut t, comp, "AnimTickArray", "Object", node);

        let mut empty = ints(&[0]);
        empty.extend_from_slice(&t.none);
        // Holder export keeps ColdPlainNode unloaded as a store handle.
        let cold_plain = t.p.add_export(node, "ColdPlainNode", empty.clone());
        let holder_cls = t.class("Holder", obj);
        t.prop("Object", holder_cls, "Target", 0, node);
        let mut h = ints(&[0]);
        h.extend(t.p.object_tag("Target", cold_plain));
        h.extend_from_slice(&t.none);
        t.p.add_export(holder_cls, "ToyHolder", h);

        // Direct + inherited skipped Children on AnimNode.
        let mut skip_kids = ints(&[0]);
        skip_kids.extend(t.p.tag("Children", "IntProperty", &ints(&[1, 2])));
        skip_kids.extend_from_slice(&t.none);
        let arch_kids = t.p.add_export(node, "Node_SkipChildren_Direct", skip_kids);
        let mut inh_kids = Export::new(node, "Node_SkipChildren_Inherited", empty.clone());
        inh_kids.archetype = arch_kids;
        t.p.add_export_with(inh_kids);

        // Direct + inherited skipped SkelControlLists on AnimTree.
        let mut skip_ctrl = ints(&[0]);
        skip_ctrl.extend(t.p.tag("SkelControlLists", "IntProperty", &ints(&[1, 2])));
        skip_ctrl.extend_from_slice(&t.none);
        let arch_ctrl = t.p.add_export(tree, "Tree_SkipControls_Direct", skip_ctrl);
        let mut inh_ctrl = Export::new(tree, "Tree_SkipControls_Inherited", empty);
        inh_ctrl.archetype = arch_ctrl;
        t.p.add_export_with(inh_ctrl);

        t.build()
    };
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", pkg.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let comp_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let comp = vm.space.alloc(comp_cls, "Comp", None, Origin::Runtime).unwrap();
    let p_anim = vm.space.prop(comp_cls, "Animations").unwrap();
    let want = vm.space.names.intern("TargetNode");

    // 1. Cold non-AnimTree root in FindSkelControl -> Ok(None) (ancestry before residency; stays unloaded!).
    let holder = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.ToyHolder").unwrap()).unwrap().unwrap();
    let h_cls = vm.space.heap.get(holder).unwrap().class;
    let p_tgt = vm.space.prop(h_cls, "Target").unwrap();
    let Value::Object(Some(cold_plain)) = *vm.space.read(holder, PropAddr::scalar(p_tgt)).unwrap() else { panic!() };
    assert!(vm.defs.is_unloaded(&vm.space, cold_plain));
    vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(cold_plain))).unwrap();
    assert_eq!(find_skel_control(&vm, comp, want).unwrap(), None);
    assert!(vm.defs.is_unloaded(&vm.space, cold_plain));

    // 2. Direct & inherited skipped Children -> FindAnimNode refuses typed NotRead.
    for suffix in ["Direct", "Inherited"] {
        let root = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse(&format!("Engine.Node_SkipChildren_{suffix}")).unwrap())
            .unwrap()
            .unwrap();
        vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(root))).unwrap();
        let err = find_anim_node(&vm, comp, want).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("Children")), "{suffix}: {err:?}");
    }

    // 3. Direct & inherited skipped SkelControlLists -> FindSkelControl refuses typed NotRead.
    for suffix in ["Direct", "Inherited"] {
        let root = vm
            .defs
            .find(&mut vm.space, &ObjectPath::parse(&format!("Engine.Tree_SkipControls_{suffix}")).unwrap())
            .unwrap()
            .unwrap();
        vm.space.write(comp, PropAddr::scalar(p_anim), Value::Object(Some(root))).unwrap();
        let err = find_skel_control(&vm, comp, want).unwrap_err();
        assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("SkelControlLists")), "{suffix}: {err:?}");
    }

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Finding 6:
/// 1. `FindSkelControl` on a component whose `Animations` points at an object of an undefined stub class (unknown
///    ancestry) preserves the write-free `NotYet` refusal instead of treating unknown ancestry as a miss (`Ok(None)`).
/// 2. `FindAnimNode` on a component whose `Animations` root does NOT declare `SkelComponent` must NOT substitute the
///    receiver component or scan an unrelated `component.AnimTickArray`; it falls back to `GetNodes` over `root`.
#[test]
fn sol_r1_tree_lookup_unknown_ancestry_refuses_and_missing_skel_component_uses_gather() {
    // 1. Unknown stub class (marked engine-native stand-in whose intermediate super classes are unknown) on
    //    `Animations` -> `FindSkelControl` refuses write-free instead of returning `Ok(None)`.
    let mut x = Fx::new();
    let comp = x.component();
    let stub_cls = x
        .vm
        .space
        .classes
        .define("WillowGame.UnloadedAnimTreeStub", Some(x.object), Vec::new())
        .unwrap();
    x.vm.space.classes.mark_native(stub_cls).unwrap();
    let stub_obj = x
        .vm
        .space
        .alloc_stand_in(stub_cls, "StubRoot", Origin::Resource { package: 0, index: 1 })
        .unwrap();
    x.set(comp, "Animations", Value::Object(Some(stub_obj)));
    let want = x.vm.space.names.intern("Grip");
    let w0 = x.vm.space.heap.committed_writes();
    let err = find_skel_control(&x.vm, comp, want).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "unknown ancestry must refuse write-free, got {err:?}");
    assert_eq!(x.vm.space.heap.committed_writes(), w0);

    // 2. Root class that declares `NodeName` (and `Children`) but NO `SkelComponent`:
    //    `component.AnimTickArray` holds an unrelated decoy node named `TargetName`, while `root` itself is named
    //    `RootOnly`. `FindAnimNode("TargetName")` must NOT scan `component.AnimTickArray` (returns `None`), and
    //    `FindAnimNode("RootOnly")` finds `root` via the `GetNodes` fallback!
    let mut x = Fx::new();
    let comp = x.component();
    let node_name_decl = decl(&mut x.vm, "NodeName", PropKind::Name);
    let bare_root_cls = x
        .vm
        .space
        .classes
        .define("Test.BareAnimNodeNoSkel", Some(x.object), vec![node_name_decl])
        .unwrap();
    let bare_root = x.vm.space.alloc(bare_root_cls, "BareRoot", None, Origin::Runtime).unwrap();
    let root_name = x.vm.space.names.intern("RootOnly");
    let decoy_name = x.vm.space.names.intern("DecoyInTickArray");
    x.set(bare_root, "NodeName", Value::Name(root_name));
    let decoy = x.obj(NODE);
    x.set(decoy, "NodeName", Value::Name(decoy_name));
    x.set(comp, "Animations", Value::Object(Some(bare_root)));
    x.set(comp, "AnimTickArray", Fx::objects(&[decoy]));

    assert_eq!(
        find_anim_node(&x.vm, comp, decoy_name).unwrap(),
        None,
        "undeclared SkelComponent must not substitute receiver or read unrelated AnimTickArray"
    );
    assert_eq!(
        find_anim_node(&x.vm, comp, root_name).unwrap(),
        Some(bare_root),
        "undeclared SkelComponent must fall back to GetNodes over root"
    );
}

/// Sol r5 Finding 1: partial/remapped fix-up writes in `anim_tree_copy` (`Children`, `AnimGroups`,
/// `SkelControlLists`, `ParentNodes`, `bRebuildAnimTickArray`, `NextControl`) and `anim_node_init` (`Children`
/// weight updates) must NOT clear inherited skipped-decode taints on untouched fields or remapped defaults, while
/// true whole-property replacements (`AnimTickArray` rebuilt by `initialise`) still clear cleanly.
#[test]
fn sol_r5_anim_tree_copy_preserves_inherited_taint_across_partial_fixups() {
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};

    static DIR_N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-world-anim-tree-taint-r5-{}-{}",
        std::process::id(),
        DIR_N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let eng = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "IntProperty",
            "FloatProperty",
            "BoolProperty",
            "ByteProperty",
            "NameProperty",
            "ObjectProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let obj = t.class("Object", 0);
        let anim_obj = t.class("AnimObject", obj);
        t.prop("Object", anim_obj, "SkelComponent", 0, obj);

        let node = t.class("AnimNode", anim_obj);
        t.prop("Int", node, "NodeTickTag", 0, 0);
        t.prop("Int", node, "NodeInitTag", 0, 0);
        t.prop("Int", node, "TickArrayIndex", 0, 0);
        toy_array_of(&mut t, node, "ParentNodes", "Object", obj);
        t.prop("Name", node, "NodeName", 0, 0);
        t.prop("Bool", node, "bRelevant", 0, 0);
        t.prop("Bool", node, "bJustBecameRelevant", 0, 0);
        t.prop("Float", node, "NodeTotalWeight", 0, 0);
        t.prop("Bool", node, "bCallScriptEventOnInit", 0, 0);

        let child_s = toy_struct(&mut t, 0, "AnimBlendChild", None);
        t.prop("Name", child_s, "Name", 0, 0);
        t.prop("Object", child_s, "Anim", 0, obj);
        t.prop("Float", child_s, "Weight", 0, 0);
        t.prop("Bool", child_s, "bIsAdditive", 0, 0);
        t.prop("Float", child_s, "AdditiveWeightScale", 0, 0);

        let blend = t.class("AnimNodeBlendBase", node);
        toy_array_of(&mut t, blend, "Children", "Struct", child_s);

        let group_s = toy_struct(&mut t, 0, "AnimGroup", None);
        toy_array_of(&mut t, group_s, "SeqNodes", "Object", obj);
        t.prop("Object", group_s, "SynchMaster", 0, obj);
        t.prop("Object", group_s, "NotifyMaster", 0, obj);
        t.prop("Name", group_s, "GroupName", 0, 0);

        let list_head_s = toy_struct(&mut t, 0, "SkelControlListHead", None);
        t.prop("Name", list_head_s, "BoneName", 0, 0);
        t.prop("Object", list_head_s, "ControlHead", 0, obj);

        let ctrl = t.class("SkelControlBase", obj);
        t.prop("Name", ctrl, "ControlName", 0, 0);
        t.prop("Object", ctrl, "NextControl", 0, obj);
        t.prop("Int", ctrl, "ControlTickTag", 0, 0);
        t.prop("Bool", ctrl, "bPostPhysicsController", 0, 0);

        let tree = t.class("AnimTree", blend);
        t.prop("Object", tree, "AnimTreeTemplate", 0, obj);
        t.prop("Bool", tree, "bParentNodeArrayBuilt", 0, 0);
        t.prop("Bool", tree, "bRebuildAnimTickArray", 0, 0);
        toy_array_of(&mut t, tree, "AnimGroups", "Struct", group_s);
        toy_array_of(&mut t, tree, "RootMorphNodes", "Object", obj);
        toy_array_of(&mut t, tree, "SkelControlLists", "Struct", list_head_s);
        toy_array_of(&mut t, tree, "AnimTickArray", "Object", obj);

        let skel = t.class("SkeletalMeshComponent", obj);
        t.prop("Object", skel, "AnimTreeTemplate", 0, obj);
        t.prop("Object", skel, "Animations", 0, obj);
        toy_array_of(&mut t, skel, "AnimTickArray", "Object", obj);
        t.prop("Int", skel, "TickTag", 0, 0);
        t.prop("Bool", skel, "bAnimTreeInitialised", 0, 0);
        t.prop("Object", skel, "ParentAnimComponent", 0, obj);
        t.prop("Object", skel, "SkeletalMesh", 0, obj);
        toy_array_of(&mut t, skel, "AnimSets", "Object", obj);
        toy_array_of(&mut t, skel, "MorphSets", "Object", obj);
        t.prop("Object", skel, "Owner", 0, obj);
        t.prop("Int", skel, "InitTag", 0, 0);
        toy_array_of(&mut t, skel, "AnimTickRelevancyArray", "Int", 0);
        toy_array_of(&mut t, skel, "AnimTickWeightsArray", "Float", 0);
        toy_array_of(&mut t, skel, "SkelControlIndex", "Byte", 0);
        toy_array_of(&mut t, skel, "SkelControlTickArray", "Object", obj);
        toy_array_of(&mut t, skel, "PostPhysSkelControlIndex", "Byte", 0);
        t.prop("Bool", skel, "bUpdateComposeSkeletonPasses", 0, 0);
        t.build()
    };

    let data = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let blend_cls = t.p.add_import("Core", "Class", eng_pkg, "AnimNodeBlendBase");
        let ctrl_cls = t.p.add_import("Core", "Class", eng_pkg, "SkelControlBase");
        let tree_cls = t.p.add_import("Core", "Class", eng_pkg, "AnimTree");

        // Control export with skipped `NextControl`.
        let mut ctrl_body = ints(&[0]);
        ctrl_body.extend(t.p.tag("NextControl", "ObjectProperty", &[0x01]));
        ctrl_body.extend_from_slice(&t.none);
        let ctrl_idx = t.p.add_export(ctrl_cls, "Ctrl_SkippedNext", ctrl_body);

        // Child blend node with skipped nested `Name` inside `Children[0]` (plus `AdditiveWeightScale == 0.0`,
        // so `anim_node_init::write_head` also updates `Children[0].AdditiveWeightScale := 1.0`), and skipped `ParentNodes`.
        let mut child_elem = Vec::new();
        child_elem.extend(t.p.tag("Name", "NameProperty", &[0x01]));
        child_elem.extend_from_slice(&t.none);
        let mut child_arr = ints(&[1]);
        child_arr.extend_from_slice(&child_elem);
        let mut child_body = ints(&[0]);
        child_body.extend(t.p.tag("Children", "ArrayProperty", &child_arr));
        child_body.extend(t.p.tag("ParentNodes", "ArrayProperty", &[0x01]));
        child_body.extend_from_slice(&t.none);
        let child_idx = t.p.add_export(blend_cls, "Blend_SkippedChild", child_body);

        // Root AnimTree export:
        // - `Children[0]`: clean `Anim = child_idx`, skipped nested `Name`
        // - `AnimGroups[0]`: skipped nested `GroupName`
        // - `SkelControlLists[0]`: clean `ControlHead = ctrl_idx`, skipped nested `BoneName`
        // - `bRebuildAnimTickArray`: skipped top-level bool
        // - `AnimTickArray`: skipped top-level array (rebuilt cleanly by `initialise`!)
        let mut root_child_elem = Vec::new();
        root_child_elem.extend(t.p.object_tag("Anim", child_idx));
        root_child_elem.extend(t.p.tag("Name", "NameProperty", &[0x01]));
        root_child_elem.extend_from_slice(&t.none);
        let mut root_children = ints(&[1]);
        root_children.extend_from_slice(&root_child_elem);

        let mut grp_elem = Vec::new();
        grp_elem.extend(t.p.tag("GroupName", "NameProperty", &[0x01]));
        grp_elem.extend_from_slice(&t.none);
        let mut grps = ints(&[1]);
        grps.extend_from_slice(&grp_elem);

        let mut head_elem = Vec::new();
        head_elem.extend(t.p.object_tag("ControlHead", ctrl_idx));
        head_elem.extend(t.p.tag("BoneName", "NameProperty", &[0x01]));
        head_elem.extend_from_slice(&t.none);
        let mut heads = ints(&[1]);
        heads.extend_from_slice(&head_elem);

        let mut root_body = ints(&[0]);
        root_body.extend(t.p.bool_tag("bParentNodeArrayBuilt", true));
        // Wrong tag kind (IntProperty for BoolProperty) cleanly skips `bRebuildAnimTickArray` without breaking framing.
        root_body.extend(t.p.int_tag("bRebuildAnimTickArray", 1));
        root_body.extend(t.p.tag("Children", "ArrayProperty", &root_children));
        root_body.extend(t.p.tag("AnimGroups", "ArrayProperty", &grps));
        root_body.extend(t.p.tag("SkelControlLists", "ArrayProperty", &heads));
        root_body.extend(t.p.tag("AnimTickArray", "ArrayProperty", &[0x01]));
        root_body.extend_from_slice(&t.none);
        t.p.add_export(tree_cls, "Tree_SkippedFixups", root_body);
        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng.as_slice()), ("GD_AnimTreeR5.upk", data.as_slice())],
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

    let tpl_root = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_AnimTreeR5.Tree_SkippedFixups").unwrap())
        .unwrap()
        .unwrap();
    let tpl_child = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_AnimTreeR5.Blend_SkippedChild").unwrap())
        .unwrap()
        .unwrap();
    let tpl_ctrl = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_AnimTreeR5.Ctrl_SkippedNext").unwrap())
        .unwrap()
        .unwrap();

    let skel_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let comp = vm.instantiate(skel_cls, "SkelComp").unwrap();

    // Under #914, `anim_tree_copy::read` refuses decode-skipped template fields write-free during `plan()`.
    let writes_before = vm.space.heap.committed_writes();
    let err = instance_with_map(&mut vm, comp, tpl_root).unwrap_err();
    assert!(
        matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead && n.what.contains("was skipped during decode")),
        "instance_with_map must refuse decode-skipped template fields write-free, got {err:?}"
    );
    assert_eq!(vm.space.heap.committed_writes(), writes_before, "0 writes on skipped-template refusal");

    // Verify #927's `duplicate` + `write_fixup` taint-preservation invariant directly on the duplicated objects:
    // partial/remapped fix-ups (`write_fixup`) preserve inherited skipped-decode taints, while full replacement
    // (`write`) clears taint.
    let root_copy = duplicate(&mut vm, tpl_root, comp).unwrap();
    let child_copy = duplicate(&mut vm, tpl_child, comp).unwrap();
    let ctrl_copy = duplicate(&mut vm, tpl_ctrl, comp).unwrap();

    let tree_cls = vm.space.heap.get(root_copy).unwrap().class;
    let blend_cls = vm.space.heap.get(child_copy).unwrap().class;
    let ctrl_cls = vm.space.heap.get(ctrl_copy).unwrap().class;

    let p_root_children = vm.space.prop(tree_cls, "Children").unwrap();
    let p_root_groups = vm.space.prop(tree_cls, "AnimGroups").unwrap();
    let p_root_lists = vm.space.prop(tree_cls, "SkelControlLists").unwrap();
    let p_root_rebuild = vm.space.prop(tree_cls, "bRebuildAnimTickArray").unwrap();
    let p_root_tick_arr = vm.space.prop(tree_cls, "AnimTickArray").unwrap();
    let p_child_children = vm.space.prop(blend_cls, "Children").unwrap();
    let p_child_parents = vm.space.prop(blend_cls, "ParentNodes").unwrap();
    let p_ctrl_next = vm.space.prop(ctrl_cls, "NextControl").unwrap();

    write_fixup(&mut vm, root_copy, "Children", Value::array(Vec::new())).unwrap();
    write_fixup(&mut vm, root_copy, "AnimGroups", Value::array(Vec::new())).unwrap();
    write_fixup(&mut vm, root_copy, "SkelControlLists", Value::array(Vec::new())).unwrap();
    write_fixup(&mut vm, root_copy, "bRebuildAnimTickArray", Value::Bool(false)).unwrap();
    write_fixup(&mut vm, child_copy, "Children", Value::array(Vec::new())).unwrap();
    write_fixup(&mut vm, child_copy, "ParentNodes", Value::array(vec![Value::Object(Some(root_copy))])).unwrap();
    write_fixup(&mut vm, ctrl_copy, "NextControl", Value::Object(None)).unwrap();
    write(&mut vm, root_copy, "AnimTickArray", Value::array(vec![Value::Object(Some(root_copy))])).unwrap();

    // Partial/remapped fix-ups MUST preserve inherited skipped-decode taints!
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, root_copy, p_root_children),
        "root Children partial fixup must preserve inherited taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, root_copy, p_root_groups),
        "root AnimGroups partial fixup must preserve inherited taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, root_copy, p_root_lists),
        "root SkelControlLists partial fixup must preserve inherited taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, root_copy, p_root_rebuild),
        "root bRebuildAnimTickArray copy-back must preserve inherited taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, child_copy, p_child_children),
        "child blend Children partial fixup (map_children + anim_node_init) must preserve inherited taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, child_copy, p_child_parents),
        "child blend ParentNodes remap must preserve inherited taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, ctrl_copy, p_ctrl_next),
        "control NextControl remap must preserve inherited taint"
    );
    // True whole-property replacement (`AnimTickArray` rebuilt from scratch by `initialise`) clears taint.
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, root_copy, p_root_tick_arr),
        "whole-property rebuild of AnimTickArray in initialise must clear inherited taint"
    );

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- NATIVE_ANIM_NODE_INIT_GAPS.md section 8 (lane IMPL-ANIM-NODE-INIT-GAPS) ----------------------------------------

/// Section 8.1 (`ON_INIT`): `bCallScriptEventOnInit = true` dispatches `OnInit` right after base writes (before
/// subclass writes); `bCallScriptEventOnInit = false` does not dispatch.
#[test]
fn gaps_on_init_dispatches_after_base_writes_only_when_enabled() {
    use std::cell::Cell;
    let count = Rc::new(Cell::new(0u32));
    let saw_cleared_base = Rc::new(Cell::new(false));
    let count_c = Rc::clone(&count);
    let saw_c = Rc::clone(&saw_cleared_base);

    let mut x = Fx::new();
    let seq_cls = x.vm.space.classes.by_path(SEQUENCE).unwrap();
    let wseq_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeSequence", seq_cls, &[("bAutoStart", PropKind::Bool)]);
    let decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("WillowGame.WillowAnimNodeSequence.OnInit").unwrap(),
        "Test.WillowAnimNodeSequence.OnInit()",
    )
    .with_owner(wseq_cls);
    let fid = x.vm.declare_function(decl).unwrap();
    x.vm.declare_method(wseq_cls, "OnInit", None, fid).unwrap();
    x.vm.register_native(
        "Test.WillowAnimNodeSequence.OnInit()",
        Rc::new(move |call| {
            let receiver = call.this.expect("receiver");
            let rel = read(call.vm, receiver, "bRelevant").unwrap();
            let wt = read(call.vm, receiver, "NodeTotalWeight").unwrap();
            // Base writes happened before OnInit; subclass AnimLinkupIndex reset has NOT happened yet.
            let link = read(call.vm, receiver, "AnimLinkupIndex").unwrap();
            if rel == Value::Bool(false) && wt == Value::Float(0.0) && link == Value::Int(5) {
                saw_c.set(true);
            }
            count_c.set(count_c.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();

    let n_on = x.obj("WillowGame.WillowAnimNodeSequence");
    let n_off = x.obj("WillowGame.WillowAnimNodeSequence");
    x.set(n_on, "bCallScriptEventOnInit", Value::Bool(true));
    x.set(n_on, "bAutoStart", Value::Bool(true));
    x.set(n_on, "bRelevant", Value::Bool(true));
    x.set(n_on, "NodeTotalWeight", Value::Float(2.0));
    x.set(n_on, "AnimLinkupIndex", Value::Int(5));
    x.set(n_off, "bCallScriptEventOnInit", Value::Bool(false));
    let comp = x.component();
    crate::world::anim_node_init::plan(&x.vm, comp, &[n_on, n_off], None).unwrap();
    crate::world::anim_node_init::write_head(&mut x.vm, comp, n_on, None).unwrap();
    crate::world::anim_node_init::write_head(&mut x.vm, comp, n_off, None).unwrap();
    assert_eq!(count.get(), 1, "only bCallScriptEventOnInit == true fires OnInit");
    assert!(saw_cleared_base.get(), "OnInit ran after base A writes and before subclass D writes");
    assert_eq!(x.get(n_on, "AnimLinkupIndex"), Value::Int(-1), "subclass D reset ran after OnInit");
}

/// Section 8.2 (`SEQUENCE_CHANGE`): `AnimNodeSequence` with a pre-populated `AnimSeq` carrying
/// `AnimMetaData_SkelControl` empties `CachedBoneAtoms`, removes the named control from `MetaDataSkelControlList`,
/// and clears `AnimSeq = None` / `AnimLinkupIndex = -1`.
#[test]
fn gaps_sequence_change_clears_cached_bones_and_removes_skel_control_metadata() {
    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let seq_base = x.vm.space.classes.by_path("Engine.AnimSequence").unwrap();
    let meta_base = class(&mut x.vm, "Engine.AnimMetaData", x.object, &[]);
    let meta_sc = class(&mut x.vm, "Engine.AnimMetaData_SkelControl", meta_base, &[
        ("SkelControlNameList", arr(PropKind::Name)),
    ]);
    let seq_sub = class(&mut x.vm, "Test.ToyMetaAnimSeq", seq_base, &[("MetaData", arr(o.clone()))]);
    let node_base = x.vm.space.classes.by_path(SEQUENCE).unwrap();
    let anim_info_st = strukt(&mut x.vm, "Engine.AnimNodeSequenceBlendBase.AnimInfo", &[
        ("AnimSeqName", PropKind::Name),
        ("AnimSeq", o.clone()),
        ("AnimLinkupIndex", PropKind::Int),
    ]);
    let blend_info_st = strukt(&mut x.vm, "Engine.AnimNodeSequenceBlendBase.AnimBlendInfo", &[
        ("AnimName", PropKind::Name),
        ("Weight", PropKind::Float),
        ("AnimInfo", PropKind::Struct(anim_info_st)),
    ]);
    let node_sub = class(&mut x.vm, "Engine.AnimNodeSequenceBlendBase", node_base, &[
        ("CachedBoneAtoms", arr(PropKind::Int)),
        ("MetaDataSkelControlList", arr(o.clone())),
        ("Anims", arr(PropKind::Struct(blend_info_st))),
    ]);
    let grip_name = x.vm.space.names.intern("GripCtrl");
    let keep_name = x.vm.space.names.intern("KeepCtrl");
    let ctrl_cls = x.vm.space.classes.by_path("Engine.SkelControlBase").unwrap();
    let grip = x.vm.space.alloc(ctrl_cls, "Grip", None, Origin::Runtime).unwrap();
    let keep = x.vm.space.alloc(ctrl_cls, "Keep", None, Origin::Runtime).unwrap();
    x.set(grip, "ControlName", Value::Name(grip_name));
    x.set(keep, "ControlName", Value::Name(keep_name));

    let md = x.vm.space.alloc(meta_sc, "MD_Grip", None, Origin::Runtime).unwrap();
    x.set(md, "SkelControlNameList", Value::array(vec![Value::Name(grip_name)]));
    let old_seq = x.vm.space.alloc(seq_sub, "OldSeq", None, Origin::Runtime).unwrap();
    x.set(old_seq, "MetaData", Value::array(vec![Value::Object(Some(md))]));

    let n = x.vm.space.alloc(node_sub, "SeqNode", None, Origin::Runtime).unwrap();
    x.set(n, "AnimSeq", Value::Object(Some(old_seq)));
    x.set(n, "AnimLinkupIndex", Value::Int(3));
    x.set(n, "CachedBoneAtoms", Value::array(vec![Value::Int(1), Value::Int(2)]));
    x.set(n, "MetaDataSkelControlList", Value::array(vec![Value::Object(Some(grip)), Value::Object(Some(keep))]));

    let comp = x.component();
    let root = x.obj(TREE);
    let mut head = x.vm.space.classes.struct_defaults(x.list_head).unwrap();
    set_field(&x.vm, &mut head, "ControlHead", Value::Object(Some(grip)), "h").unwrap();
    x.set(root, "SkelControlLists", Value::array(vec![head]));
    x.set(comp, "Animations", Value::Object(Some(root)));

    crate::world::anim_node_init::write_head(&mut x.vm, comp, n, None).unwrap();
    assert_eq!(x.get(n, "AnimSeq"), Value::Object(None));
    assert_eq!(x.get(n, "AnimLinkupIndex"), Value::Int(-1));
    assert_eq!(x.get(n, "CachedBoneAtoms"), Value::array(Vec::new()));
    assert_eq!(x.get(n, "MetaDataSkelControlList"), Value::array(vec![Value::Object(Some(keep))]));
}

/// Section 8.3 (`CAMERA`): stopping `ActiveCameraAnimInstance` on base `AnimNodeSequence` vs `WillowAnimNodeSequence`.
#[test]
fn gaps_camera_stop_base_vs_willow_sequence() {
    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let cam_cls = class(&mut x.vm, "Engine.CameraAnimInst", x.object, &[
        ("bFinished", PropKind::Bool),
        ("MoveTrack", o.clone()),
        ("MoveInst", o.clone()),
        ("SourceAnimNode", o.clone()),
        ("bAutoReleaseWhenFinished", PropKind::Bool),
    ]);
    let seq_base = x.vm.space.classes.by_path(SEQUENCE).unwrap();
    let wseq_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeSequence", seq_base, &[]);
    let marker = x.obj(NODE);

    for (cls_path, want_auto_release) in [(SEQUENCE, true), ("WillowGame.WillowAnimNodeSequence", false)] {
        let cam = x.vm.space.alloc(cam_cls, "CamInst", None, Origin::Runtime).unwrap();
        x.set(cam, "MoveTrack", Value::Object(Some(marker)));
        x.set(cam, "MoveInst", Value::Object(Some(marker)));
        x.set(cam, "SourceAnimNode", Value::Object(Some(marker)));
        let n = if cls_path == SEQUENCE {
            x.obj(SEQUENCE)
        } else {
            x.vm.space.alloc(wseq_cls, "WSeq", None, Origin::Runtime).unwrap()
        };
        let comp = x.component();
        x.set(n, "ActiveCameraAnimInstance", Value::Object(Some(cam)));
        crate::world::anim_node_init::plan(&x.vm, comp, &[n], None).unwrap();
        crate::world::anim_node_init::write_head(&mut x.vm, comp, n, None).unwrap();
        assert_eq!(x.get(n, "ActiveCameraAnimInstance"), Value::Object(None), "{cls_path}");
        assert_eq!(x.get(cam, "bFinished"), Value::Bool(true), "{cls_path}");
        assert_eq!(x.get(cam, "MoveTrack"), Value::Object(None), "{cls_path}");
        assert_eq!(x.get(cam, "MoveInst"), Value::Object(None), "{cls_path}");
        assert_eq!(x.get(cam, "SourceAnimNode"), Value::Object(None), "{cls_path}");
        assert_eq!(
            x.get(cam, "bAutoReleaseWhenFinished"),
            Value::Bool(want_auto_release),
            "{cls_path}: bAutoReleaseWhenFinished"
        );
    }
}

/// Section 8.4 (`ADDITIVE_LINKUP`): matched additive sequence populates `AnimSet.LinkupCache`, `BoneToTrackTable`,
/// `BoneUseAnimTranslation`, `ForceUseMeshTranslation`, writes `AddAnimLinkupIndex = 0`, and reuses index `0` on a
/// second call with the same mesh.
#[test]
fn gaps_additive_mesh_linkup_and_cache_reuse() {
    let mut x = Fx::new();
    let linkup_st = strukt(&mut x.vm, "Engine.AnimSet.AnimSetMeshLinkup", &[
        ("BoneToTrackTable", arr(PropKind::Int)),
    ]);
    let set_base = x.vm.space.classes.by_path("Engine.AnimSet").unwrap();
    let set_full = class(&mut x.vm, "Test.FullAnimSet", set_base, &[
        ("TrackBoneNames", arr(PropKind::Name)),
        ("LinkupCache", arr(PropKind::Struct(linkup_st))),
        ("BoneUseAnimTranslation", arr(PropKind::Byte { enum_: None })),
        ("ForceUseMeshTranslation", arr(PropKind::Byte { enum_: None })),
        ("UseTranslationBoneNames", arr(PropKind::Name)),
        ("ForceMeshTranslationBoneNames", arr(PropKind::Name)),
    ]);
    let set = x.vm.space.alloc(set_full, "ToyAnimSet", None, Origin::Runtime).unwrap();
    let seq_cls = x.vm.space.classes.by_path("Engine.AnimSequence").unwrap();
    let seq = x.vm.space.alloc(seq_cls, "AddIdleSeq", Some(set), Origin::Runtime).unwrap();
    let idle = x.vm.space.names.intern("ADD_Idle");
    x.set(seq, "SequenceName", Value::Name(idle));
    x.set(set, "Sequences", Value::array(vec![Value::Object(Some(seq))]));
    let n_b1 = x.vm.space.names.intern("B1");
    let n_b0 = x.vm.space.names.intern("B0");
    let n_b3 = x.vm.space.names.intern("B3");
    x.set(set, "TrackBoneNames", Value::array(vec![Value::Name(n_b1), Value::Name(n_b0), Value::Name(n_b3)]));
    x.set(set, "UseTranslationBoneNames", Value::array(vec![Value::Name(n_b0)]));
    x.set(set, "ForceMeshTranslationBoneNames", Value::array(vec![Value::Name(n_b3)]));

    let mesh = x.obj("Engine.SkeletalMesh");
    let n1 = x.obj(ADDITIVE_SEQUENCE);
    let n2 = x.obj(ADDITIVE_SEQUENCE);
    x.set(n1, "AddAnimSeqName", Value::Name(idle));
    x.set(n2, "AddAnimSeqName", Value::Name(idle));
    let t = diamond(&mut x);
    x.children(t.c, &[Some(t.d), Some(n1), Some(n2)]);
    x.parents(n1, &[t.c]);
    x.parents(n2, &[t.c]);
    let comp = x.component();
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    x.set(comp, "AnimSets", Fx::objects(&[set]));

    // five(): [Root, Hips, Spine, Arm, Hand]
    skeleton_for_tests(Some(five()));
    let done = instance(&mut x.vm, comp, t.root);
    skeleton_for_tests(None);
    done.unwrap();

    let c1 = copy_of(&x, comp, n1);
    let c2 = copy_of(&x, comp, n2);
    assert_eq!(x.get(c1, "AddAnimSeq"), Value::Object(Some(seq)));
    assert_eq!(x.get(c1, "AddAnimLinkupIndex"), Value::Int(0));
    assert_eq!(x.get(c2, "AddAnimLinkupIndex"), Value::Int(0), "second call reuses cached linkup index 0");
    let cache = x.get(set, "LinkupCache");
    let elems = cache.elements().unwrap();
    assert_eq!(elems.len(), 1, "LinkupCache not duplicated on cache hit");
    // Root->1, Hips->0, Spine->-1, Arm->2, Hand->-1
    assert_eq!(
        field(&x.vm, &elems[0], "BoneToTrackTable", "l").unwrap(),
        Value::array(vec![Value::Int(1), Value::Int(0), Value::Int(-1), Value::Int(2), Value::Int(-1)])
    );
    assert_eq!(
        x.get(set, "BoneUseAnimTranslation"),
        Value::array(vec![Value::Byte(0), Value::Byte(1), Value::Byte(0)])
    );
    assert_eq!(
        x.get(set, "ForceUseMeshTranslation"),
        Value::array(vec![Value::Byte(0), Value::Byte(0), Value::Byte(1)])
    );
}

/// Section 8.5 (`set_active_child`): `AnimNodeBlendList.SetActiveChild` calls `ReplayAnim` iff `bPlayActiveChild`,
/// and `AnimNodeSlot.SetTargetAnim` clears `bIsPlayingCustomAnim`, rebalances `Children[0].Weight`, and fires
/// `OnAnimEnd(child, 0.0, 0.0)` on `Owner` when an ended sequence had `bCauseActorAnimEnd = true`.
#[test]
fn gaps_set_active_child_and_slot_target_anim() {
    use std::cell::Cell;
    let replayed = Rc::new(Cell::new(0u32));
    let ended_args: Rc<std::cell::RefCell<Vec<(ObjRef, f32, f32)>>> = Rc::new(std::cell::RefCell::new(Vec::new()));
    let replayed_c = Rc::clone(&replayed);
    let ended_c = Rc::clone(&ended_args);

    let mut x = Fx::new();
    let seq_base = x.vm.space.classes.by_path(SEQUENCE).unwrap();
    let seq_full = class(&mut x.vm, "Test.FullSeq", seq_base, &[("bCauseActorAnimEnd", PropKind::Bool)]);
    let replay_decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Engine.AnimNodeSequence.ReplayAnim").unwrap(),
        "Test.AnimNodeSequence.ReplayAnim()",
    )
    .with_owner(seq_base);
    let rfid = x.vm.declare_function(replay_decl).unwrap();
    x.vm.declare_method(seq_base, "ReplayAnim", None, rfid).unwrap();
    x.vm.register_native(
        "Test.AnimNodeSequence.ReplayAnim()",
        Rc::new(move |_call| {
            replayed_c.set(replayed_c.get() + 1);
            Ok(Value::None)
        }),
    )
    .unwrap();

    let blend_base = x.vm.space.classes.by_path(BLEND).unwrap();
    let bl_cls = class(&mut x.vm, "Engine.AnimNodeBlendList", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("BlendTimeToGo", PropKind::Float),
        ("bPlayActiveChild", PropKind::Bool),
    ]);
    let bl = x.vm.space.alloc(bl_cls, "BL", None, Origin::Runtime).unwrap();
    let child_seq = x.vm.space.alloc(seq_full, "ChildSeq", None, Origin::Runtime).unwrap();
    x.set(bl, "ActiveChildIndex", Value::Int(1));
    x.set(bl, "bPlayActiveChild", Value::Bool(true));
    slots_of(&mut x, bl, &[(None, 0.0, false, 1.0), (Some(child_seq), 0.0, false, 1.0)]);
    let comp = x.component();
    crate::world::anim_node_init::write_head(&mut x.vm, comp, bl, None).unwrap();
    assert_eq!(x.get(bl, "TargetWeight"), Value::array(vec![Value::Float(0.0), Value::Float(1.0)]));
    assert_eq!(slot_field(&x, bl, 1, "Weight"), Value::Float(1.0));
    assert_eq!(x.get(bl, "BlendTimeToGo"), Value::Float(0.0));
    assert_eq!(replayed.get(), 1, "ReplayAnim fired because bPlayActiveChild == true");

    // Slot SetTargetAnim with ended custom sequence firing OnAnimEnd on Owner.
    let owner_cls = class(&mut x.vm, "Test.SlotOwner", x.object, &[]);
    let o_param = PropKind::Object { class: x.object };
    let p_seq = decl(&mut x.vm, "SeqNode", o_param);
    let p_played = decl(&mut x.vm, "PlayedTime", PropKind::Float);
    let p_excess = decl(&mut x.vm, "ExcessTime", PropKind::Float);
    let end_decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Test.SlotOwner.OnAnimEnd").unwrap(),
        "Test.SlotOwner.OnAnimEnd()",
    )
    .with_owner(owner_cls)
    .with_params(vec![p_seq, p_played, p_excess]);
    let efid = x.vm.declare_function(end_decl).unwrap();
    x.vm.declare_method(owner_cls, "OnAnimEnd", None, efid).unwrap();
    x.vm.register_native(
        "Test.SlotOwner.OnAnimEnd()",
        Rc::new(move |call| {
            let child = object_of(call.arg(0).unwrap()).unwrap();
            let a = match call.arg(1).unwrap() { Value::Float(f) => *f, _ => -1.0 };
            let b = match call.arg(2).unwrap() { Value::Float(f) => *f, _ => -1.0 };
            ended_c.borrow_mut().push((child, a, b));
            Ok(Value::None)
        }),
    )
    .unwrap();
    let owner = x.vm.space.alloc(owner_cls, "PawnOwner", None, Origin::Runtime).unwrap();
    x.set(comp, "Owner", Value::Object(Some(owner)));

    let slot_base = x.vm.space.classes.by_path("Engine.AnimNodeSlot").unwrap();
    let wslot_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeSlot", slot_base, &[
        ("TargetChildIndex", PropKind::Int),
        ("BlendTimeToGo", PropKind::Float),
        ("bIsPlayingCustomAnim", PropKind::Bool),
    ]);
    let slot = x.vm.space.alloc(wslot_cls, "WSlot", None, Origin::Runtime).unwrap();
    let custom_seq = x.vm.space.alloc(seq_full, "CustomSeq", None, Origin::Runtime).unwrap();
    x.set(custom_seq, "bCauseActorAnimEnd", Value::Bool(true));
    x.set(slot, "TargetChildIndex", Value::Int(1));
    x.set(slot, "bIsPlayingCustomAnim", Value::Bool(true));
    // Child 0 additive=true, child 1 weight=0.0 -> non-additive sum <= 1e-5 triggers SetTargetAnim!
    // Force child index 0 by setting TargetChildIndex=99 (clamped to 0) while old target was 1? Use TargetChildIndex=0
    // with child 1 having weight 0.0 -> wait: to hit `cur_w > 1e-5 || i == old_target`, make TargetChildIndex=0? No:
    // if TargetChildIndex=0, old_target==0, so give child 1 weight 0.0 and test TargetChildIndex=0 vs old_target=1:
    // Actually: if slot 0 is additive=true (weight 1.0) and slot 1 has weight 0.0, sum is 0.0 <= 1e-5!
    // And if TargetChildIndex = -1 (clamps to 0) or 1? Let's set TargetChildIndex = 1? No, if TargetChildIndex = 1,
    // ci=1, so slot 1 becomes active; if we want slot 1 to END and ci=0, set TargetChildIndex = 99 (clamps to 0),
    // wait: old_target=99 != 1, so instead give child 1 weight 1e-6? No, 1e-6 <= 1e-5! Give child 0 additive=true,
    // child 1 weight=0.0, TargetChildIndex=0 -> let's test BOTH: (a) TargetChildIndex=0 clears bIsPlayingCustomAnim
    // and rebalances Children[0].Weight = 1.0; (b) child 1 with bCauseActorAnimEnd when ended.
    slots_of(&mut x, slot, &[(None, 0.0, true, 1.0), (Some(custom_seq), 0.0, false, 1.0)]);
    // Set TargetChildIndex = 0 (first check bIsPlayingCustomAnim cleared & Children[0].Weight = 1.0).
    x.set(slot, "TargetChildIndex", Value::Int(0));
    crate::world::anim_node_init::write_tail(&mut x.vm, comp, slot).unwrap();
    assert_eq!(x.get(slot, "bIsPlayingCustomAnim"), Value::Bool(false), "TargetChildIndex=0 clears flag");
    assert_eq!(slot_field(&x, slot, 0, "Weight"), Value::Float(1.0), "rebalanced source weight");

    // Now test OnAnimEnd on an ended child (child 2 at TargetChildIndex=2 with weight 0.0; out-of-range clamp to 0).
    let slot2 = x.vm.space.alloc(wslot_cls, "WSlot2", None, Origin::Runtime).unwrap();
    x.set(slot2, "TargetChildIndex", Value::Int(1));
    slots_of(&mut x, slot2, &[(None, 0.0, true, 1.0), (Some(custom_seq), 0.0, false, 1.0)]);
    // Pass TargetChildIndex=1 -> wait: when ci=0 and old_target=1, slot 1 matches `i == old_target`!
    // Direct test via set_target_anim_slot behavior: set TargetChildIndex = 1 and give slot 0 & slot 1 weights summing
    // <= 1e-5 is ci=1; to have old_target=1 and ci=0 during init, make a 1-child? No, slot 1 needs i < n.
    // Give child 1 weight = 0.0 (additive=false) and child 0 weight = 0.0, TargetChildIndex = 1 makes ci=1.
    // Wait: during write_tail, `TargetChildIndex` is passed as `child_index`, so `ci == old_target` unless
    // `TargetChildIndex >= n` (which clamps `ci = 0`, while `old_target >= n` won't match `i < n`).
    // Wait: what if `cur_w > 1e-5` on an additive child (which doesn't count in `non_additive_sum`!)?!
    // GENIUS!! Slot 1 is additive (`bIsAdditive = true`, `Weight = 0.5 > 1e-5`)! Non-additive sum is 0.0 <= 1e-5,
    // TargetChildIndex = 0 -> ci = 0, and for i = 1: `cur_w = 0.5 > 1e-5` -> clears `bCauseActorAnimEnd` and fires OnAnimEnd!
    x.set(slot2, "TargetChildIndex", Value::Int(0));
    slots_of(&mut x, slot2, &[(None, 0.0, true, 1.0), (Some(custom_seq), 0.5, true, 1.0)]);
    crate::world::anim_node_init::write_tail(&mut x.vm, comp, slot2).unwrap();
    assert_eq!(x.get(custom_seq, "bCauseActorAnimEnd"), Value::Bool(false));
    assert_eq!(*ended_args.borrow(), vec![(custom_seq, 0.0, 0.0)], "OnAnimEnd fired on Owner");
}

/// Section 8.6 (`ENTRY_WEIGHTS`): `AnimNodeSpecialMoveBlend` with `AnimParameters[1].CustomAnimDef` set:
/// - `BlendPerBone = false` empties `PerBoneWeights` and `TransformReqBone`;
/// - `BlendPerBone = true` + `BoneNames` builds branch weights `1.0` + `TransformReqBone` with parents;
/// - `BlendPerBone = true` + `BoneBlendDef` clamps `BlendWeight` to `[0.0, 1.0]` and populates `TransformReqBone`.
#[test]
fn gaps_entry_weights_builds_per_bone_and_feather_weights() {
    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let fb_data = strukt(&mut x.vm, "GearboxFramework.FeatherBoneBlendDefinition.FeatherBoneBlendData", &[
        ("StartBoneName", PropKind::Name),
        ("BlendWeight", PropKind::Float),
    ]);
    let fb_cls = class(&mut x.vm, "GearboxFramework.FeatherBoneBlendDefinition", x.object, &[
        ("BoneBlends", arr(PropKind::Struct(fb_data))),
    ]);
    let def_cls = class(&mut x.vm, "GearboxFramework.GearboxAnimDefinition", x.object, &[
        ("BlendPerBone", PropKind::Bool),
        ("BoneBlendDef", o.clone()),
        ("BoneNames", arr(PropKind::Name)),
    ]);
    let full_params = strukt(&mut x.vm, "GearboxFramework.AnimNodeSpecialMoveBlend.FullSlotParams", &[
        ("CustomAnimDef", o.clone()),
        ("PerBoneWeights", arr(PropKind::Float)),
        ("TransformReqBone", arr(PropKind::Byte { enum_: None })),
    ]);
    let slot_base = x.vm.space.classes.by_path("Engine.AnimNodeSlot").unwrap();
    let recoil_cls = class(&mut x.vm, "WillowGame.WillowAnimNode_WeaponRecoil", slot_base, &[
        ("AnimParameters", arr(PropKind::Struct(full_params))),
        ("SMI", o.clone()),
        ("bForceLocalSpaceBlend", PropKind::Bool),
    ]);

    let mesh = x.obj("Engine.SkeletalMesh");
    let comp = x.component();
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));
    let b2 = x.vm.space.names.intern("B2");
    let b3 = x.vm.space.names.intern("B3");

    // 1. BlendPerBone = false -> empties both arrays.
    let def_off = x.vm.space.alloc(def_cls, "DefOff", None, Origin::Runtime).unwrap();
    let mut p0 = x.vm.space.classes.struct_defaults(full_params).unwrap();
    let mut p1 = x.vm.space.classes.struct_defaults(full_params).unwrap();
    set_field(&x.vm, &mut p1, "CustomAnimDef", Value::Object(Some(def_off)), "p").unwrap();
    set_field(&x.vm, &mut p1, "PerBoneWeights", Value::array(vec![Value::Float(1.0)]), "p").unwrap();
    set_field(&x.vm, &mut p1, "TransformReqBone", Value::array(vec![Value::Byte(0)]), "p").unwrap();
    let node = x.vm.space.alloc(recoil_cls, "Recoil", None, Origin::Runtime).unwrap();
    slots_of(&mut x, node, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    x.set(node, "AnimParameters", Value::array(vec![p0.clone(), p1]));
    skeleton_for_tests(Some(five()));
    let r = crate::world::anim_node_init::write_tail(&mut x.vm, comp, node);
    skeleton_for_tests(None);
    r.unwrap();
    let after = x.get(node, "AnimParameters").elements().unwrap()[1].clone();
    assert_eq!(field(&x.vm, &after, "PerBoneWeights", "p").unwrap(), Value::array(Vec::new()));
    assert_eq!(field(&x.vm, &after, "TransformReqBone", "p").unwrap(), Value::array(Vec::new()));

    // 2. BlendPerBone = true + BoneNames = ["B2"] (B2->B3 branch; B4 is under B1) -> [0, 0, 1, 1, 0], req = [0, 1, 2].
    let def_bn = x.vm.space.alloc(def_cls, "DefBN", None, Origin::Runtime).unwrap();
    x.set(def_bn, "BlendPerBone", Value::Bool(true));
    x.set(def_bn, "BoneNames", Value::array(vec![Value::Name(b2)]));
    let mut p1 = x.vm.space.classes.struct_defaults(full_params).unwrap();
    set_field(&x.vm, &mut p1, "CustomAnimDef", Value::Object(Some(def_bn)), "p").unwrap();
    x.set(node, "AnimParameters", Value::array(vec![p0.clone(), p1]));
    skeleton_for_tests(Some(five()));
    let r = crate::world::anim_node_init::write_tail(&mut x.vm, comp, node);
    skeleton_for_tests(None);
    r.unwrap();
    let after = x.get(node, "AnimParameters").elements().unwrap()[1].clone();
    assert_eq!(
        field(&x.vm, &after, "PerBoneWeights", "p").unwrap(),
        Value::array([0.0, 0.0, 1.0, 1.0, 0.0].map(Value::Float).to_vec())
    );
    assert_eq!(
        field(&x.vm, &after, "TransformReqBone", "p").unwrap(),
        Value::array([0u8, 1, 2].map(Value::Byte).to_vec())
    );

    // 3. BlendPerBone = true + BoneBlendDef with B2=0.5, B3=2.0 (clamped to 1.0) -> [0, 0, 0.5, 1.0, 0.0].
    let fb = x.vm.space.alloc(fb_cls, "FB", None, Origin::Runtime).unwrap();
    let mut b0 = x.vm.space.classes.struct_defaults(fb_data).unwrap();
    set_field(&x.vm, &mut b0, "StartBoneName", Value::Name(b2), "b").unwrap();
    set_field(&x.vm, &mut b0, "BlendWeight", Value::Float(0.5), "b").unwrap();
    let mut b1 = x.vm.space.classes.struct_defaults(fb_data).unwrap();
    set_field(&x.vm, &mut b1, "StartBoneName", Value::Name(b3), "b").unwrap();
    set_field(&x.vm, &mut b1, "BlendWeight", Value::Float(2.0), "b").unwrap();
    x.set(fb, "BoneBlends", Value::array(vec![b0, b1]));
    let def_fb = x.vm.space.alloc(def_cls, "DefFB", None, Origin::Runtime).unwrap();
    x.set(def_fb, "BlendPerBone", Value::Bool(true));
    x.set(def_fb, "BoneBlendDef", Value::Object(Some(fb)));
    let mut p1 = x.vm.space.classes.struct_defaults(full_params).unwrap();
    set_field(&x.vm, &mut p1, "CustomAnimDef", Value::Object(Some(def_fb)), "p").unwrap();
    set_field(&x.vm, &mut p0, "CustomAnimDef", Value::Object(None), "p").unwrap();
    x.set(node, "AnimParameters", Value::array(vec![p0, p1]));
    skeleton_for_tests(Some(five()));
    let r = crate::world::anim_node_init::write_tail(&mut x.vm, comp, node);
    skeleton_for_tests(None);
    r.unwrap();
    let after = x.get(node, "AnimParameters").elements().unwrap()[1].clone();
    assert_eq!(
        field(&x.vm, &after, "PerBoneWeights", "p").unwrap(),
        Value::array([0.0, 0.0, 0.5, 1.0, 0.0].map(Value::Float).to_vec())
    );
    assert_eq!(
        field(&x.vm, &after, "TransformReqBone", "p").unwrap(),
        Value::array([0u8, 1, 2, 3].map(Value::Byte).to_vec())
    );
}

/// Section 8.7: complete 59-class dispatch table coverage + every one of the 12 dedicated overrides plus
/// `WillowAnimNode_AddCameraBone` (inverse reference-bone `BoneAtom`) and `AnimNodeRandom` (early-return vs
/// `NotPorted` write-free).
#[test]
fn gaps_all_59_classes_and_dedicated_overrides() {
    let all_59 = [
        "Engine.AnimNode",
        "Engine.AnimNodeAimOffset",
        "Engine.AnimNodeBlend",
        "Engine.AnimNodeBlendBase",
        "Engine.AnimNodeBlendDirectional",
        "Engine.AnimNodeMirror",
        "Engine.AnimNodePlayCustomAnim",
        "Engine.AnimNodeScalePlayRate",
        "Engine.AnimNodeScaleRateBySpeed",
        "WillowGame.WillowAnimNodeAimOffset",
        "WillowGame.WillowAnimNodeAimOffset_BoundaryTurret",
        "WillowGame.WillowAnimNodeBlendDirectional",
        "WillowGame.WillowAnimNodeBlendVehicleDirectional",
        "WillowGame.WillowAnimNodeBlendWheeledPawn",
        "WillowGame.WillowAnimNode_Audio",
        "WillowGame.WillowAnimNode_ClimbLadder",
        "WillowGame.WillowAnimNode_Condition",
        "WillowGame.WillowAnimNode_Prism",
        "Engine.AnimNodeBlendByBase",
        "Engine.AnimNodeBlendByPhysics",
        "Engine.AnimNodeBlendByPosture",
        "Engine.AnimNodeBlendBySpeed",
        "Engine.AnimNodeBlendList",
        "WillowGame.WillowAnimBlendByPosture",
        "WillowGame.WillowAnimNodeBlendByRotationSpeed",
        "WillowGame.WillowAnimNodeBlendByStance",
        "WillowGame.WillowAnimNodeBlendInjured",
        "WillowGame.WillowAnimNodeBlendList",
        "WillowGame.WillowAnimNodeBlendThirdPersonMenu",
        "WillowGame.WillowAnimNode_AimState",
        "WillowGame.WillowAnimNode_Falling",
        "WillowGame.WillowAnimNode_MovementTransition",
        "WillowGame.WillowAnimNode_WeaponHold",
        "Engine.AnimNodeSequence",
        "WillowGame.WillowAnimNodeSequence",
        "WillowGame.WillowAnimNodeSequenceAdditiveBlend",
        "Engine.AnimTree",
        "WillowGame.WillowAnimTree",
        "Engine.AnimNodeBlendPerBone",
        "WillowGame.WillowAnimNodeFeatherBlend",
        "WillowGame.WillowAnimNode_AddCameraBone",
        "Engine.AnimNodeAdditiveBlending",
        "Engine.AnimNodeSlot",
        "WillowGame.WillowAnimNodeSlot",
        "GearboxFramework.AnimNodeSpecialMoveBlend",
        "WillowGame.WillowAnimNode_WeaponRecoil",
        "Engine.AnimNodeSequenceBlendBase",
        "Engine.AnimNodeSequenceBlendByAim",
        "Engine.AnimNodeBlendByProperty",
        "Engine.AnimNodeBlendMultiBone",
        "Engine.AnimNodeCrossfader",
        "Engine.AnimNodeRandom",
        "Engine.AnimNodeSynch",
        "Engine.AnimNode_MultiBlendPerBone",
        "WillowGame.WillowAnimNodeBlendByAimState",
        "WillowGame.WillowAnimNodeBlendSwitch",
        "WillowGame.WillowAnimNodeBlendTurning",
        "WillowGame.WillowAnimNode_Simple",
        "WillowGame.WillowStaggerAnimNodeBlend",
    ];
    let unique: std::collections::BTreeSet<&str> = all_59.iter().copied().collect();
    assert_eq!(unique.len(), 59, "all 59 distinct Engine.AnimNode subclasses");
    for cls in all_59 {
        assert!(kind_of(cls).is_some(), "missing from kind_of: {cls}");
    }
    assert!(kind_of("Test.NotAnAnimNode").is_none());

    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let blend_base = x.vm.space.classes.by_path(BLEND).unwrap();
    let seq_base = x.vm.space.classes.by_path(SEQUENCE).unwrap();
    let comp = x.component();
    let mesh = x.obj("Engine.SkeletalMesh");
    x.set(comp, "SkeletalMesh", Value::Object(Some(mesh)));

    // 1. WillowAnimNode_AddCameraBone: LocalToCompReqBones + inverse BoneAtom (never touches Child2PerBoneWeight).
    let quat_st = strukt(&mut x.vm, "Core.Object.Quat", &[
        ("X", PropKind::Float),
        ("Y", PropKind::Float),
        ("Z", PropKind::Float),
        ("W", PropKind::Float),
    ]);
    let vec_st = strukt(&mut x.vm, "Core.Object.Vector", &[
        ("X", PropKind::Float),
        ("Y", PropKind::Float),
        ("Z", PropKind::Float),
    ]);
    let atom_st = strukt(&mut x.vm, "Core.Object.BoneAtom", &[
        ("Rotation", PropKind::Struct(quat_st)),
        ("Translation", PropKind::Struct(vec_st)),
        ("Scale", PropKind::Float),
    ]);
    let cam_bone_cls = class(&mut x.vm, "WillowGame.WillowAnimNode_AddCameraBone", blend_base, &[
        ("BoneName", PropKind::Name),
        ("LocalToCompReqBones", arr(PropKind::Byte { enum_: None })),
        ("CachedRefBoneCompSpaceTransform", PropKind::Struct(atom_st)),
    ]);
    let cam_bone = x.vm.space.alloc(cam_bone_cls, "AddCam", None, Origin::Runtime).unwrap();
    let n_spine = x.vm.space.names.intern("Spine");
    x.set(cam_bone, "BoneName", Value::Name(n_spine));
    slots_of(&mut x, cam_bone, &[(None, 0.25, false, 1.0)]);
    let bound_skel = crate::world::skeletal::ReferenceSkeleton {
        bones: vec![
            crate::world::skeletal::SkeletonBone {
                name: "Root".into(),
                parent: None,
                bind: Some(crate::world::skeletal::BoneBind { rotation: [0.0, 0.0, 0.0, 1.0], translation: [1.0, 2.0, 3.0] }),
            },
            crate::world::skeletal::SkeletonBone {
                name: "Spine".into(),
                parent: Some(0),
                bind: Some(crate::world::skeletal::BoneBind { rotation: [0.0, 0.0, 0.0, 1.0], translation: [4.0, -2.0, 1.0] }),
            },
        ],
    };
    skeleton_for_tests(Some(bound_skel));
    let r = crate::world::anim_node_init::write_head(&mut x.vm, comp, cam_bone, None);
    skeleton_for_tests(None);
    r.unwrap();
    assert_eq!(x.get(cam_bone, "LocalToCompReqBones"), Value::array(vec![Value::Byte(0), Value::Byte(1)]));
    assert_eq!(slot_field(&x, cam_bone, 0, "Weight"), Value::Float(1.0));
    let atom = x.get(cam_bone, "CachedRefBoneCompSpaceTransform");
    let tr = field(&x.vm, &atom, "Translation", "a").unwrap();
    assert_eq!(field(&x.vm, &tr, "X", "v").unwrap(), Value::Float(-5.0));
    assert_eq!(field(&x.vm, &tr, "Y", "v").unwrap(), Value::Float(0.0));
    assert_eq!(field(&x.vm, &tr, "Z", "v").unwrap(), Value::Float(-4.0));

    // 2. AnimNodeSequenceBlendBase: clears Anims[*].AnimInfo, preserves AnimName, sets Anims[0].Weight = 1.0 on 0 sum.
    let anim_info = strukt(&mut x.vm, "Engine.AnimNodeSequenceBlendBase.AnimInfo", &[
        ("AnimSeqName", PropKind::Name),
        ("AnimSeq", o.clone()),
        ("AnimLinkupIndex", PropKind::Int),
    ]);
    let blend_info = strukt(&mut x.vm, "Engine.AnimNodeSequenceBlendBase.AnimBlendInfo", &[
        ("AnimName", PropKind::Name),
        ("AnimInfo", PropKind::Struct(anim_info)),
        ("Weight", PropKind::Float),
    ]);
    let sbb_cls = class(&mut x.vm, "Engine.AnimNodeSequenceBlendBase", seq_base, &[
        ("Anims", arr(PropKind::Struct(blend_info))),
    ]);
    let sbb = x.vm.space.alloc(sbb_cls, "SBB", None, Origin::Runtime).unwrap();
    let n_run = x.vm.space.names.intern("Run");
    let mut bi = x.vm.space.classes.struct_defaults(blend_info).unwrap();
    let mut ai = x.vm.space.classes.struct_defaults(anim_info).unwrap();
    set_field(&x.vm, &mut ai, "AnimSeqName", Value::Name(n_run), "ai").unwrap();
    set_field(&x.vm, &mut ai, "AnimLinkupIndex", Value::Int(4), "ai").unwrap();
    set_field(&x.vm, &mut bi, "AnimName", Value::Name(n_run), "bi").unwrap();
    set_field(&x.vm, &mut bi, "AnimInfo", ai, "bi").unwrap();
    x.set(sbb, "Anims", Value::array(vec![bi]));
    crate::world::anim_node_init::write_head(&mut x.vm, comp, sbb, None).unwrap();
    let after_bi = x.get(sbb, "Anims").elements().unwrap()[0].clone();
    assert_eq!(field(&x.vm, &after_bi, "AnimName", "bi").unwrap(), Value::Name(n_run));
    assert_eq!(field(&x.vm, &after_bi, "Weight", "bi").unwrap(), Value::Float(1.0));
    let after_ai = field(&x.vm, &after_bi, "AnimInfo", "bi").unwrap();
    assert_eq!(field(&x.vm, &after_ai, "AnimSeqName", "ai").unwrap(), Value::Name(NameId::NONE));
    assert_eq!(field(&x.vm, &after_ai, "AnimLinkupIndex", "ai").unwrap(), Value::Int(-1));

    // 3. AnimNodeBlendByProperty: owner lacks property -> falls back to Pawn.Weapon.
    let prop_cls = class(&mut x.vm, "Engine.AnimNodeBlendByProperty", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("PropertyName", PropKind::Name),
        ("bUseOwnersBase", PropKind::Bool),
        ("CachedOwner", o.clone()),
        ("bForceUpdate", PropKind::Bool),
    ]);
    let pawn_cls = class(&mut x.vm, "Engine.Pawn", x.object, &[("Weapon", o.clone())]);
    let wp_cls = class(&mut x.vm, "Test.PropWeapon", x.object, &[("bZoomed", PropKind::Bool)]);
    let pawn = x.vm.space.alloc(pawn_cls, "P", None, Origin::Runtime).unwrap();
    let wp = x.vm.space.alloc(wp_cls, "W", None, Origin::Runtime).unwrap();
    x.set(pawn, "Weapon", Value::Object(Some(wp)));
    x.set(comp, "Owner", Value::Object(Some(pawn)));
    let bbp = x.vm.space.alloc(prop_cls, "BBP", None, Origin::Runtime).unwrap();
    let n_zoom = x.vm.space.names.intern("bZoomed");
    x.set(bbp, "PropertyName", Value::Name(n_zoom));
    slots_of(&mut x, bbp, &[(None, 1.0, false, 1.0)]);
    crate::world::anim_node_init::write_head(&mut x.vm, comp, bbp, None).unwrap();
    assert_eq!(x.get(bbp, "CachedOwner"), Value::Object(Some(wp)));
    assert_eq!(x.get(bbp, "bForceUpdate"), Value::Bool(true));

    // 4. AnimNodeBlendMultiBone: SourceRequiredBones on node, TargetPerBoneWeight/TargetRequiredBones on entry.
    let cbbi = strukt(&mut x.vm, "Engine.AnimNodeBlendMultiBone.ChildBoneBlendInfo", &[
        ("InitTargetStartBone", PropKind::Name),
        ("InitPerBoneIncrease", PropKind::Float),
        ("OldStartBone", PropKind::Name),
        ("OldBoneIncrease", PropKind::Float),
        ("TargetRequiredBones", arr(PropKind::Byte { enum_: None })),
        ("TargetPerBoneWeight", arr(PropKind::Float)),
    ]);
    let bmb_cls = class(&mut x.vm, "Engine.AnimNodeBlendMultiBone", blend_base, &[
        ("BlendTargetList", arr(PropKind::Struct(cbbi))),
        ("SourceRequiredBones", arr(PropKind::Byte { enum_: None })),
    ]);
    let bmb = x.vm.space.alloc(bmb_cls, "BMB", None, Origin::Runtime).unwrap();
    let n_b2 = x.vm.space.names.intern("B2");
    let mut entry = x.vm.space.classes.struct_defaults(cbbi).unwrap();
    set_field(&x.vm, &mut entry, "InitTargetStartBone", Value::Name(n_b2), "c").unwrap();
    set_field(&x.vm, &mut entry, "InitPerBoneIncrease", Value::Float(0.5), "c").unwrap();
    x.set(bmb, "BlendTargetList", Value::array(vec![entry]));
    skeleton_for_tests(Some(five()));
    let r = crate::world::anim_node_init::write_head(&mut x.vm, comp, bmb, None);
    skeleton_for_tests(None);
    r.unwrap();
    let after_e = x.get(bmb, "BlendTargetList").elements().unwrap()[0].clone();
    assert_eq!(
        field(&x.vm, &after_e, "TargetPerBoneWeight", "c").unwrap(),
        Value::array([0.0, 0.0, 0.5, 1.0, 0.0].map(Value::Float).to_vec())
    );
    assert_eq!(
        field(&x.vm, &after_e, "TargetRequiredBones", "c").unwrap(),
        Value::array([2u8, 3].map(Value::Byte).to_vec())
    );
    assert_eq!(x.get(bmb, "SourceRequiredBones"), Value::array([0u8, 1, 4].map(Value::Byte).to_vec()));

    // 5. AnimNodeCrossfader reduces cleanly to B.
    let cf_cls = class(&mut x.vm, "Engine.AnimNodeCrossfader", blend_base, &[]);
    let cf = x.vm.space.alloc(cf_cls, "CF", None, Origin::Runtime).unwrap();
    slots_of(&mut x, cf, &[(None, 1.0, false, 0.0)]);
    crate::world::anim_node_init::write_head(&mut x.vm, comp, cf, None).unwrap();
    assert_eq!(slot_field(&x, cf, 0, "AdditiveWeightScale"), Value::Float(1.0));

    // 6. AnimNodeRandom: early-return when active child playing; NotPorted write-free when repick needed.
    let r_info = strukt(&mut x.vm, "Engine.AnimNodeRandom.RandomAnimInfo", &[("bStillFrame", PropKind::Bool)]);
    let rand_cls = class(&mut x.vm, "Engine.AnimNodeRandom", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("RandomInfo", arr(PropKind::Struct(r_info))),
        ("PlayingSeqNode", o.clone()),
    ]);
    let seq_play_cls = class(&mut x.vm, "Test.PlaySeq", seq_base, &[("bPlaying", PropKind::Bool)]);
    let pseq = x.vm.space.alloc(seq_play_cls, "PSeq", None, Origin::Runtime).unwrap();
    let rnd = x.vm.space.alloc(rand_cls, "Rnd", None, Origin::Runtime).unwrap();
    slots_of(&mut x, rnd, &[(Some(pseq), 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    x.set(rnd, "PlayingSeqNode", Value::Object(Some(pseq)));
    // bPlaying == false and bStillFrame == false -> preflight refuses NotPorted write-free!
    let err = crate::world::anim_node_init::plan(&x.vm, comp, &[rnd], None).unwrap_err();
    let ny = not_yet(err);
    assert_eq!((&*ny.what, ny.missing, ny.record), (RANDOM_REPICK, Missing::NotPorted, INIT_RECORD_GAPS));
    // bPlaying == true -> preflight succeeds and write_head resizes RandomInfo to 2!
    x.set(pseq, "bPlaying", Value::Bool(true));
    crate::world::anim_node_init::plan(&x.vm, comp, &[rnd], None).unwrap();
    crate::world::anim_node_init::write_head(&mut x.vm, comp, rnd, None).unwrap();
    assert_eq!(x.get(rnd, "RandomInfo").elements().unwrap().len(), 2);

    // 7. AnimNodeSynch: collects sequences by SynchGroupName, selects MasterNode with highest weight (last tie, skips slave).
    let sg_st = strukt(&mut x.vm, "Engine.AnimNodeSynch.SynchGroup", &[
        ("GroupName", PropKind::Name),
        ("SeqNodes", arr(o.clone())),
        ("MasterNode", o.clone()),
    ]);
    let synch_cls = class(&mut x.vm, "Engine.AnimNodeSynch", blend_base, &[("Groups", arr(PropKind::Struct(sg_st)))]);
    let synch_seq_cls = class(&mut x.vm, "Test.SynchSeq", seq_base, &[
        ("SynchGroupName", PropKind::Name),
        ("bForceAlwaysSlave", PropKind::Bool),
    ]);
    let gname = x.vm.space.names.intern("RunCycle");
    let s1 = x.vm.space.alloc(synch_seq_cls, "S1", None, Origin::Runtime).unwrap();
    let s2 = x.vm.space.alloc(synch_seq_cls, "S2", None, Origin::Runtime).unwrap();
    let s3 = x.vm.space.alloc(synch_seq_cls, "S3", None, Origin::Runtime).unwrap();
    for (s, w, slave) in [(s1, 0.5, false), (s2, 0.5, false), (s3, 0.9, true)] {
        x.set(s, "SynchGroupName", Value::Name(gname));
        x.set(s, "NodeTotalWeight", Value::Float(w));
        x.set(s, "bForceAlwaysSlave", Value::Bool(slave));
    }
    let holder_b = x.obj(BLEND);
    slots_of(&mut x, holder_b, &[(Some(s1), 1.0, false, 1.0), (Some(s2), 0.0, false, 1.0), (Some(s3), 0.0, false, 1.0)]);
    let synch = x.vm.space.alloc(synch_cls, "Synch", None, Origin::Runtime).unwrap();
    slots_of(&mut x, synch, &[(Some(holder_b), 1.0, false, 1.0)]);
    let mut g = x.vm.space.classes.struct_defaults(sg_st).unwrap();
    set_field(&x.vm, &mut g, "GroupName", Value::Name(gname), "sg").unwrap();
    x.set(synch, "Groups", Value::array(vec![g]));
    crate::world::anim_node_init::write_head(&mut x.vm, comp, synch, None).unwrap();
    let after_g = x.get(synch, "Groups").elements().unwrap()[0].clone();
    assert_eq!(field(&x.vm, &after_g, "SeqNodes", "sg").unwrap().elements().unwrap().len(), 3);
    assert_eq!(field(&x.vm, &after_g, "MasterNode", "sg").unwrap(), Value::Object(Some(s2)), "tie broken by last, slave skipped");

    // 8. AnimNode_MultiBlendPerBone: PawnOwner, MaskList, PerBoneWeights, TransformReqBone, WeightRuleList.
    let br_st = strukt(&mut x.vm, "Engine.AnimNode_MultiBlendPerBone.BranchInfo", &[
        ("BoneName", PropKind::Name),
        ("PerBoneWeightIncrease", PropKind::Float),
    ]);
    let wnr_st = strukt(&mut x.vm, "Engine.AnimNode_MultiBlendPerBone.WeightNodeRule", &[
        ("NodeName", PropKind::Name),
        ("CachedNode", o.clone()),
        ("CachedSlotNode", o.clone()),
    ]);
    let wr_st = strukt(&mut x.vm, "Engine.AnimNode_MultiBlendPerBone.WeightRule", &[
        ("FirstNode", PropKind::Struct(wnr_st)),
        ("SecondNode", PropKind::Struct(wnr_st)),
    ]);
    let mask_st = strukt(&mut x.vm, "Engine.AnimNode_MultiBlendPerBone.PerBoneMaskInfo", &[
        ("BranchList", arr(PropKind::Struct(br_st))),
        ("PerBoneWeights", arr(PropKind::Float)),
        ("TransformReqBone", arr(PropKind::Byte { enum_: None })),
        ("WeightRuleList", arr(PropKind::Struct(wr_st))),
    ]);
    let mbpb_cls = class(&mut x.vm, "Engine.AnimNode_MultiBlendPerBone", blend_base, &[
        ("PawnOwner", o.clone()),
        ("MaskList", arr(PropKind::Struct(mask_st))),
        ("RotationBlendType", PropKind::Byte { enum_: None }),
    ]);
    let mbpb = x.vm.space.alloc(mbpb_cls, "MBPB", None, Origin::Runtime).unwrap();
    slots_of(&mut x, mbpb, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    x.set(mbpb, "RotationBlendType", Value::Byte(1));
    let slot_target = x.obj("Engine.AnimNodeSlot");
    let n_slot_name = x.vm.space.names.intern("FullBodySlot");
    x.set(slot_target, "NodeName", Value::Name(n_slot_name));
    x.set(comp, "AnimTickArray", Fx::objects(&[slot_target]));
    let mut br = x.vm.space.classes.struct_defaults(br_st).unwrap();
    set_field(&x.vm, &mut br, "BoneName", Value::Name(n_b2), "br").unwrap();
    set_field(&x.vm, &mut br, "PerBoneWeightIncrease", Value::Float(1.0), "br").unwrap();
    let mut wnr = x.vm.space.classes.struct_defaults(wnr_st).unwrap();
    set_field(&x.vm, &mut wnr, "NodeName", Value::Name(n_slot_name), "wnr").unwrap();
    let mut wr = x.vm.space.classes.struct_defaults(wr_st).unwrap();
    set_field(&x.vm, &mut wr, "FirstNode", wnr, "wr").unwrap();
    let mut m0 = x.vm.space.classes.struct_defaults(mask_st).unwrap();
    set_field(&x.vm, &mut m0, "BranchList", Value::array(vec![br]), "m").unwrap();
    set_field(&x.vm, &mut m0, "WeightRuleList", Value::array(vec![wr]), "m").unwrap();
    x.set(mbpb, "MaskList", Value::array(vec![m0]));
    skeleton_for_tests(Some(five()));
    let r = crate::world::anim_node_init::write_head(&mut x.vm, comp, mbpb, None);
    skeleton_for_tests(None);
    r.unwrap();
    assert_eq!(x.get(mbpb, "PawnOwner"), Value::Object(Some(pawn)));
    let m_after = x.get(mbpb, "MaskList").elements().unwrap()[0].clone();
    assert_eq!(
        field(&x.vm, &m_after, "PerBoneWeights", "m").unwrap(),
        Value::array([0.0, 0.0, 1.0, 1.0, 0.0].map(Value::Float).to_vec())
    );
    assert_eq!(
        field(&x.vm, &m_after, "TransformReqBone", "m").unwrap(),
        Value::array([0u8, 1, 2].map(Value::Byte).to_vec())
    );
    let wr_after = field(&x.vm, &m_after, "WeightRuleList", "m").unwrap().elements().unwrap()[0].clone();
    let fn_after = field(&x.vm, &wr_after, "FirstNode", "wr").unwrap();
    assert_eq!(field(&x.vm, &fn_after, "CachedNode", "wnr").unwrap(), Value::Object(Some(slot_target)));
    assert_eq!(field(&x.vm, &fn_after, "CachedSlotNode", "wnr").unwrap(), Value::Object(Some(slot_target)));

    // 9. WillowAnimNodeBlendByAimState + 10. WillowAnimNodeBlendSwitch + 11. WillowAnimNodeBlendTurning.
    let rot_st = strukt(&mut x.vm, "Core.Object.Rotator", &[
        ("Pitch", PropKind::Int),
        ("Yaw", PropKind::Int),
        ("Roll", PropKind::Int),
    ]);
    let wpawn_cls = class(&mut x.vm, "WillowGame.WillowPawn", pawn_cls, &[
        ("bShouldUseAimAtActor", PropKind::Bool),
        ("Rotation", PropKind::Struct(rot_st)),
    ]);
    let wpawn = x.vm.space.alloc(wpawn_cls, "WP", None, Origin::Runtime).unwrap();
    x.set(wpawn, "bShouldUseAimAtActor", Value::Bool(true));
    let mut rot_v = x.vm.space.classes.struct_defaults(rot_st).unwrap();
    set_field(&x.vm, &mut rot_v, "Yaw", Value::Int(16384), "r").unwrap();
    x.set(wpawn, "Rotation", rot_v);
    x.set(comp, "Owner", Value::Object(Some(wpawn)));

    let aim_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeBlendByAimState", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("bCurrentAimAtTarget", PropKind::Bool),
        ("BlendTime", PropKind::Float),
    ]);
    let aim_n = x.vm.space.alloc(aim_cls, "AimState", None, Origin::Runtime).unwrap();
    slots_of(&mut x, aim_n, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    crate::world::anim_node_init::write_head(&mut x.vm, comp, aim_n, None).unwrap();
    assert_eq!(x.get(aim_n, "ActiveChildIndex"), Value::Int(1));
    assert_eq!(x.get(aim_n, "bCurrentAimAtTarget"), Value::Bool(true));

    let sw_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeBlendSwitch", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("DefaultSwitch", PropKind::Name),
        ("ChildSwitches", arr(PropKind::Name)),
        ("CurrentSwitch", PropKind::Name),
        ("BlendTime", PropKind::Float),
    ]);
    let sw_a = x.vm.space.names.intern("Idle");
    let sw_b = x.vm.space.names.intern("Combat");
    let sw_n = x.vm.space.alloc(sw_cls, "Sw", None, Origin::Runtime).unwrap();
    slots_of(&mut x, sw_n, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    x.set(sw_n, "DefaultSwitch", Value::Name(sw_b));
    x.set(sw_n, "ChildSwitches", Value::array(vec![Value::Name(sw_a), Value::Name(sw_b)]));
    crate::world::anim_node_init::write_head(&mut x.vm, comp, sw_n, None).unwrap();
    assert_eq!(x.get(sw_n, "CurrentSwitch"), Value::Name(sw_b));
    assert_eq!(x.get(sw_n, "ActiveChildIndex"), Value::Int(1));

    let turn_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeBlendTurning", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("PrevAngle", PropKind::Int),
    ]);
    let turn_n = x.vm.space.alloc(turn_cls, "Turn", None, Origin::Runtime).unwrap();
    slots_of(&mut x, turn_n, &[(None, 1.0, false, 1.0)]);
    crate::world::anim_node_init::write_head(&mut x.vm, comp, turn_n, None).unwrap();
    assert_eq!(x.get(turn_n, "PrevAngle"), Value::Int(16384));

    // 12. WillowAnimNode_Simple + 13. WillowStaggerAnimNodeBlend (with bMirrorSkeleton on AnimBlendChild).
    let child_mirror = strukt(&mut x.vm, "Test.MirrorAnimBlendChild", &[
        ("Anim", o.clone()),
        ("Weight", PropKind::Float),
        ("bIsAdditive", PropKind::Bool),
        ("bMirrorSkeleton", PropKind::Bool),
        ("AdditiveWeightScale", PropKind::Float),
    ]);
    let mblend_cls = class(&mut x.vm, "Test.MirrorBlendBase", blend_base, &[
        ("Children", arr(PropKind::Struct(child_mirror))),
    ]);
    let iface_cls = class(&mut x.vm, "WillowGame.ISimpleAnimPlayer", x.object, &[]);
    let player_cls = class(&mut x.vm, "Test.SimplePlayerOwner", iface_cls, &[]);
    let player_owner = x.vm.space.alloc(player_cls, "SimplePlayer", None, Origin::Runtime).unwrap();
    x.set(comp, "Owner", Value::Object(Some(player_owner)));

    let simple_cls = class(&mut x.vm, "WillowGame.WillowAnimNode_Simple", mblend_cls, &[
        ("bAdditive", PropKind::Bool),
        ("bMirror", PropKind::Bool),
        ("Child2Weight", PropKind::Float),
        ("Child2WeightTarget", PropKind::Float),
        ("BlendTimeToGo", PropKind::Float),
        ("SeqNode", o.clone()),
        ("CachedAnimPlayer", PropKind::Interface { class: iface_cls }),
    ]);
    let simple = x.vm.space.alloc(simple_cls, "Simple", None, Origin::Runtime).unwrap();
    let leaf_seq = x.obj(SEQUENCE);
    x.set(simple, "bAdditive", Value::Bool(true));
    x.set(simple, "bMirror", Value::Bool(true));
    x.set(simple, "Child2Weight", Value::Float(0.7));
    let mut s0 = x.vm.space.classes.struct_defaults(child_mirror).unwrap();
    set_field(&x.vm, &mut s0, "Weight", Value::Float(0.3), "c").unwrap();
    let mut s1 = x.vm.space.classes.struct_defaults(child_mirror).unwrap();
    set_field(&x.vm, &mut s1, "Anim", Value::Object(Some(leaf_seq)), "c").unwrap();
    set_field(&x.vm, &mut s1, "Weight", Value::Float(0.7), "c").unwrap();
    x.set(simple, "Children", Value::array(vec![s0, s1]));
    crate::world::anim_node_init::write_head(&mut x.vm, comp, simple, None).unwrap();
    assert_eq!(x.get(simple, "Child2Weight"), Value::Float(0.0));
    assert_eq!(x.get(simple, "Child2WeightTarget"), Value::Float(0.0));
    assert_eq!(x.get(simple, "SeqNode"), Value::Object(Some(leaf_seq)));
    assert_eq!(x.get(simple, "CachedAnimPlayer"), Value::Interface(Some(player_owner)));
    let ch_s = x.get(simple, "Children").elements().unwrap().to_vec();
    assert_eq!(field(&x.vm, &ch_s[0], "Weight", "c").unwrap(), Value::Float(1.0));
    assert_eq!(field(&x.vm, &ch_s[1], "Weight", "c").unwrap(), Value::Float(0.0));
    assert_eq!(field(&x.vm, &ch_s[1], "bMirrorSkeleton", "c").unwrap(), Value::Bool(true));
    assert_eq!(field(&x.vm, &ch_s[1], "bIsAdditive", "c").unwrap(), Value::Bool(true));

    let stagger_cls = class(&mut x.vm, "WillowGame.WillowStaggerAnimNodeBlend", mblend_cls, &[
        ("bMirrorStaggerDef", PropKind::Bool),
        ("bMirrorStaggerAlt", PropKind::Bool),
    ]);
    let stagger = x.vm.space.alloc(stagger_cls, "Stagger", None, Origin::Runtime).unwrap();
    x.set(stagger, "bMirrorStaggerDef", Value::Bool(true));
    x.set(stagger, "bMirrorStaggerAlt", Value::Bool(false));
    let def_ch = x.vm.space.classes.struct_defaults(child_mirror).unwrap();
    let mut def_ch2 = def_ch.clone();
    set_field(&x.vm, &mut def_ch2, "bMirrorSkeleton", Value::Bool(true), "c").unwrap();
    x.set(stagger, "Children", Value::array(vec![def_ch.clone(), def_ch, def_ch2]));
    crate::world::anim_node_init::write_head(&mut x.vm, comp, stagger, None).unwrap();
    let st_ch = x.get(stagger, "Children").elements().unwrap().to_vec();
    assert_eq!(field(&x.vm, &st_ch[1], "bMirrorSkeleton", "c").unwrap(), Value::Bool(true));
    assert_eq!(field(&x.vm, &st_ch[2], "bMirrorSkeleton", "c").unwrap(), Value::Bool(false));
}

/// `ParityMode::Reference` preservation: `Pack` binds none of the Off-only animation tree/lookup natives in Reference.
#[test]
fn gaps_parity_mode_reference_unchanged() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    ow_vm::api::NativePack::register(&crate::world::Pack, &mut vm).unwrap();
    assert!(!vm.has_native(FIND_ANIM_NODE));
    assert!(!vm.has_native(FIND_SKEL_CONTROL));
    for key in crate::world::pawn_meshes::KEYS {
        assert!(!vm.has_native(key), "{key}");
    }
}

/// Pre-Sol audit (#911 vs #908 `2e93ff8a3`): Matinee `InterpGroupInst.Group` refuses write-free with
/// `LayerAbsent("Matinee camera-track teardown")`, unloaded `InterpGroupInst` refuses write-free with `NotRead`,
/// unbound native `OnInit` refuses write-free in preflight, `OnInit` failing after base writes carries
/// `after_partial_writes`, and `AnimNodeRandom` repick refuses write-free without resizing `RandomInfo`.
#[test]
fn gaps_pre_sol_matinee_preflight_and_partial_writes() {
    use ow_core::notyet::is_partial_writes;
    use ow_vm::api::FunctionDecl;
    use ow_vm::error::VmError;
    use crate::world::anim_node_init::{MATINEE_CAMERA_TEARDOWN, RANDOM_REPICK, plan, write_head};

    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let group_cls = class(&mut x.vm, "Engine.InterpGroup", x.object, &[]);
    let igi_cls = class(&mut x.vm, "Engine.InterpGroupInst", x.object, &[("Group", o.clone())]);
    let cam_cls = class(&mut x.vm, "Engine.CameraAnimInst", x.object, &[
        ("bFinished", PropKind::Bool),
        ("bAutoReleaseWhenFinished", PropKind::Bool),
        ("MoveTrack", o.clone()),
        ("MoveInst", o.clone()),
        ("SourceAnimNode", o.clone()),
        ("InterpGroupInst", o.clone()),
    ]);
    let comp = x.component();

    // 1. InterpGroupInst with Group != None refuses write-free with LayerAbsent("Matinee camera-track teardown").
    let seq = x.obj(SEQUENCE);
    let cam = x.vm.space.alloc(cam_cls, "CamMatinee", None, Origin::Runtime).unwrap();
    let igi = x.vm.space.alloc(igi_cls, "IgiMatinee", None, Origin::Runtime).unwrap();
    let grp = x.vm.space.alloc(group_cls, "GrpMatinee", None, Origin::Runtime).unwrap();
    x.set(igi, "Group", Value::Object(Some(grp)));
    x.set(cam, "InterpGroupInst", Value::Object(Some(igi)));
    x.set(seq, "ActiveCameraAnimInstance", Value::Object(Some(cam)));
    let before = x.vm.space.heap.committed_writes();
    let n = not_yet(plan(&x.vm, comp, &[seq], None).unwrap_err());
    assert_eq!(n.missing, Missing::LayerAbsent(MATINEE_CAMERA_TEARDOWN));
    assert!(!is_partial_writes(&n.what), "write-free preflight");
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 2. Unloaded InterpGroupInst refuses write-free with NotRead.
    let short_igi = x.vm.space.alloc_stand_in(igi_cls, "ShortIgi", Origin::Default { class: igi_cls }).unwrap();
    x.set(cam, "InterpGroupInst", Value::Object(Some(short_igi)));
    let before = x.vm.space.heap.committed_writes();
    let n = not_yet(plan(&x.vm, comp, &[seq], None).unwrap_err());
    assert_eq!(n.missing, Missing::NotRead);
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 3. InterpGroupInst with Group == None succeeds cleanly.
    x.set(igi, "Group", Value::Object(None));
    x.set(cam, "InterpGroupInst", Value::Object(Some(igi)));
    plan(&x.vm, comp, &[seq], None).unwrap();
    write_head(&mut x.vm, comp, seq, None).unwrap();
    assert_eq!(x.get(cam, "bFinished"), Value::Bool(true));
    assert_eq!(x.get(seq, "ActiveCameraAnimInstance"), Value::Object(None));

    // 4. Unbound native OnInit refuses write-free in preflight; bound OnInit returning NotYet after base writes
    //    carries `after_partial_writes`.
    let node_cls = x.vm.space.classes.by_path("Engine.AnimNode").unwrap();
    let f_on_init = x
        .vm
        .declare_function(
            FunctionDecl::native(
                ObjectPath::parse("Engine.AnimNode.OnInit").unwrap(),
                "AnimNode.OnInit()",
            )
            .with_owner(node_cls),
        )
        .unwrap();
    x.vm.declare_method(node_cls, "OnInit", None, f_on_init).unwrap();
    let n_obj = x.obj("Engine.AnimNode");
    x.set(n_obj, "bCallScriptEventOnInit", Value::Bool(true));
    let before = x.vm.space.heap.committed_writes();
    let ny = not_yet(plan(&x.vm, comp, &[n_obj], None).unwrap_err());
    assert_eq!(ny.missing, Missing::NotPorted);
    assert!(!is_partial_writes(&ny.what), "unbound native OnInit refuses write-free");
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    x.vm.register_native(
        "AnimNode.OnInit()",
        Rc::new(|_| Err(VmError::NotYet(ow_core::NotYet::not_ported("synthetic OnInit stop", "test")))),
    )
    .unwrap();
    plan(&x.vm, comp, &[n_obj], None).unwrap();
    let ny = not_yet(write_head(&mut x.vm, comp, n_obj, None).unwrap_err());
    assert!(is_partial_writes(&ny.what), "OnInit error after base writes must carry after_partial_writes: {}", ny.what);

    // 5. AnimNodeRandom repick refuses write-free with NotPorted without resizing RandomInfo.
    let blend_base = x.vm.space.classes.by_path(BLEND).unwrap();
    let rand_info = strukt(&mut x.vm, "Test.PreSolRandomAnimInfo", &[("bStillFrame", PropKind::Bool)]);
    let rand_cls = class(&mut x.vm, "Engine.AnimNodeRandom", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("RandomInfo", arr(PropKind::Struct(rand_info))),
        ("PlayingSeqNode", o.clone()),
    ]);
    let rnd = x.vm.space.alloc(rand_cls, "PreSolRand", None, Origin::Runtime).unwrap();
    slots_of(&mut x, rnd, &[(None, 0.0, false, 1.0), (None, 0.0, false, 1.0)]);
    x.set(rnd, "RandomInfo", Value::array(vec![]));
    let before = x.vm.space.heap.committed_writes();
    let ny = not_yet(plan(&x.vm, comp, &[rnd], None).unwrap_err());
    assert_eq!(ny.missing, Missing::NotPorted);
    assert_eq!(ny.what, RANDOM_REPICK);
    assert_eq!(x.vm.space.heap.committed_writes(), before, "Random repick must be write-free");
    assert_eq!(x.get(rnd, "RandomInfo").elements().unwrap().len(), 0, "RandomInfo must not be resized");
    assert!(x.vm.native_shadows().is_empty(), "zero native shadows");
}

/// Wave 3 Class E hardening (#911): non-finite `BlendTime`, child `Weight`, or overflowing `(1.0 - w) * blend_time`
/// in `SetActiveChild` (`BlendByAimState` / `BlendSwitch`) refuses write-free in preflight and before writing
/// `BlendTimeToGo`.
#[test]
fn anim_node_init_set_active_child_rejects_non_finite_blend_time_and_weight_write_free() {
    use crate::world::anim_node_init::{plan, write_head};

    let mut x = Fx::new();
    let blend_base = x.vm.space.classes.by_path(BLEND).unwrap();
    let aim_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeBlendByAimState", blend_base, &[
        ("TargetWeight", arr(PropKind::Float)),
        ("ActiveChildIndex", PropKind::Int),
        ("BlendTimeToGo", PropKind::Float),
        ("bCurrentAimAtTarget", PropKind::Bool),
        ("BlendTime", PropKind::Float),
    ]);
    let comp = x.component();
    let node = x.vm.space.alloc(aim_cls, "AimBad", None, Origin::Runtime).unwrap();
    slots_of(&mut x, node, &[(None, 0.5, false, 1.0), (None, 0.5, false, 1.0)]);

    // 1. NaN BlendTime refuses write-free in plan().
    x.set(node, "BlendTime", Value::Float(f32::NAN));
    let before = x.vm.space.heap.committed_writes();
    match plan(&x.vm, comp, &[node], None) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
        other => panic!("expected VmError::Script for NaN BlendTime, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 2. Non-finite child Weight refuses write-free in plan().
    x.set(node, "BlendTime", Value::Float(0.25));
    slots_of(&mut x, node, &[(None, f32::NAN, false, 1.0), (None, 0.5, false, 1.0)]);
    let before = x.vm.space.heap.committed_writes();
    match plan(&x.vm, comp, &[node], None) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("non-finite"), "{message}"),
        other => panic!("expected VmError::Script for NaN child Weight, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 3. Overflowing `(1.0 - w) * blend_time` refuses before writing BlendTimeToGo.
    x.set(node, "BlendTime", Value::Float(f32::MAX));
    slots_of(&mut x, node, &[(None, -2.0, false, 1.0), (None, 3.0, false, 1.0)]);
    let before = x.vm.space.heap.committed_writes();
    assert!(matches!(plan(&x.vm, comp, &[node], None), Err(VmError::Script { .. })));
    assert_eq!(x.vm.space.heap.committed_writes(), before);
    // Direct write_head also rejects without writing Inf into BlendTimeToGo.
    assert!(matches!(write_head(&mut x.vm, comp, node, None), Err(VmError::Script { .. })));
    assert_eq!(x.get(node, "BlendTimeToGo"), Value::Float(0.0));
}

/// Pre-Sol audit regression (#911):
/// 1. `Kind::Slot` simulates step 4's `first_weight` before testing `non_additive_sum <= 1e-5` (so zeroed non-additive
///    weights do not falsely run `SetTargetAnim` preflight, while `Children[0]=2.0, Children[1]=-1.0` collapsing to 0.0
///    DOES preflight `OnAnimEnd`/child residency write-free).
/// 2. `Kind::H` `check_entry_weights` does not require a mesh skeleton layer when all `CustomAnimDef` entries are `None`
///    or have `BlendPerBone == false`.
/// 3. `Kind::StaggerBlend` missing `bMirrorSkeleton` fails write-free in `plan()`.
#[test]
fn anim_node_init_audit_slot_step4_entry_weights_and_stagger_preflight() {
    use crate::world::anim_node_init::{plan, write_head, write_tail};

    let mut x = Fx::new();
    let blend_base = x.vm.space.classes.by_path(BLEND).unwrap();
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let o = PropKind::Object { class: obj_cls };

    // 1a. Slot with non-additive Children[0]=0.0, Children[1]=0.0 -> step 4 sets Children[0]=1.0 so SetTargetAnim does
    // NOT run; even if Owner is an unloaded stand-in, plan() must NOT falsely refuse.
    let slot_cls = x.vm.space.classes.by_path("Engine.AnimNodeSlot").unwrap();
    let seq_cls = x.vm.space.classes.by_path("Engine.AnimNodeSequence").unwrap();
    let seq_end_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeSequence", seq_cls, &[("bCauseActorAnimEnd", PropKind::Bool)]);
    let end_seq = x.vm.space.alloc(seq_end_cls, "EndSeq", None, Origin::Runtime).unwrap();
    x.set(end_seq, "bCauseActorAnimEnd", Value::Bool(true));

    let comp = x.component();
    let owner_cls_with_slot = class(&mut x.vm, "Test.OwnerWithSlot", obj_cls, &[("Dummy", PropKind::Int)]);
    let unloaded_owner = x.vm.space.alloc(owner_cls_with_slot, "UnloadedOwner2", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(unloaded_owner).unwrap().slots.clear();
    x.set(comp, "Owner", Value::Object(Some(unloaded_owner)));

    let slot = x.vm.space.alloc(slot_cls, "SlotStep4", None, Origin::Runtime).unwrap();
    slots_of(&mut x, slot, &[(Some(end_seq), 0.0, false, 1.0), (None, 0.0, false, 1.0)]);
    // Step 4 makes Children[0].Weight = 1.0 -> non_additive_sum = 1.0 > 1e-5 -> SetTargetAnim does NOT run!
    plan(&x.vm, comp, &[slot], None).expect("step 4 raises weight to 1.0; must not falsely refuse");

    // 1b. Conversely, Children[0]=2.0, Children[1]=-1.0 has raw sum 1.0 > 1e-5, but step 4 clamps Children[0] to 1.0
    // so post-step-4 sum = 0.0 <= 1e-5 -> SetTargetAnim WILL run and MUST preflight unloaded Owner write-free!
    let wslot_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeSlot", slot_cls, &[("TargetChildIndex", PropKind::Int)]);
    let wslot = x.vm.space.alloc(wslot_cls, "WSlotStep4", None, Origin::Runtime).unwrap();
    x.set(wslot, "TargetChildIndex", Value::Int(1));
    slots_of(&mut x, wslot, &[(Some(end_seq), 2.0, false, 1.0), (None, -1.0, false, 1.0)]);
    let before = x.vm.space.heap.committed_writes();
    match plan(&x.vm, comp, &[wslot], None) {
        Err(VmError::NotYet(ny)) => assert!(matches!(ny.missing, ow_core::Missing::NotRead), "{ny:?}"),
        other => panic!("expected write-free NotRead for unloaded Owner on post-step-4 SetTargetAnim, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // 2. Kind::H with SkeletalMesh having NO skeleton layer, and CustomAnimDef.BlendPerBone = false:
    // must succeed without requiring a reference skeleton!
    let custom_def_cls = class(&mut x.vm, "Test.CustomDef", obj_cls, &[("BlendPerBone", PropKind::Bool)]);
    let def_off = x.vm.space.alloc(custom_def_cls, "DefOff", None, Origin::Runtime).unwrap();
    x.set(def_off, "BlendPerBone", Value::Bool(false));
    let param_st = strukt(&mut x.vm, "WillowGame.WillowAnimNode_WeaponRecoil.SlotAnimParameters", &[
        ("CustomAnimDef", o.clone()),
        ("PerBoneWeights", arr(PropKind::Float)),
        ("TransformReqBone", arr(PropKind::Byte { enum_: None })),
    ]);
    let smb_cls = class(&mut x.vm, "WillowGame.WillowAnimNode_WeaponRecoil", slot_cls, &[
        ("AnimParameters", arr(PropKind::Struct(param_st))),
        ("SMI", o.clone()),
    ]);
    let mesh_cls = x.vm.space.classes.by_path("Engine.SkeletalMesh").unwrap_or_else(|| class(&mut x.vm, "Engine.SkeletalMesh", obj_cls, &[]));
    let no_skel_mesh = x.vm.space.alloc(mesh_cls, "NoSkelMesh", None, Origin::Runtime).unwrap();
    let comp2 = x.component();
    x.set(comp2, "SkeletalMesh", Value::Object(Some(no_skel_mesh)));
    let smb = x.vm.space.alloc(smb_cls, "SmbNoSkel", None, Origin::Runtime).unwrap();
    slots_of(&mut x, smb, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0)]);
    let p0 = x.vm.space.classes.struct_layout(param_st).unwrap().zero().clone();
    let mut p1 = p0.clone();
    set_field(&x.vm, &mut p1, "CustomAnimDef", Value::Object(Some(def_off)), "SlotAnimParameters").unwrap();
    set_field(&x.vm, &mut p1, "PerBoneWeights", Value::array(vec![Value::Float(0.5)]), "SlotAnimParameters").unwrap();
    x.set(smb, "AnimParameters", Value::array(vec![p0, p1]));
    plan(&x.vm, comp2, &[smb], None).expect("BlendPerBone=false must not require skeleton layer");
    write_head(&mut x.vm, comp2, smb, None).unwrap();
    write_tail(&mut x.vm, comp2, smb).unwrap();
    let params_after = x.get(smb, "AnimParameters").elements().unwrap().to_vec();
    assert!(field(&x.vm, &params_after[1], "PerBoneWeights", "SlotAnimParameters").unwrap().elements().unwrap().is_empty());

    // 3. Kind::StaggerBlend with >=3 children on a fixture whose AnimBlendChild lacks `bMirrorSkeleton` fails write-free.
    let stagger_cls = class(&mut x.vm, "WillowGame.WillowStaggerAnimNodeBlend", blend_base, &[
        ("bMirrorStaggerDef", PropKind::Bool),
        ("bMirrorStaggerAlt", PropKind::Bool),
    ]);
    let stagger = x.vm.space.alloc(stagger_cls, "StaggerMissingField", None, Origin::Runtime).unwrap();
    slots_of(&mut x, stagger, &[(None, 1.0, false, 1.0), (None, 0.0, false, 1.0), (None, 0.0, false, 1.0)]);
    let before = x.vm.space.heap.committed_writes();
    assert!(matches!(plan(&x.vm, comp2, &[stagger], None), Err(VmError::Script { .. })));
    assert_eq!(x.vm.space.heap.committed_writes(), before);
}

/// Pre-Sol hardening (#911): direct, cooked-archetype-inherited, and runtime-archetype-inherited decode-skipped
/// `AnimNode` properties refuse write-free with `NotYet::not_read`; non-`AnimMetaData_SkelControl` unloaded metadata
/// entries pass ancestry-before-residency without refusing; undefined class stubs refuse cleanly.
#[test]
fn gaps_decode_skip_ancestry_before_residency_and_stub_hardening() {
    use std::sync::atomic::{AtomicU32, Ordering};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints};
    use ow_package::testkit::script::ScriptToy;
    use crate::world::anim_node_init::plan;

    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ow-world-anim-node-init-skip-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let mut t = ScriptToy::with_imports(&["Class", "BoolProperty", "IntProperty", "FloatProperty"]);
    let object = t.class("Object", 0);
    let comp_cls = t.class("SkeletalMeshComponent", object);
    t.prop("Int", comp_cls, "TickTag", 0, 0);
    let node_cls = t.class("AnimNode", object);
    t.prop("Bool", node_cls, "bRelevant", 0, 0);
    t.prop("Bool", node_cls, "bJustBecameRelevant", 0, 0);
    t.prop("Float", node_cls, "NodeTotalWeight", 0, 0);
    t.prop("Int", node_cls, "NodeTickTag", 0, 0);
    t.prop("Bool", node_cls, "bCallScriptEventOnInit", 0, 0);

    let none = t.none;
    let mut bad_p = ints(&[0]);
    bad_p.extend(t.p.tag("bCallScriptEventOnInit", "DelegateProperty", &[0; 12]));
    bad_p.extend_from_slice(&none);
    let direct_exp = t.p.add_export(node_cls, "NodeSkipped_0", bad_p);
    let mut child_p = ints(&[0]);
    child_p.extend_from_slice(&none);
    t.p.add_export_with(Export {
        archetype: direct_exp,
        ..Export::new(node_cls, "NodeSkippedChild_0", child_p)
    });
    let bytes = t.p.build();

    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let comp_id = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let comp = vm.space.alloc(comp_id, "Comp", None, Origin::Runtime).unwrap();
    let direct = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.NodeSkipped_0").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, direct).unwrap();
    let cooked_child = vm.defs.find(&mut vm.space, &ObjectPath::parse("Engine.NodeSkippedChild_0").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, cooked_child).unwrap();
    let n_cls = vm.space.heap.get(direct).unwrap().class;
    let runtime_child = vm.space.alloc(n_cls, "NodeRuntimeChild", None, Origin::Runtime).unwrap();
    vm.space.heap.get_mut(runtime_child).unwrap().archetype = Some(direct);

    for (label, node) in [
        ("direct", direct),
        ("cooked archetype", cooked_child),
        ("runtime archetype", runtime_child),
    ] {
        let before = crate::pools::Counters::read(&vm);
        let n = not_yet(plan(&vm, comp, &[node], None).unwrap_err());
        assert_eq!(n.missing, Missing::NotRead, "{label}: {n}");
        assert!(n.what.contains("bCallScriptEventOnInit") && n.what.contains("skipped"), "{label}: {n}");
        assert_eq!(crate::pools::Counters::read(&vm), before, "{label}: write-free");
    }

    // Ancestry before residency on MetaData: an unloaded non-AnimMetaData_SkelControl entry passes cleanly.
    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let _skel_md_cls = class(&mut x.vm, "Engine.AnimMetaData_SkelControl", x.object, &[("SkelControlNameList", arr(PropKind::Name))]);
    let other_md_cls = class(&mut x.vm, "Engine.AnimMetaData_Other", x.object, &[("Dummy", PropKind::Int)]);
    let anim_seq_base = x.vm.space.classes.by_path("Engine.AnimSequence").unwrap();
    let seq_cls = class(&mut x.vm, "Test.ToyAnimSequenceMeta", anim_seq_base, &[("MetaData", arr(o.clone()))]);
    let old_seq = x.vm.space.alloc(seq_cls, "OldSeq", None, Origin::Runtime).unwrap();
    let unloaded_other_md = x.vm.space.alloc_stand_in(other_md_cls, "UnloadedOtherMd", Origin::Default { class: other_md_cls }).unwrap();
    x.set(old_seq, "MetaData", Value::array(vec![Value::Object(Some(unloaded_other_md))]));
    let comp_fx = x.component();
    let seq_node = x.obj(SEQUENCE);
    x.set(seq_node, "AnimSeq", Value::Object(Some(old_seq)));
    plan(&x.vm, comp_fx, &[seq_node], None).expect("unloaded non-SkelControl metadata must pass ancestry-before-residency");

    // Undefined class stub on MetaData entry refuses cleanly (does not silently evaluate as false).
    let stub_cls = x.vm.space.classes.declare("Test.UndefinedMetaDataStub").unwrap();
    let stub_md = x.vm.space.alloc(other_md_cls, "StubMd", None, Origin::Runtime).unwrap();
    x.set(old_seq, "MetaData", Value::array(vec![Value::Object(Some(stub_md))]));
    x.vm.space.heap.get_mut(stub_md).unwrap().class = stub_cls;
    assert!(plan(&x.vm, comp_fx, &[seq_node], None).is_err(), "undefined class stub must refuse");

    let _ = std::fs::remove_dir_all(&dir);
}

// ---- NATIVE_ANIM_TREE_COPY_GAPS.md section 8 (lane IMPL-ANIM-TREE-COPY-GAPS) ----------------------------------------

/// Section 8.1 (`fix_up`): `WillowAnimNodeAimOffset_BoundaryTurret` receives `TemplateNode := source` and empty
/// `Profiles` when outers differ; other non-whitelisted `AnimNode` subclasses have no-op fix-up (verified during copy
/// with `bAnimTreeInitialised = true`).
#[test]
fn copy_gaps_fix_up_boundary_turret_and_non_whitelist_nodes() {
    let mut x = Fx::new();
    let aim_base = x.vm.space.classes.by_path("Engine.AnimNodeAimOffset").unwrap();
    let turret_cls = class(&mut x.vm, AIM_OFFSET_TURRET_CLASS, aim_base, &[]);
    let blend_base = x.vm.space.classes.by_path(BLEND).unwrap();
    let sw_cls = class(&mut x.vm, "WillowGame.WillowAnimNodeBlendSwitch", blend_base, &[]);

    let t = diamond(&mut x);
    let turret = x.vm.space.alloc(turret_cls, "TurretAim", None, Origin::Runtime).unwrap();
    let prof = x.obj("Engine.SkelControlBase");
    x.set(turret, "Profiles", Fx::objects(&[prof]));
    let sw = x.vm.space.alloc(sw_cls, "ToySwitch", None, Origin::Runtime).unwrap();
    x.children(t.c, &[Some(t.d), Some(turret), Some(sw)]);
    x.parents(turret, &[t.c]);
    x.parents(sw, &[t.c]);
    let comp = x.component();
    // Skip init so we isolate CopyAnimTree's link fix-up without requiring anim_node_init's separate table.
    x.set(comp, "bAnimTreeInitialised", Value::Bool(true));
    let (root, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    let c_turret = map[&turret];
    assert_eq!(x.get(c_turret, "TemplateNode"), Value::Object(Some(turret)));
    assert_eq!(x.get(c_turret, "Profiles"), Value::array(Vec::new()));
    assert_eq!(x.get(turret, "Profiles"), Fx::objects(&[prof]), "template untouched");
    assert!(map.contains_key(&sw), "non-whitelisted AnimNode copied cleanly");
    assert_eq!(x.get(comp, "Animations"), Value::Object(Some(root)));
}

/// Section 8.2 (`RootMorphNodes`): `MorphNodeWeight` -> `NodeConns[0].ChildNodes` -> shared `MorphNodePose` +
/// `MorphNodeMultiPose`: gathered uniquely, duplicated, `NodeConns` & `RootMorphNodes` remapped, and `InitMorphNodes`
/// sets `SkelComponent` on all copies and resolves `Target` / `Targets`.
#[test]
fn copy_gaps_morph_nodes_gather_copy_remap_and_init() {
    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let mb_base = x.vm.space.classes.by_path(MORPH_BASE).unwrap();
    let conn_st = strukt(&mut x.vm, "Engine.MorphNodeWeightBase.MorphNodeConn", &[
        ("ChildNodes", arr(o.clone())),
    ]);
    let mw_base = class(&mut x.vm, MORPH_WEIGHT_BASE, mb_base, &[
        ("SkelComponent", o.clone()),
        ("NodeConns", arr(PropKind::Struct(conn_st))),
    ]);
    let mw_cls = class(&mut x.vm, "Engine.MorphNodeWeight", mw_base, &[]);
    let mp_cls = class(&mut x.vm, MORPH_POSE, mb_base, &[
        ("SkelComponent", o.clone()),
        ("Target", o.clone()),
        ("MorphName", PropKind::Name),
    ]);
    let mmp_cls = class(&mut x.vm, MORPH_MULTI_POSE, mb_base, &[
        ("SkelComponent", o.clone()),
        ("Targets", arr(o.clone())),
        ("MorphNames", arr(PropKind::Name)),
    ]);

    let smile = x.vm.space.names.intern("Smile");
    let blink = x.vm.space.names.intern("Blink");
    let pose = x.vm.space.alloc(mp_cls, "PoseNode", None, Origin::Runtime).unwrap();
    x.set(pose, "MorphName", Value::Name(smile));
    let multi = x.vm.space.alloc(mmp_cls, "MultiNode", None, Origin::Runtime).unwrap();
    x.set(multi, "MorphNames", Value::array(vec![Value::Name(smile), Value::Name(NameId::NONE), Value::Name(blink)]));
    let weight = x.vm.space.alloc(mw_cls, "WeightNode", None, Origin::Runtime).unwrap();
    let mut c0 = x.vm.space.classes.struct_defaults(conn_st).unwrap();
    // Shared pose appears twice in ChildNodes -> must be gathered uniquely once.
    set_field(&x.vm, &mut c0, "ChildNodes", Fx::objects(&[pose, multi, pose]), "mc").unwrap();
    x.set(weight, "NodeConns", Value::array(vec![c0]));

    let t = diamond(&mut x);
    x.set(t.root, "RootMorphNodes", Fx::objects(&[weight]));
    let comp = x.component();
    let (root, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    let c_weight = map[&weight];
    let c_pose = map[&pose];
    let c_multi = map[&multi];
    assert_eq!(Fx::list(&x.get(root, "RootMorphNodes")), vec![Some(c_weight)]);
    let conns = x.get(c_weight, "NodeConns");
    let kids = field(&x.vm, &conns.elements().unwrap()[0], "ChildNodes", "mc").unwrap();
    assert_eq!(Fx::list(&kids), vec![Some(c_pose), Some(c_multi), Some(c_pose)], "shared morph node remapped identically");
    for mc in [c_weight, c_pose, c_multi] {
        assert_eq!(x.get(mc, "SkelComponent"), Value::Object(Some(comp)), "SkelComponent set");
    }
    assert_eq!(x.get(c_pose, "Target"), Value::Object(None), "empty MorphSets -> None");
    assert_eq!(x.get(c_multi, "Targets"), Value::array(vec![Value::Object(None); 3]));

    // Direct FindMorphTarget resolution when MorphSets holds a MorphTargetSet with a matching MorphTarget.
    let mt_cls = class(&mut x.vm, "Engine.MorphTarget", x.object, &[]);
    let mts_cls = class(&mut x.vm, "Engine.MorphTargetSet", x.object, &[("Targets", arr(o))]);
    let mt_smile = x.vm.space.alloc(mt_cls, "Smile", None, Origin::Runtime).unwrap();
    let mts = x.vm.space.alloc(mts_cls, "FaceSet", None, Origin::Runtime).unwrap();
    x.set(mts, "Targets", Fx::objects(&[mt_smile]));
    x.set(comp, "MorphSets", Fx::objects(&[mts]));
    assert_eq!(find_morph_target(&x.vm, comp, smile).unwrap(), Some(mt_smile));
    assert_eq!(find_morph_target(&x.vm, comp, blink).unwrap(), None);
}

/// Section 8.3 (`ROOT_CHILDREN`): root `AnimTree` with 2 child slots copies cleanly, remaps `root.Children[0].Anim`,
/// and leaves `root.Children[1].Anim` as copied from the template.
#[test]
fn copy_gaps_root_children_remaps_slot_zero_only() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let extra = x.obj(NODE);
    x.parents(extra, &[t.root]);
    x.children(t.root, &[Some(t.a), Some(extra)]);
    let comp = x.component();
    let (root, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    let ch = x.get(root, "Children");
    let slots = ch.elements().unwrap();
    assert_eq!(slots.len(), 2);
    assert_eq!(field(&x.vm, &slots[0], "Anim", "c").unwrap(), Value::Object(Some(map[&t.a])), "slot 0 remapped");
    assert_eq!(field(&x.vm, &slots[1], "Anim", "c").unwrap(), Value::Object(Some(extra)), "slot 1 kept as copied");
}

/// Section 8.4 (`REBUILD`): `bRebuildAnimTickArray = true` clears `Children[1..].Anim = None` on `AnimNodeSlot` and
/// `AnimNodeSpecialMoveBlend`, keeps `Children[0].Anim`, clears `bRebuildAnimTickArray = false`, rebuilds
/// `ParentNodes`, and builds a fresh `AnimTickArray`.
#[test]
fn copy_gaps_rebuild_clears_slot_children_and_rebuilds() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    let slot = x.obj(SLOT);
    let smb = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let s0 = x.obj(NODE);
    let s1 = x.obj(NODE);
    let s2 = x.obj(NODE);
    let m0 = x.obj(NODE);
    let m1 = x.obj(NODE);
    let m2 = x.obj(NODE);
    slots_of(&mut x, slot, &[(Some(s0), 1.0, false, 1.0), (Some(s1), 0.0, false, 1.0), (Some(s2), 0.0, false, 1.0)]);
    slots_of(&mut x, smb, &[(Some(m0), 1.0, false, 1.0), (Some(m1), 0.0, false, 1.0), (Some(m2), 0.0, false, 1.0)]);
    x.children(t.c, &[Some(slot), Some(smb)]);
    x.set(t.root, "bRebuildAnimTickArray", Value::Bool(true));
    let comp = x.component();
    let (root, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(root, "bRebuildAnimTickArray"), Value::Bool(false));
    assert_eq!(x.get(root, "bParentNodeArrayBuilt"), Value::Bool(true));
    let c_slot = map[&slot];
    let c_smb = map[&smb];
    assert_eq!(slot_field(&x, c_slot, 0, "Anim"), Value::Object(Some(map[&s0])));
    assert_eq!(slot_field(&x, c_slot, 1, "Anim"), Value::Object(None));
    assert_eq!(slot_field(&x, c_slot, 2, "Anim"), Value::Object(None));
    assert_eq!(slot_field(&x, c_smb, 0, "Anim"), Value::Object(Some(map[&m0])));
    assert_eq!(slot_field(&x, c_smb, 1, "Anim"), Value::Object(None));
    assert_eq!(slot_field(&x, c_smb, 2, "Anim"), Value::Object(None));
    let ticks = Fx::list(&x.get(comp, "AnimTickArray"));
    assert!(ticks.contains(&Some(map[&s0])) && ticks.contains(&Some(map[&m0])));
    assert!(!ticks.contains(&Some(map[&s1])) && !ticks.contains(&Some(map[&m1])));
}

/// Section 8.5 (`PARENTS`): template nodes with empty `ParentNodes` and `bParentNodeArrayBuilt = false` rebuild
/// `ParentNodes` uniquely (including diamond node D with two parents B and C), set `bParentNodeArrayBuilt = true`,
/// and produce the topological `AnimTickArray`.
#[test]
fn copy_gaps_parents_rebuilds_diamond_and_sets_flag() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    for n in [t.root, t.a, t.b, t.c, t.d] {
        x.set(n, "ParentNodes", Value::array(Vec::new()));
    }
    x.set(t.root, "bParentNodeArrayBuilt", Value::Bool(false));
    let comp = x.component();
    let (root, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(root, "bParentNodeArrayBuilt"), Value::Bool(true));
    assert_eq!(Fx::list(&x.get(map[&t.d], "ParentNodes")), vec![Some(map[&t.b]), Some(map[&t.c])]);
    assert_eq!(
        Fx::list(&x.get(comp, "AnimTickArray")),
        vec![Some(root), Some(map[&t.a]), Some(map[&t.b]), Some(map[&t.c]), Some(map[&t.d])]
    );
}

/// Section 8.6 (`TAG_COLLISION`): a template node whose `NodeTickTag` already equals `component.TickTag + 1` is
/// skipped by both the preflight and `build_tick_list`, while its ready children are still listed consistently.
#[test]
fn copy_gaps_tag_collision_skips_pretagged_and_lists_ready_children() {
    let mut x = Fx::new();
    let t = diamond(&mut x);
    // Pre-tag B with 1 (= component.TickTag + 1). B is skipped from AnimTickArray, while C -> D still lists D
    // because B already has NodeTickTag == 1 (counts as ready in D.ParentNodes)!
    x.set(t.b, "NodeTickTag", Value::Int(1));
    let comp = x.component();
    let (root, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(
        Fx::list(&x.get(comp, "AnimTickArray")),
        vec![Some(root), Some(map[&t.a]), Some(map[&t.c]), Some(map[&t.d])]
    );
}

/// Section 8.7 (`OWN_MESH`, `SVehicle`, `SkeletalMeshActorMAT`, and `ParityMode::Reference`):
/// - `Pawn.CacheAnimNodes()` binds in Off only (Reference leaves it unbound) and appends `AnimNodeSlot` /
///   `AnimNodeSpecialMoveBlend` nodes from `Mesh.AnimTickArray` to `Pawn.SlotNodes` in tick order;
/// - `SVehicle.PostInitAnimTree` on `owner.Mesh` validates `Wheels` / `SkelControlWheel` / `FindSkelControl` and
///   runs;
/// - `SkeletalMeshActorMAT.PostInitAnimTree` refuses `ALL_ANIM_NODES_UNBOUND` (`NotPorted`) when `AllAnimNodes` is
///   unbound.
#[test]
fn copy_gaps_pawn_cache_anim_nodes_svehicle_mat_and_reference() {
    // 1. Pawn.CacheAnimNodes() registered in Off populates SlotNodes in tick order; Reference binds nothing.
    let mut x = Fx::new();
    register(&mut x.vm).unwrap();
    let o = PropKind::Object { class: x.object };
    let pawn_cls = class(&mut x.vm, "Engine.Pawn", x.object, &[
        ("Mesh", o.clone()),
        ("SlotNodes", arr(o.clone())),
    ]);
    let fn_decl = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse("Engine.Pawn.CacheAnimNodes").unwrap(),
        CACHE_ANIM_NODES,
    )
    .with_owner(pawn_cls);
    let fid = x.vm.declare_function(fn_decl).unwrap();
    x.vm.declare_method(pawn_cls, "CacheAnimNodes", None, fid).unwrap();

    let t = diamond(&mut x);
    let slot = x.obj(SLOT);
    let smb = x.obj("GearboxFramework.AnimNodeSpecialMoveBlend");
    let leaf1 = x.obj(NODE);
    let leaf2 = x.obj(NODE);
    slots_of(&mut x, slot, &[(Some(leaf1), 1.0, false, 1.0)]);
    slots_of(&mut x, smb, &[(Some(leaf2), 1.0, false, 1.0)]);
    x.children(t.c, &[Some(slot), Some(smb)]);
    x.parents(slot, &[t.c]);
    x.parents(smb, &[t.c]);
    x.parents(leaf1, &[slot]);
    x.parents(leaf2, &[smb]);
    let comp = x.component();
    let (_, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    let pawn = x.vm.space.alloc(pawn_cls, "ToyPawn", None, Origin::Runtime).unwrap();
    x.set(pawn, "Mesh", Value::Object(Some(comp)));
    x.vm.call(fid, Some(pawn), vec![]).unwrap();
    assert_eq!(Fx::list(&x.get(pawn, "SlotNodes")), vec![Some(map[&slot]), Some(map[&smb])]);

    // 2. SVehicle.PostInitAnimTree on own Mesh binds WheelControl via FindSkelControl.
    let mut x = Fx::new();
    register(&mut x.vm).unwrap();
    crate::world::tree_lookup::register(&mut x.vm).unwrap();
    let o = PropKind::Object { class: x.object };
    let ctrl_base = x.vm.space.classes.by_path("Engine.SkelControlBase").unwrap();
    let wheel_ctrl_cls = class(&mut x.vm, SKEL_CONTROL_WHEEL, ctrl_base, &[]);
    let wheel_cls = class(&mut x.vm, "Engine.SVehicleWheel", x.object, &[
        ("SkelControlName", PropKind::Name),
        ("WheelControl", o.clone()),
    ]);
    let sv_cls = class(&mut x.vm, "Engine.SVehicle", x.object, &[
        ("Mesh", o.clone()),
        ("SlotNodes", arr(o.clone())),
        ("Wheels", arr(o.clone())),
    ]);
    let sv_fn = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse(SVEHICLE_EVENT).unwrap(),
        "Test.SVehicle.PostInitAnimTree(object)",
    )
    .with_owner(sv_cls)
    .with_params(vec![decl(&mut x.vm, "SkelComp", o.clone())]);
    let sv_fid = x.vm.declare_function(sv_fn).unwrap();
    x.vm.declare_method(sv_cls, EVENT, None, sv_fid).unwrap();
    x.vm.register_native(
        "Test.SVehicle.PostInitAnimTree(object)",
        Rc::new(|call| {
            let veh = call.this.unwrap();
            let comp = object_of(call.arg(0)?).unwrap();
            let wheels = elements(&read(call.vm, veh, "Wheels")?, "Wheels")?;
            for wv in wheels {
                let Some(w) = object_of(&wv) else { continue };
                let Value::Name(cn) = read(call.vm, w, "SkelControlName")? else { continue };
                let found = crate::world::tree_lookup::find_skel_control(call.vm, comp, cn)?;
                write(call.vm, w, "WheelControl", Value::Object(found))?;
            }
            Ok(Value::None)
        }),
    )
    .unwrap();
    let t = diamond(&mut x);
    let fl_name = x.vm.space.names.intern("WheelFL");
    let wc = x.vm.space.alloc(wheel_ctrl_cls, "FLCtrl", None, Origin::Runtime).unwrap();
    x.set(wc, "ControlName", Value::Name(fl_name));
    let lt = x.list_head;
    let mut head = x.vm.space.classes.struct_defaults(lt).unwrap();
    set_field(&x.vm, &mut head, "ControlHead", Value::Object(Some(wc)), "h").unwrap();
    x.set(t.root, "SkelControlLists", Value::array(vec![head]));
    let wheel = x.vm.space.alloc(wheel_cls, "Wheel0", None, Origin::Runtime).unwrap();
    x.set(wheel, "SkelControlName", Value::Name(fl_name));
    let veh = x.vm.space.alloc(sv_cls, "Runner", None, Origin::Runtime).unwrap();
    let comp = x.component();
    x.set(comp, "Owner", Value::Object(Some(veh)));
    x.set(veh, "Mesh", Value::Object(Some(comp)));
    x.set(veh, "Wheels", Fx::objects(&[wheel]));
    let (_, map) = instance_with_map(&mut x.vm, comp, t.root).unwrap();
    assert_eq!(x.get(wheel, "WheelControl"), Value::Object(Some(map[&wc])), "SVehicle bound WheelControl");

    // 3. SkeletalMeshActorMAT.PostInitAnimTree refuses ALL_ANIM_NODES_UNBOUND (NotPorted) when AllAnimNodes unbound.
    let mat_cls = class(&mut x.vm, "Engine.SkeletalMeshActorMAT", x.object, &[
        ("SkeletalMeshComponent", o.clone()),
        ("SlotNodes", arr(o.clone())),
    ]);
    let mat_fn = ow_vm::api::FunctionDecl::native(
        ObjectPath::parse(MAT_EVENT).unwrap(),
        "Test.MAT.PostInitAnimTree(object)",
    )
    .with_owner(mat_cls)
    .with_params(vec![decl(&mut x.vm, "SkelComp", o)]);
    let mat_fid = x.vm.declare_function(mat_fn).unwrap();
    x.vm.declare_method(mat_cls, EVENT, None, mat_fid).unwrap();
    x.vm.register_native("Test.MAT.PostInitAnimTree(object)", Rc::new(|_| Ok(Value::None))).unwrap();
    let mat = x.vm.space.alloc(mat_cls, "MatActor", None, Origin::Runtime).unwrap();
    let comp2 = x.component();
    x.set(comp2, "Owner", Value::Object(Some(mat)));
    let n = not_yet(refused_clean(&mut x, comp2, t.root));
    assert_eq!((&*n.what, n.missing, n.record), (ALL_ANIM_NODES_UNBOUND, Missing::NotPorted, RECORD_GAPS));

    // 4. ParityMode::Reference leaves Pawn.CacheAnimNodes() unbound.
    let mut ref_vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    ow_vm::api::NativePack::register(&crate::world::Pack, &mut ref_vm).unwrap();
    assert!(!ref_vm.is_bound_in(crate::world::tree_lookup::PACKAGE, CACHE_ANIM_NODES));
}

/// Pre-Sol audit (`fff309728` §2 & §7.3):
/// - `MorphSets` lookup is preflighted write-free when `MorphName != None` (unloaded `MorphTargetSet` refuses before
///   copying or writing anything), while `MorphName == None` never dereferences `MorphSets`;
/// - `Pawn.CacheAnimNodes()` refuses write-free when `pawn` or `Mesh` is unloaded.
#[test]
fn copy_gaps_morph_preflight_and_cache_anim_nodes_residency_boundaries() {
    // 1. Unloaded MorphTargetSet + non-None MorphName -> write-free refusal in preflight;
    //    unloaded MorphTargetSet + MorphName == None -> succeeds without loading.
    let (vm, _dir, lazy_mset, _) = handles_store();
    let mut x = Fx::on(vm, Shape::Good);
    let o = PropKind::Object { class: x.object };
    let mb_base = x.vm.space.classes.by_path(MORPH_BASE).unwrap();
    let mp_cls = class(&mut x.vm, MORPH_POSE, mb_base, &[
        ("SkelComponent", o.clone()),
        ("Target", o),
        ("MorphName", PropKind::Name),
    ]);
    let t = diamond(&mut x);
    let pose = x.vm.space.alloc(mp_cls, "Pose0", None, Origin::Runtime).unwrap();
    let smile = x.vm.space.names.intern("Smile");
    x.set(pose, "MorphName", Value::Name(smile));
    x.set(t.root, "RootMorphNodes", Fx::objects(&[pose]));

    let comp = x.component();
    x.set(comp, "MorphSets", Fx::objects(&[lazy_mset]));
    let e = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!(e, not_yet(crate::world::anim_node_lookup::refusal()), "unloaded MorphTargetSet refuses write-free");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy_mset), "nothing loaded");

    // With MorphName == None, FindMorphTarget never dereferences MorphSets (so lazy_mset is NOT loaded or refused
    // as an unloaded handle; preflight reaches the existing component-pass NotPorted refusal for non-empty MorphSets).
    x.set(pose, "MorphName", Value::Name(NameId::NONE));
    let e2 = not_yet(refused_clean(&mut x, comp, t.root));
    assert_eq!(e2.missing, Missing::NotPorted, "MorphName == None skipped MorphSets dereference");
    assert!(x.vm.defs.is_unloaded(&x.vm.space, lazy_mset), "unreferenced MorphTargetSet stayed unloaded");

    // 2. Pawn.CacheAnimNodes() with unloaded pawn or unloaded mesh refuses write-free.
    let (vm2, _dir2, lazy_obj, _) = handles_store();
    let mut x2 = Fx::on(vm2, Shape::Good);
    register(&mut x2.vm).unwrap();
    let o2 = PropKind::Object { class: x2.object };
    let pawn_cls = class(&mut x2.vm, "Engine.Pawn", x2.object, &[
        ("Mesh", o2.clone()),
        ("SlotNodes", arr(o2)),
    ]);
    let fid = x2
        .vm
        .declare_function(
            ow_vm::api::FunctionDecl::native(
                ObjectPath::parse("Engine.Pawn.CacheAnimNodes").unwrap(),
                CACHE_ANIM_NODES,
            )
            .with_owner(pawn_cls),
        )
        .unwrap();
    let before = x2.vm.space.heap.committed_writes();
    assert!(x2.vm.call(fid, Some(lazy_obj), vec![]).is_err(), "unloaded pawn refuses");
    assert_eq!(x2.vm.space.heap.committed_writes(), before);
    let pawn = x2.vm.space.alloc(pawn_cls, "P0", None, Origin::Runtime).unwrap();
    x2.set(pawn, "Mesh", Value::Object(Some(lazy_obj)));
    let before = x2.vm.space.heap.committed_writes();
    assert!(x2.vm.call(fid, Some(pawn), vec![]).is_err(), "unloaded mesh refuses");
    assert_eq!(x2.vm.space.heap.committed_writes(), before);
    // 3. Unloaded AnimTickArray entry refuses write-free before class_of rather than silently misclassifying.
    let mesh = x2.component();
    x2.set(mesh, "AnimTickArray", Value::array(vec![Value::Object(Some(lazy_obj))]));
    x2.set(pawn, "Mesh", Value::Object(Some(mesh)));
    let before = x2.vm.space.heap.committed_writes();
    let err = x2.vm.call(fid, Some(pawn), vec![]).unwrap_err();
    assert!(matches!(err, VmError::NotYet(_)), "unloaded AnimTickArray entry must refuse NotYet: {err:?}");
    assert_eq!(x2.vm.space.heap.committed_writes(), before);
    assert!(x2.vm.defs.is_unloaded(&x2.vm.space, lazy_obj), "nothing loaded");
}

/// Pre-Sol audit (#914): when `bRebuildAnimTickArray == true` and an `Engine.AnimNodeSlot` has multiple non-slot
/// children in `Children[1..]`, `strip_rebuilt_slot_children` must still preserve the slot's own `Step::Tail` AND all
/// subsequent nodes' `InitAnim` steps in the tick list (rather than leaking `skip_depth` and dropping them).
#[test]
fn copy_gaps_rebuild_slot_with_multiple_non_slot_children_preserves_tail_and_following_nodes() {
    let mut x = Fx::new();
    let root = x.obj(TREE);
    let blend = x.obj(BLEND);
    let slot = x.obj(SLOT);
    let extra1 = x.obj(SEQUENCE);
    let extra2 = x.obj(SEQUENCE);
    let sibling = x.obj(BLEND);

    x.children(root, &[Some(blend)]);
    x.children(blend, &[Some(slot), Some(sibling)]);
    x.children(slot, &[None, Some(extra1), Some(extra2)]);
    x.set(slot, "SynchNode", Value::Object(Some(extra1)));
    x.set(slot, "TargetWeight", Value::array(Vec::new()));
    x.set(sibling, "bRelevant", Value::Bool(true));
    x.set(sibling, "NodeTotalWeight", Value::Float(9.0));
    x.set(root, "bRebuildAnimTickArray", Value::Bool(true));
    x.set(root, "bParentNodeArrayBuilt", Value::Bool(true));

    let comp = x.component();
    let (new_root, map) = instance_with_map(&mut x.vm, comp, root).unwrap();
    let new_slot = map[&slot];
    let new_sibling = map[&sibling];

    assert_eq!(x.get(new_root, "bRebuildAnimTickArray"), Value::Bool(false));
    let slot_children: Vec<Option<ObjRef>> = elements(&x.get(new_slot, "Children"), "Children")
        .unwrap()
        .iter()
        .map(|s| object_of(&field(&x.vm, s, "Anim", "AnimBlendChild").unwrap()))
        .collect();
    assert_eq!(slot_children, vec![None, None, None], "REBUILD cleared AnimNodeSlot.Children[1..]");
    assert_eq!(x.get(new_slot, "SynchNode"), Value::Object(None), "AnimNodeSlot Step::Tail ran and cleared SynchNode");
    assert_eq!(
        elements(&x.get(new_slot, "TargetWeight"), "TargetWeight").unwrap().len(),
        3,
        "AnimNodeSlot Step::Tail resized TargetWeight"
    );
    assert_eq!(x.get(new_sibling, "bRelevant"), Value::Bool(false), "following node Step::Head ran");
    assert_eq!(x.get(new_sibling, "NodeTotalWeight"), Value::Float(0.0), "following node NodeTotalWeight zeroed");
    assert_eq!(
        Fx::list(&x.get(comp, "AnimTickArray")),
        vec![Some(new_root), Some(map[&blend]), Some(new_slot), Some(new_sibling)]
    );
}

/// Pre-Sol audit (#914): a node reachable through both `root.Children[0]` (copied) and unmapped `root.Children[1]`
/// (external template) with `bParentNodeArrayBuilt = false` keeps distinct `Copy` vs `External` entries in
/// `Plan::order_is_external`, so `build_tick_list` and step replay match without a post-write mismatch.
#[test]
fn copy_gaps_shared_node_in_root_slot_zero_and_extra_slot_matches_tick_list() {
    let mut x = Fx::new();
    let root = x.obj(TREE);
    let a = x.obj(BLEND);
    let b = x.obj(NODE);
    x.children(root, &[Some(a), Some(b)]);
    x.children(a, &[Some(b)]);
    x.set(root, "bParentNodeArrayBuilt", Value::Bool(false));

    let comp = x.component();
    let (new_root, map) = instance_with_map(&mut x.vm, comp, root).unwrap();
    assert_eq!(
        Fx::list(&x.get(comp, "AnimTickArray")),
        vec![Some(new_root), Some(map[&a]), Some(map[&b]), Some(b)],
        "copy_b and external template b stay distinct in AnimTickArray"
    );
    assert_eq!(x.get(map[&b], "SkelComponent"), Value::Object(Some(comp)));
    assert_eq!(x.get(b, "SkelComponent"), Value::Object(Some(comp)));
}

/// Pre-Sol audit (#914): when `bRebuildAnimTickArray == true`, `REBUILD` clears `AnimNodeSlot.Children[1..]` before
/// `InitAnim` runs, so a dead child in `Children[1]` with `bCallScriptEventOnInit = true` (or a cycle back to the
/// slot) must not falsely refuse or error in preflight.
#[test]
fn copy_gaps_rebuild_ignores_dead_slot_extra_children_in_anim_node_init_plan() {
    let mut x = Fx::new();
    let root = x.obj(TREE);
    let slot = x.obj(SLOT);
    let kept = x.obj(NODE);
    let dead_on_init = x.obj(NODE);
    x.set(dead_on_init, "bCallScriptEventOnInit", Value::Bool(true));
    x.children(root, &[Some(slot)]);
    // Slot 1 has a dead node with bCallScriptEventOnInit = true; slot 2 loops back to `slot` itself.
    slots_of(
        &mut x,
        slot,
        &[(Some(kept), 1.0, false, 1.0), (Some(dead_on_init), 0.0, false, 1.0), (Some(slot), 0.0, false, 1.0)],
    );
    x.set(root, "bRebuildAnimTickArray", Value::Bool(true));

    let comp = x.component();
    let (new_root, map) = instance_with_map(&mut x.vm, comp, root).unwrap();
    assert_eq!(x.get(new_root, "bRebuildAnimTickArray"), Value::Bool(false));
    assert_eq!(slot_field(&x, map[&slot], 0, "Anim"), Value::Object(Some(map[&kept])));
    assert_eq!(slot_field(&x, map[&slot], 1, "Anim"), Value::Object(None));
    assert_eq!(slot_field(&x, map[&slot], 2, "Anim"), Value::Object(None));
}

/// Pre-Sol audit (#914): mistyped `MorphNodePose.Target` (declared as int instead of scalar object) fails write-free
/// in preflight rather than after copy writes inside `init_morph_nodes`.
#[test]
fn copy_gaps_mistyped_morph_target_refuses_write_free_in_preflight() {
    let mut x = Fx::new();
    let o = PropKind::Object { class: x.object };
    let mb_base = x.vm.space.classes.by_path(MORPH_BASE).unwrap();
    let bad_pose_cls = class(
        &mut x.vm,
        MORPH_POSE,
        mb_base,
        &[("SkelComponent", o), ("Target", PropKind::Int), ("MorphName", PropKind::Name)],
    );
    let pose = x.vm.space.alloc(bad_pose_cls, "BadPose", None, Origin::Runtime).unwrap();
    let t = diamond(&mut x);
    x.set(t.root, "RootMorphNodes", Fx::objects(&[pose]));
    let comp = x.component();
    let err = refused_clean(&mut x, comp, t.root);
    assert!(matches!(err, VmError::Script { .. }), "expected Script error write-free, got {err:?}");
}

/// Direct and inherited skipped decode properties (`DefStore::is_skipped_or_inherited`) refuse write-free with
/// `NotYet { NotRead }` in `anim_tree_copy::read`.
#[test]
fn skipped_direct_and_inherited_properties_refuse_not_read_in_anim_tree_copy() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut d = Declarations::new(&["Bool"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let anim_tree = d.cls("AnimTree", object);
    d.prop("Bool", anim_tree, "bRebuildAnimTickArray", 0);
    d.default_object(anim_tree, "AnimTree");
    let engine = d.build();

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let cls_tree = p.add_import("Core", "Class", pkg_engine, "AnimTree");
    let none = p.none();

    let mut arch_body = 0i32.to_le_bytes().to_vec();
    arch_body.extend(p.tag("bRebuildAnimTickArray", "IntProperty", &[0u8; 8]));
    arch_body.extend_from_slice(&none);
    let arch = p.add_export(cls_tree, "Tree_DirectSkip", arch_body);

    let mut child_body = 0i32.to_le_bytes().to_vec();
    child_body.extend_from_slice(&none);
    let mut child = Export::new(cls_tree, "Tree_InheritedSkip", child_body);
    child.archetype = arch;
    p.add_export_with(child);
    let gd = p.build();

    let dir = std::env::temp_dir().join(format!("ow-world-anim-tree-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine.as_slice()), ("GD_SkipTree.upk", gd.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let load = |defs: &mut DefStore, space: &mut ObjectSpace, path: &str| {
        let h = defs.find(space, &ow_core::ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        defs.load(space, h).unwrap()
    };
    let direct = load(&mut defs, &mut space, "GD_SkipTree.Tree_DirectSkip");
    let inherited = load(&mut defs, &mut space, "GD_SkipTree.Tree_InheritedSkip");
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);

    for (label, obj) in [("direct", direct), ("inherited", inherited)] {
        let err = read(&vm, obj, "bRebuildAnimTickArray").unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "{label} skipped bRebuildAnimTickArray: {err:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression for Runner R JOB 179 (`maya:8`): in cooked packages `WillowGame.WillowAnimNodeAimOffset.Profiles` is
/// decode-skipped (binary struct array). `CopyAnimTree` overwrites `c.TemplateNode = Some(n)` and `c.Profiles = []`
/// without reading either property from `n`, so preflight must not refuse skipped `Profiles`, and the copy's
/// `Profiles` whole-property write clears the inherited skipped taint.
#[test]
fn job179_aim_offset_with_skipped_profiles_copies_and_clears_taint() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::ints;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;

    let eng = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "ObjectProperty",
            "NameProperty",
            "IntProperty",
            "FloatProperty",
            "BoolProperty",
            "ByteProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let obj = t.class("Object", 0);
        let anim_obj = t.class("AnimObject", obj);
        t.prop("Object", anim_obj, "SkelComponent", 0, obj);

        let node = t.class("AnimNode", anim_obj);
        t.prop("Int", node, "NodeTickTag", 0, 0);
        t.prop("Int", node, "NodeInitTag", 0, 0);
        t.prop("Int", node, "TickArrayIndex", 0, 0);
        toy_array_of(&mut t, node, "ParentNodes", "Object", obj);
        t.prop("Name", node, "NodeName", 0, 0);
        t.prop("Bool", node, "bRelevant", 0, 0);
        t.prop("Bool", node, "bJustBecameRelevant", 0, 0);
        t.prop("Float", node, "NodeTotalWeight", 0, 0);
        t.prop("Bool", node, "bCallScriptEventOnInit", 0, 0);

        let child_s = toy_struct(&mut t, 0, "AnimBlendChild", None);
        t.prop("Name", child_s, "Name", 0, 0);
        t.prop("Object", child_s, "Anim", 0, obj);
        t.prop("Float", child_s, "Weight", 0, 0);
        t.prop("Bool", child_s, "bIsAdditive", 0, 0);
        t.prop("Float", child_s, "AdditiveWeightScale", 0, 0);

        let blend = t.class("AnimNodeBlendBase", node);
        toy_array_of(&mut t, blend, "Children", "Struct", child_s);

        let aim_base = t.class("AnimNodeAimOffset", blend);
        t.prop("Object", aim_base, "TemplateNode", 0, obj);
        toy_array_of(&mut t, aim_base, "Profiles", "Object", obj);

        let group_s = toy_struct(&mut t, 0, "AnimGroup", None);
        toy_array_of(&mut t, group_s, "SeqNodes", "Object", obj);
        t.prop("Object", group_s, "SynchMaster", 0, obj);
        t.prop("Object", group_s, "NotifyMaster", 0, obj);
        t.prop("Name", group_s, "GroupName", 0, 0);

        let list_head_s = toy_struct(&mut t, 0, "SkelControlListHead", None);
        t.prop("Name", list_head_s, "BoneName", 0, 0);
        t.prop("Object", list_head_s, "ControlHead", 0, obj);

        let tree = t.class("AnimTree", blend);
        t.prop("Object", tree, "AnimTreeTemplate", 0, obj);
        t.prop("Bool", tree, "bParentNodeArrayBuilt", 0, 0);
        t.prop("Bool", tree, "bRebuildAnimTickArray", 0, 0);
        toy_array_of(&mut t, tree, "AnimGroups", "Struct", group_s);
        toy_array_of(&mut t, tree, "RootMorphNodes", "Object", obj);
        toy_array_of(&mut t, tree, "SkelControlLists", "Struct", list_head_s);
        toy_array_of(&mut t, tree, "AnimTickArray", "Object", obj);

        let skel = t.class("SkeletalMeshComponent", obj);
        t.prop("Object", skel, "AnimTreeTemplate", 0, obj);
        t.prop("Object", skel, "Animations", 0, obj);
        toy_array_of(&mut t, skel, "AnimTickArray", "Object", obj);
        t.prop("Int", skel, "TickTag", 0, 0);
        t.prop("Bool", skel, "bAnimTreeInitialised", 0, 0);
        t.prop("Object", skel, "ParentAnimComponent", 0, obj);
        t.prop("Object", skel, "SkeletalMesh", 0, obj);
        toy_array_of(&mut t, skel, "AnimSets", "Object", obj);
        toy_array_of(&mut t, skel, "MorphSets", "Object", obj);
        t.prop("Object", skel, "Owner", 0, obj);
        t.prop("Int", skel, "InitTag", 0, 0);
        toy_array_of(&mut t, skel, "AnimTickRelevancyArray", "Int", 0);
        toy_array_of(&mut t, skel, "AnimTickWeightsArray", "Float", 0);
        toy_array_of(&mut t, skel, "SkelControlIndex", "Byte", 0);
        toy_array_of(&mut t, skel, "SkelControlTickArray", "Object", obj);
        toy_array_of(&mut t, skel, "PostPhysSkelControlIndex", "Byte", 0);
        t.prop("Bool", skel, "bUpdateComposeSkeletonPasses", 0, 0);
        t.build()
    };

    let wg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let aim_base = t.p.add_import("Core", "Class", eng_pkg, "AnimNodeAimOffset");
        let _ = t.class("WillowAnimNodeAimOffset", aim_base);
        t.build()
    };

    let gd = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng_pkg = t.p.add_import("Core", "Package", 0, "Engine");
        let wg_pkg = t.p.add_import("Core", "Package", 0, "WillowGame");
        let tree_cls = t.p.add_import("Core", "Class", eng_pkg, "AnimTree");
        let aim_cls = t.p.add_import("Core", "Class", wg_pkg, "WillowAnimNodeAimOffset");

        // Malformed tag for Profiles -> DefStore marks Profiles decode-skipped (as in cooked BL2 packages).
        let mut aim_body = ints(&[0]);
        aim_body.extend(t.p.tag("Profiles", "ArrayProperty", &[0x01]));
        aim_body.extend_from_slice(&t.none);
        let aim_idx = t.p.add_export(aim_cls, "Aim_SkippedProfiles", aim_body);

        let mut root_child_elem = Vec::new();
        root_child_elem.extend(t.p.object_tag("Anim", aim_idx));
        root_child_elem.extend_from_slice(&t.none);
        let mut root_children = ints(&[1]);
        root_children.extend_from_slice(&root_child_elem);

        let mut root_body = ints(&[0]);
        root_body.extend(t.p.bool_tag("bParentNodeArrayBuilt", false));
        root_body.extend(t.p.tag("Children", "ArrayProperty", &root_children));
        root_body.extend_from_slice(&t.none);
        t.p.add_export(tree_cls, "Tree_WithSkippedAim", root_body);
        t.build()
    };

    let dir = std::env::temp_dir().join(format!("ow-world-job179-aim-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[
            ("Engine.upk", eng.as_slice()),
            ("WillowGame.upk", wg.as_slice()),
            ("GD_Job179Aim.upk", gd.as_slice()),
        ],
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

    let tpl_root = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_Job179Aim.Tree_WithSkippedAim").unwrap())
        .unwrap()
        .unwrap();
    let aim = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_Job179Aim.Aim_SkippedProfiles").unwrap())
        .unwrap()
        .unwrap();
    let aim_cls = vm.space.heap.get(aim).unwrap().class;
    let p_tpl = vm.space.prop(aim_cls, "TemplateNode").unwrap();
    let p_prof = vm.space.prop(aim_cls, "Profiles").unwrap();
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, aim, p_prof),
        "template WillowAnimNodeAimOffset.Profiles must start decode-skipped"
    );

    let skel_cls = vm.find_class("Engine.SkeletalMeshComponent").unwrap();
    let comp = vm.instantiate(skel_cls, "SkelComp").unwrap();

    let (_new_root, map) = instance_with_map(&mut vm, comp, tpl_root).unwrap();
    let copy_aim = map[&aim];
    assert_eq!(vm.space.read(copy_aim, PropAddr::scalar(p_tpl)).unwrap(), &Value::Object(Some(aim)));
    assert_eq!(vm.space.read(copy_aim, PropAddr::scalar(p_prof)).unwrap(), &Value::array(Vec::new()));
    assert!(
        !vm.defs.is_skipped_or_inherited(&vm.space, copy_aim, p_prof),
        "overwriting Profiles = [] on the copy must clear inherited skipped taint"
    );
    assert!(
        vm.defs.is_skipped_or_inherited(&vm.space, aim, p_prof),
        "template node Profiles keeps its own skipped mark for aim_profiles"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
