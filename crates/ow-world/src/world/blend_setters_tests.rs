//! 2.A to 2.C of NATIVE_LINK1_TAIL_SETTERS.md on invented classes (AGENTS.md rule 9: invented objects and values,
//! the class and field names the packages'). Every refusal leaves #518's counters, `class_code_loads` and the name
//! table unchanged; lazy objects are slotless stand-ins.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::Missing;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    find: FuncId,
    blend_fn: FuncId,
    active_child: FuncId,
    component: ClassId,
    node: ClassId,
    blend: ClassId,
    feather: ClassId,
    per_bone: ClassId,
    list: ClassId,
    child: StructId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn native(vm: &mut Vm, path: &str, key: &str, owner: ClassId, params: Vec<PropertyDecl>) -> FuncId {
    let d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key).with_owner(owner).with_params(params);
    vm.declare_function(d).unwrap()
}

fn fx() -> Fx {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let props = vec![
        decl(&mut vm, "AnimTickArray", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "Animations", o.clone()),
        decl(&mut vm, "bRecentlyRendered", PropKind::Bool),
    ];
    let component = vm.space.classes.define("Engine.SkeletalMeshComponent", Some(object), props).unwrap();
    let props = vec![decl(&mut vm, "SkelComponent", o.clone()), decl(&mut vm, "NodeName", PropKind::Name)];
    let node = vm.space.classes.define("Engine.AnimNode", Some(object), props).unwrap();
    let weight = vec![decl(&mut vm, "Anim", o.clone()), decl(&mut vm, "Weight", PropKind::Float)];
    let child = vm.space.classes.define_struct("Engine.AnimNodeBlendBase.AnimBlendChild", None, weight).unwrap();
    let props = vec![decl(&mut vm, "Children", PropKind::Array(Box::new(PropKind::Struct(child))))];
    let base = vm.space.classes.define("Engine.AnimNodeBlendBase", Some(node), props).unwrap();
    let props = vec![
        decl(&mut vm, "Child2Weight", PropKind::Float),
        decl(&mut vm, "Child2WeightTarget", PropKind::Float),
        decl(&mut vm, "BlendTimeToGo", PropKind::Float),
        decl(&mut vm, "bSkipBlendWhenNotRendered", PropKind::Bool),
    ];
    let blend = vm.space.classes.define("Engine.AnimNodeBlend", Some(base), props).unwrap();
    let feather = vm.space.classes.define("WillowGame.WillowAnimNodeFeatherBlend", Some(blend), vec![]).unwrap();
    let per_bone = vm.space.classes.define("Engine.AnimNodeBlendPerBone", Some(blend), vec![]).unwrap();
    let list = vm.space.classes.define("Engine.AnimNodeBlendList", Some(base), vec![]).unwrap();
    let nodes = decl(&mut vm, "Nodes", PropKind::Array(Box::new(o))).with_flags(PropertyDecl::PARAM | PropertyDecl::OUT);
    let name = decl(&mut vm, "NodeName", PropKind::Name).with_flags(PropertyDecl::PARAM);
    let find = native(&mut vm, "Engine.AnimNode.FindAllAnimNodes", FIND_ALL_ANIM_NODES, node, vec![nodes, name]);
    let a = decl(&mut vm, "BlendTarget", PropKind::Float).with_flags(PropertyDecl::PARAM);
    let b = decl(&mut vm, "BlendTime", PropKind::Float).with_flags(PropertyDecl::PARAM);
    let blend_fn = native(&mut vm, "Engine.AnimNodeBlend.SetBlendTarget", SET_BLEND_TARGET, blend, vec![a, b]);
    let a = decl(&mut vm, "ChildIndex", PropKind::Int).with_flags(PropertyDecl::PARAM);
    let b = decl(&mut vm, "BlendTime", PropKind::Float).with_flags(PropertyDecl::PARAM);
    let active_child = native(&mut vm, "Engine.AnimNodeBlendList.SetActiveChild", SET_ACTIVE_CHILD_KEY, list, vec![a, b]);
    register(&mut vm).unwrap();
    Fx { vm, find, blend_fn, active_child, component, node, blend, feather, per_bone, list, child }
}

impl Fx {
    fn make(&mut self, class: ClassId, name: &str) -> ObjRef {
        self.vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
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

    fn name(&mut self, s: &str) -> Value {
        Value::Name(self.vm.space.names.intern(s))
    }

    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads(), vm.space.names.len())
    }

    fn refusal(&mut self, f: FuncId, this: ObjRef, args: Vec<Value>) -> VmError {
        let before = self.marks();
        let e = self.vm.call(f, Some(this), args).unwrap_err();
        assert_eq!(self.marks(), before, "a refusal writes nothing");
        e
    }

    /// A tree root with tick-list nodes named `names`, its live component pointing back at it.
    fn tree(&mut self, names: &[&str]) -> (ObjRef, ObjRef, Vec<ObjRef>) {
        let (node_class, comp_class) = (self.node, self.component);
        let root = self.make(node_class, "Root");
        let comp = self.make(comp_class, "Mesh");
        let mut nodes = vec![root];
        for (i, n) in names.iter().enumerate() {
            let x = self.make(node_class, &format!("Node_{i}"));
            let v = self.name(n);
            self.set(x, "NodeName", v);
            nodes.push(x);
        }
        self.set(root, "SkelComponent", Value::Object(Some(comp)));
        self.set(comp, "Animations", Value::Object(Some(root)));
        self.set(comp, "AnimTickArray", Value::array(nodes.iter().map(|&n| Value::Object(Some(n))).collect()));
        (root, comp, nodes)
    }

    fn find(&mut self, root: ObjRef, prefilled: Vec<Value>, name: &str) -> Result<Value, VmError> {
        let n = self.name(name);
        let f = self.find;
        Ok(self.vm.call(f, Some(root), vec![Value::array(prefilled), n])?.outs[0].clone())
    }

    /// A blend node of `class` with two children (weights 0.5 / 0.5).
    fn blend_node(&mut self, class: ClassId, name: &str) -> ObjRef {
        let n = self.make(class, name);
        let kids = (0..2).map(|_| Value::structure(self.child, vec![Value::Object(None), Value::Float(0.5)])).collect();
        self.set(n, "Children", Value::array(kids));
        n
    }

    fn weights(&self, n: ObjRef) -> Vec<f32> {
        self.get(n, "Children")
            .elements()
            .unwrap()
            .iter()
            .map(|c| match &c.as_struct().unwrap().fields[1] {
                Value::Float(w) => *w,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    fn float(&self, n: ObjRef, name: &str) -> f32 {
        match self.get(n, name) {
            Value::Float(f) => f,
            other => panic!("{other:?}"),
        }
    }

    fn blend(&mut self, n: ObjRef, target: f32, time: f32) -> Result<(), VmError> {
        let f = self.blend_fn;
        self.vm.call(f, Some(n), vec![Value::Float(target), Value::Float(time)]).map(|_| ())
    }
}

fn not_read(e: VmError) -> String {
    match e {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("expected NotYet, got {other:?}"),
    }
}

/// 2.A tests 1 to 3: the tick list's matches in list order; no match leaves `Nodes` unchanged; a pre-filled `Nodes`
/// gets the matches appended.
#[test]
fn find_all_anim_nodes_reads_the_live_tick_list() {
    let mut x = fx();
    let (root, _, nodes) = x.tree(&["X", "Y", "X"]);
    let got = x.find(root, vec![], "X").unwrap();
    assert_eq!(got, Value::array(vec![Value::Object(Some(nodes[1])), Value::Object(Some(nodes[3]))]));
    x.name("Z");
    let before = x.marks();
    assert_eq!(x.find(root, vec![], "Z").unwrap(), Value::array(vec![]), "unchanged");
    assert_eq!(x.marks(), before);
    let pre = vec![Value::Object(Some(root))];
    let got = x.find(root, pre, "Y").unwrap();
    assert_eq!(got, Value::array(vec![Value::Object(Some(root)), Value::Object(Some(nodes[2]))]), "appended");
}

/// 2.A test 4 + gaps section 1: an empty tick list, another tree, or no `SkelComponent` falls back to pre-order DFS
/// `GetNodes` traversal; a lazy component still refuses with `FIND_NOT_LOADED`.
#[test]
fn find_all_anim_nodes_without_a_live_list_uses_fallback_and_keeps_lazy_guard() {
    let mut x = fx();
    let (root, comp, _) = x.tree(&["X"]);
    let target = x.name("X");
    x.set(root, "NodeName", target);
    let f = x.find;
    let args = |x: &mut Fx| vec![Value::array(vec![]), x.name("X")];
    x.set(comp, "AnimTickArray", Value::array(vec![]));
    assert_eq!(x.find(root, vec![], "X").unwrap(), Value::array(vec![Value::Object(Some(root))]), "empty tick array");
    let (root, comp, _) = x.tree(&["X"]);
    let target = x.name("X");
    x.set(root, "NodeName", target);
    let other = x.make(x.node, "OtherRoot");
    x.set(comp, "Animations", Value::Object(Some(other)));
    assert_eq!(x.find(root, vec![], "X").unwrap(), Value::array(vec![Value::Object(Some(root))]), "another tree");
    x.set(root, "SkelComponent", Value::Object(None));
    assert_eq!(x.find(root, vec![], "X").unwrap(), Value::array(vec![Value::Object(Some(root))]), "no component");
    let class = x.component;
    let lazy = x.vm.space.alloc_stand_in(class, "LazyMesh", Origin::Default { class }).unwrap();
    x.set(root, "SkelComponent", Value::Object(Some(lazy)));
    let a = args(&mut x);
    assert_eq!(not_read(x.refusal(f, root, a)), FIND_NOT_LOADED, "lazy");
}

/// 2.B tests 1, 2 and 5: the immediate blend's five writes (0.25 gives 0.75 / 0.25), the clamp, and the feather step.
#[test]
fn set_blend_target_immediate_clamp_and_feather() {
    let mut x = fx();
    let n = x.blend_node(x.blend, "Blend_0");
    x.blend(n, 0.25, 0.0).unwrap();
    assert_eq!((x.float(n, "Child2WeightTarget"), x.float(n, "Child2Weight"), x.float(n, "BlendTimeToGo")), (0.25, 0.25, 0.0));
    assert_eq!(x.weights(n), [0.75, 0.25]);
    x.blend(n, 2.0, 0.0).unwrap();
    assert_eq!((x.float(n, "Child2WeightTarget"), x.weights(n)), (1.0, vec![0.0, 1.0]), "clamped");
    // Maya's shape: a feather blend with (1.0, 0.0).
    let f = x.blend_node(x.feather, "UBMoveBlend");
    x.blend(f, 1.0, 0.0).unwrap();
    assert_eq!((x.float(f, "Child2WeightTarget"), x.float(f, "Child2Weight"), x.float(f, "BlendTimeToGo")), (1.0, 1.0, 0.0));
    assert_eq!(x.weights(f), [1.0, 1.0], "the feather step sets child 0 to 1 last");
    let f = x.blend_node(x.feather, "UBMoveBlend_1");
    x.blend(f, 0.25, 0.0).unwrap();
    assert_eq!(x.weights(f), [1.0, 0.25]);
}

/// 2.B tests 3 and 4 + gaps section 2: a timed blend writes the target and `BlendTimeToGo` only; with
/// `bSkipBlendWhenNotRendered` set and `SkelComponent == None` it is a script error; an unloaded `SkelComponent` is
/// `NOT_RENDERED_COMPONENT`; a resident component with `bRecentlyRendered == false` snaps immediately (`GIsEditor ==
/// false`, `BlendTimeToGo == 0.0`); with `bRecentlyRendered == true` it stays timed.
#[test]
fn set_blend_target_timed_and_the_not_rendered_test() {
    let mut x = fx();
    let n = x.blend_node(x.blend, "Blend_1");
    x.blend(n, 0.5, 0.3).unwrap();
    assert_eq!((x.float(n, "Child2WeightTarget"), x.float(n, "BlendTimeToGo"), x.float(n, "Child2Weight")), (0.5, 0.3, 0.0));
    assert_eq!(x.weights(n), [0.5, 0.5], "children untouched");

    let n = x.blend_node(x.blend, "Blend_2");
    x.set(n, "bSkipBlendWhenNotRendered", Value::Bool(true));
    let f = x.blend_fn;
    match x.refusal(f, n, vec![Value::Float(0.5), Value::Float(0.3)]) {
        VmError::Script { message, .. } => assert!(message.contains("non-null SkelComponent"), "{message}"),
        other => panic!("expected Script error for null SkelComponent, got {other:?}"),
    }
    let class = x.component;
    let lazy = x.vm.space.alloc_stand_in(class, "LazyMesh", Origin::Default { class }).unwrap();
    x.set(n, "SkelComponent", Value::Object(Some(lazy)));
    assert_eq!(not_read(x.refusal(f, n, vec![Value::Float(0.5), Value::Float(0.3)])), NOT_RENDERED_COMPONENT);

    let comp = x.make(x.component, "Mesh_1");
    x.set(n, "SkelComponent", Value::Object(Some(comp)));
    // bRecentlyRendered == false with GIsEditor == false snaps immediately and forces BlendTimeToGo = 0.0.
    x.blend(n, 0.25, 0.3).unwrap();
    assert_eq!((x.float(n, "Child2WeightTarget"), x.float(n, "Child2Weight"), x.float(n, "BlendTimeToGo")), (0.25, 0.25, 0.0));
    assert_eq!(x.weights(n), [0.75, 0.25]);
    // Even with negative BlendTime, not-rendered skip forces BlendTimeToGo = 0.0.
    x.blend(n, 0.8, -0.5).unwrap();
    assert_eq!((x.float(n, "Child2Weight"), x.float(n, "BlendTimeToGo")), (0.8, 0.0));

    x.set(comp, "bRecentlyRendered", Value::Bool(true));
    x.blend(n, 0.4, 0.3).unwrap();
    assert_eq!((x.float(n, "Child2WeightTarget"), x.float(n, "BlendTimeToGo"), x.float(n, "Child2Weight")), (0.4, 0.3, 0.8));
    // Immediate blend with bRecentlyRendered == true preserves negative BlendTime.
    x.blend(n, 0.75, -0.25).unwrap();
    assert_eq!((x.float(n, "Child2Weight"), x.float(n, "BlendTimeToGo")), (0.75, -0.25));
    assert_eq!(x.weights(n), [0.25, 0.75]);
}

/// 2.B tests 6 and 7 + gaps section 2: one child on the immediate path is `VmError::Script`; `AnimNodeBlendPerBone`
/// runs the additive body (`Children[0].Weight = 1.0`); an unknown external subclass outside the 9 cooked classes
/// keeps the defensive `unread_body` `NotRead`.
#[test]
fn set_blend_target_one_child_and_an_unread_subclass() {
    let mut x = fx();
    let n = x.make(x.blend, "OneChild");
    let one = Value::array(vec![Value::structure(x.child, vec![Value::Object(None), Value::Float(1.0)])]);
    x.set(n, "Children", one);
    let f = x.blend_fn;
    match x.refusal(f, n, vec![Value::Float(0.5), Value::Float(0.0)]) {
        VmError::Script { message, .. } => assert!(message.contains("two children"), "{message}"),
        other => panic!("{other:?}"),
    }
    let p = x.blend_node(x.per_bone, "PerBone");
    x.blend(p, 0.3, 0.0).unwrap();
    assert_eq!(x.weights(p), [1.0, 0.3], "AnimNodeBlendPerBone forces child 0 to 1.0");
    let ext = x.vm.space.classes.define("Toy.ExternalBlend", Some(x.blend), vec![]).unwrap();
    let e = x.blend_node(ext, "External");
    assert_eq!(not_read(x.refusal(f, e, vec![Value::Float(0.5), Value::Float(0.0)])), unread_body("Toy.ExternalBlend"));
}

/// 2.C defensive fallback: an unknown external subclass outside the 20 cooked `AnimNodeBlendList` classes keeps
/// `SET_ACTIVE_CHILD` `NotRead`, nothing written.
#[test]
fn set_active_child_unknown_subclass_is_not_read() {
    let mut x = fx();
    let ext = x.vm.space.classes.define("Toy.ExternalBlendList", Some(x.list), vec![]).unwrap();
    let n = x.make(ext, "ExtList");
    let f = x.active_child;
    assert_eq!(not_read(x.refusal(f, n, vec![Value::Int(1), Value::Float(0.0)])), SET_ACTIVE_CHILD);
}

/// Review of #739, item 1: a plain `AnimNodeBlend` on the timed path with a malformed `Children` (an element that is
/// not the child struct, or a child struct whose `Weight` is no float) is `VmError::Script`, nothing written.
#[test]
fn a_malformed_children_is_a_script_error_on_every_path() {
    let mut x = fx();
    let n = x.blend_node(x.blend, "Malformed");
    let class = x.vm.space.heap.get(n).unwrap().class;
    let p = x.vm.space.prop(class, "Children").unwrap();
    *x.vm.space.slot_mut(n, PropAddr::scalar(p)).unwrap() = Value::array(vec![Value::Int(1), Value::Int(2)]);
    let f = x.blend_fn;
    for (target, time) in [(0.5, 0.3), (0.5, 0.0)] {
        match x.refusal(f, n, vec![Value::Float(target), Value::Float(time)]) {
            VmError::Script { message, .. } => assert!(message.contains("Children[0]"), "{message}"),
            other => panic!("{other:?}"),
        }
    }
    let bad_weight = Value::structure(x.child, vec![Value::Object(None), Value::Int(1)]);
    *x.vm.space.slot_mut(n, PropAddr::scalar(p)).unwrap() = Value::array(vec![bad_weight.clone(), bad_weight]);
    match x.refusal(f, n, vec![Value::Float(0.5), Value::Float(0.3)]) {
        VmError::Script { message, .. } => assert!(message.contains("float Weight"), "{message}"),
        other => panic!("{other:?}"),
    }
}

/// Review of #739, item 2: a NaN or infinite `BlendTime` or `BlendTarget` is `VmError::Script` (the port's choice,
/// UNVERIFIED), nothing written.
#[test]
fn a_non_finite_argument_is_refused() {
    let mut x = fx();
    let n = x.blend_node(x.blend, "Finite");
    let f = x.blend_fn;
    for (target, time) in [(0.5, f32::NAN), (f32::NAN, 0.0), (0.5, f32::INFINITY), (f32::NEG_INFINITY, 0.0)] {
        match x.refusal(f, n, vec![Value::Float(target), Value::Float(time)]) {
            VmError::Script { message, .. } => assert!(message.contains("not finite"), "{message}"),
            other => panic!("{other:?}"),
        }
    }
}

/// Review of #739, item 3: a `Nodes` out argument holding no array is a data error, not an empty list.
#[test]
fn a_nodes_argument_that_is_no_array_is_a_script_error() {
    let mut x = fx();
    let (root, _, _) = x.tree(&["X"]);
    let name = x.name("X");
    let f = x.find;
    let before = x.marks();
    match x.vm.call(f, Some(root), vec![Value::Int(3), name]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("Nodes holds"), "{message}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(x.marks(), before);
}

/// Lane IMPL-AIMOFFSET-REBUILD: `WillowAnimNodeFeatherBlend` declares its own `SetBlendTarget`, under its own key; it
/// reaches the same rule, feather step included (Maya's `UBMoveBlend` call, `(1.0, 0.0)`).
#[test]
fn the_feather_blend_s_own_key_reaches_the_rule() {
    let mut x = fx();
    let a = decl(&mut x.vm, "BlendTarget", PropKind::Float).with_flags(PropertyDecl::PARAM);
    let b = decl(&mut x.vm, "BlendTime", PropKind::Float).with_flags(PropertyDecl::PARAM);
    let feather = x.feather;
    let f = native(&mut x.vm, "WillowGame.WillowAnimNodeFeatherBlend.SetBlendTarget", FEATHER_SET_BLEND_TARGET, feather, vec![a, b]);
    register(&mut x.vm).unwrap();
    assert!(x.vm.has_native(FEATHER_SET_BLEND_TARGET));
    let n = x.blend_node(feather, "UBMoveBlend");
    x.vm.call(f, Some(n), vec![Value::Float(0.25), Value::Float(0.0)]).unwrap();
    assert_eq!((x.float(n, "Child2WeightTarget"), x.float(n, "Child2Weight")), (0.25, 0.25));
    assert_eq!(x.weights(n), [1.0, 0.25], "the feather step");
}

/// Section 5.1 (`NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md` section 1): `FindAllAnimNodes` fallback traverses nested
/// `AnimNodeBlendBase` children in pre-order depth-first order with shared-DAG deduplication, cycle termination,
/// `OutNodes` preservation, empty-tick / mismatched-tree triggers, and unloaded child `FIND_NOT_LOADED` before any
/// write.
#[test]
fn find_all_anim_nodes_dfs_fallback_dag_cycle_and_unloaded_child() {
    let mut x = fx();
    let base = x.vm.space.classes.by_path(BLEND_BASE_CLASS).unwrap();
    let root = x.make(base, "Root");
    let left = x.make(base, "Left");
    let right = x.make(base, "Right");
    let shared = x.make(x.node, "SharedLeaf");
    let tail = x.make(x.node, "TailLeaf");
    for n in [root, left, shared, tail] {
        let hit = x.name("Hit");
        x.set(n, "NodeName", hit);
    }
    let miss = x.name("Other");
    x.set(right, "NodeName", miss);

    let child_entry = |x: &Fx, a: Option<ObjRef>| Value::structure(x.child, vec![Value::Object(a), Value::Float(0.5)]);
    // root -> [left, right]; left -> [shared, root (cycle!)]; right -> [shared (DAG), tail]
    let e_left = child_entry(&x, Some(left));
    let e_right = child_entry(&x, Some(right));
    let e_shared = child_entry(&x, Some(shared));
    let e_root = child_entry(&x, Some(root));
    let e_tail = child_entry(&x, Some(tail));
    x.set(root, "Children", Value::array(vec![e_left, e_right]));
    x.set(left, "Children", Value::array(vec![e_shared.clone(), e_root]));
    x.set(right, "Children", Value::array(vec![e_shared, e_tail]));

    let pre = vec![Value::Object(Some(right))];
    let expected = Value::array(vec![
        Value::Object(Some(right)),
        Value::Object(Some(root)),
        Value::Object(Some(left)),
        Value::Object(Some(shared)),
        Value::Object(Some(tail)),
    ]);
    // 1. SkelComponent == None
    assert_eq!(x.find(root, pre.clone(), "Hit").unwrap(), expected, "SkelComponent == None DFS");
    // 2. Empty AnimTickArray
    let comp = x.make(x.component, "Mesh");
    x.set(root, "SkelComponent", Value::Object(Some(comp)));
    x.set(comp, "Animations", Value::Object(Some(root)));
    assert_eq!(x.find(root, pre.clone(), "Hit").unwrap(), expected, "empty AnimTickArray DFS");
    // 3. Animations != receiver (even with non-empty AnimTickArray)
    x.set(comp, "AnimTickArray", Value::array(vec![Value::Object(Some(tail))]));
    x.set(comp, "Animations", Value::Object(Some(right)));
    assert_eq!(x.find(root, pre.clone(), "Hit").unwrap(), expected, "Animations != receiver DFS");
    // 4. Unloaded child node along fallback refuses FIND_NOT_LOADED before mutating OutNodes.
    let node_cls = x.node;
    let lazy = x.vm.space.alloc_stand_in(node_cls, "LazyChild", Origin::Default { class: node_cls }).unwrap();
    let e_lazy = child_entry(&x, Some(lazy));
    x.set(right, "Children", Value::array(vec![e_lazy]));
    let f = x.find;
    let hit = x.name("Hit");
    assert_eq!(not_read(x.refusal(f, root, vec![Value::array(pre), hit])), FIND_NOT_LOADED);
}

/// Section 5.2 (`NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md` section 2): all 9 `AnimNodeBlend` classes across all 3
/// native bodies (base, additive/per-bone on both timed and immediate paths, conditional-additive
/// `WillowAnimNode_Simple`), negative `BlendTime`, and all 6 script-declared registration keys.
#[test]
fn set_blend_target_all_nine_classes_six_keys_and_negative_time() {
    let mut x = fx();
    let crossfader = x.vm.space.classes.define("Engine.AnimNodeCrossfader", Some(x.blend), vec![]).unwrap();
    let custom = x.vm.space.classes.define("Engine.AnimNodePlayCustomAnim", Some(x.blend), vec![]).unwrap();
    let cond = x.vm.space.classes.define("WillowGame.WillowAnimNode_Condition", Some(x.blend), vec![]).unwrap();
    let additive = x.vm.space.classes.define("Engine.AnimNodeAdditiveBlending", Some(x.blend), vec![]).unwrap();
    let add_cam = x.vm.space.classes.define("WillowGame.WillowAnimNode_AddCameraBone", Some(x.blend), vec![]).unwrap();
    let b_add = decl(&mut x.vm, "bAdditive", PropKind::Bool);
    let simple = x.vm.space.classes.define("WillowGame.WillowAnimNode_Simple", Some(x.blend), vec![b_add]).unwrap();

    // Base 4 classes: immediate preserves negative BlendTime; timed leaves Children untouched.
    for (cls, name) in [(x.blend, "Base"), (crossfader, "Cross"), (custom, "Custom"), (cond, "Cond")] {
        let n = x.blend_node(cls, name);
        x.blend(n, 0.4, 0.2).unwrap();
        assert_eq!((x.float(n, "Child2WeightTarget"), x.float(n, "BlendTimeToGo")), (0.4, 0.2), "{name} timed");
        assert_eq!(x.weights(n), [0.5, 0.5], "{name} timed leaves children");
        x.blend(n, 0.3, -0.5).unwrap();
        assert_eq!((x.float(n, "Child2Weight"), x.float(n, "BlendTimeToGo")), (0.3, -0.5), "{name} negative time");
        assert_eq!(x.weights(n), [0.7, 0.3], "{name} immediate weights");
    }

    // Additive/per-bone 4 classes: forces Children[0].Weight = 1.0 on BOTH timed and immediate paths.
    for (cls, name) in [(additive, "Add"), (x.per_bone, "PerBone"), (x.feather, "Feather"), (add_cam, "AddCam")] {
        let n = x.blend_node(cls, name);
        x.blend(n, 0.4, 0.2).unwrap();
        assert_eq!(x.float(n, "BlendTimeToGo"), 0.2, "{name} timed");
        assert_eq!(x.weights(n), [1.0, 0.5], "{name} timed forces child 0 to 1.0");
        x.blend(n, 0.25, 0.0).unwrap();
        assert_eq!(x.weights(n), [1.0, 0.25], "{name} immediate forces child 0 to 1.0");
    }

    // WillowAnimNode_Simple: conditional on bAdditive.
    let s_off = x.blend_node(simple, "SimpleBase");
    x.blend(s_off, 0.25, 0.0).unwrap();
    assert_eq!(x.weights(s_off), [0.75, 0.25], "Simple with bAdditive=false behaves as base");
    let s_on = x.blend_node(simple, "SimpleAdd");
    x.set(s_on, "bAdditive", Value::Bool(true));
    x.blend(s_on, 0.25, 0.2).unwrap();
    assert_eq!(x.weights(s_on), [1.0, 0.5], "Simple with bAdditive=true forces child 0 on timed");
    x.blend(s_on, 0.25, 0.0).unwrap();
    assert_eq!(x.weights(s_on), [1.0, 0.25], "Simple with bAdditive=true forces child 0 on immediate");

    // All 6 script-declared SetBlendTarget keys dispatch to the handler.
    for (cls, path, key) in [
        (x.blend, "Engine.AnimNodeBlend.SetBlendTarget", SET_BLEND_TARGET),
        (additive, "Engine.AnimNodeAdditiveBlending.SetBlendTarget", ADDITIVE_SET_BLEND_TARGET),
        (x.per_bone, "Engine.AnimNodeBlendPerBone.SetBlendTarget", PER_BONE_SET_BLEND_TARGET),
        (x.feather, "WillowGame.WillowAnimNodeFeatherBlend.SetBlendTarget", FEATHER_SET_BLEND_TARGET),
        (add_cam, "WillowGame.WillowAnimNode_AddCameraBone.SetBlendTarget", ADD_CAMERA_BONE_SET_BLEND_TARGET),
        (simple, "WillowGame.WillowAnimNode_Simple.SetBlendTarget", SIMPLE_SET_BLEND_TARGET),
    ] {
        assert!(x.vm.has_native(key), "key {key} registered");
        let a = decl(&mut x.vm, "BlendTarget", PropKind::Float).with_flags(PropertyDecl::PARAM);
        let b = decl(&mut x.vm, "BlendTime", PropKind::Float).with_flags(PropertyDecl::PARAM);
        let fid = if key == SET_BLEND_TARGET {
            x.blend_fn
        } else {
            native(&mut x.vm, path, key, cls, vec![a, b])
        };
        let n = x.blend_node(cls, "KeyTarget");
        x.vm.call(fid, Some(n), vec![Value::Float(0.6), Value::Float(0.0)]).unwrap();
        assert_eq!(x.float(n, "Child2WeightTarget"), 0.6, "dispatched {key}");
    }
}

/// Helper fixture with full `AnimNodeBlendList` + `AnimNodeSequence` + `AnimSequence` + `Actor` declarations for
/// section 5.3 tests.
struct ListFx {
    vm: Vm,
    active_child: FuncId,
    component: ClassId,
    actor: ClassId,
    willow_list: ClassId,
    willow_seq: ClassId,
    anim_seq: ClassId,
    child: StructId,
    scene: StructId,
}

fn list_fx() -> ListFx {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let o = PropKind::Object { class: object };
    let scene_fields = vec![decl(&mut vm, "Dummy", PropKind::Int)];
    let scene = vm.space.classes.define_struct("Engine.ActorComponent.Pointer", None, scene_fields).unwrap();
    let actor_props = vec![
        decl(&mut vm, "bStatic", PropKind::Bool),
        decl(&mut vm, "bTickIsDisabled", PropKind::Bool),
        decl(&mut vm, "bDeleteMe", PropKind::Bool),
        decl(&mut vm, "PlayedSeq", o.clone()),
    ];
    let actor = vm.space.classes.define("Engine.Actor", Some(object), actor_props).unwrap();
    let comp_props = vec![
        decl(&mut vm, "Owner", o.clone()),
        decl(&mut vm, "Scene", PropKind::Struct(scene)),
        decl(&mut vm, "bNeedsReattach", PropKind::Bool),
        decl(&mut vm, "bForceRefpose", PropKind::Int),
        decl(&mut vm, "bRecentlyRendered", PropKind::Bool),
    ];
    let component = vm.space.classes.define("Engine.SkeletalMeshComponent", Some(object), comp_props).unwrap();
    let node_props = vec![
        decl(&mut vm, "SkelComponent", o.clone()),
        decl(&mut vm, "NodeName", PropKind::Name),
        decl(&mut vm, "bJustBecameRelevant", PropKind::Bool),
        decl(&mut vm, "CachedBoneAtoms", PropKind::Array(Box::new(PropKind::Int))),
        decl(&mut vm, "CachedCurveKeys", PropKind::Array(Box::new(PropKind::Int))),
        decl(&mut vm, "CachedNumDesiredBones", PropKind::Byte { enum_: None }),
    ];
    let node = vm.space.classes.define("Engine.AnimNode", Some(object), node_props).unwrap();
    let child_fields = vec![decl(&mut vm, "Anim", o.clone()), decl(&mut vm, "Weight", PropKind::Float)];
    let child = vm.space.classes.define_struct("Engine.AnimNodeBlendBase.AnimBlendChild", None, child_fields).unwrap();
    let base_props = vec![decl(&mut vm, "Children", PropKind::Array(Box::new(PropKind::Struct(child))))];
    let base = vm.space.classes.define("Engine.AnimNodeBlendBase", Some(node), base_props).unwrap();
    let list_props = vec![
        decl(&mut vm, "TargetWeight", PropKind::Array(Box::new(PropKind::Float))),
        decl(&mut vm, "BlendTimeToGo", PropKind::Float),
        decl(&mut vm, "ActiveChildIndex", PropKind::Int),
        decl(&mut vm, "bPlayActiveChild", PropKind::Bool),
        decl(&mut vm, "bForceChildFullWeightWhenBecomingRelevant", PropKind::Bool),
        decl(&mut vm, "bSkipBlendWhenNotRendered", PropKind::Bool),
    ];
    let list = vm.space.classes.define("Engine.AnimNodeBlendList", Some(base), list_props).unwrap();
    let willow_list = vm.space.classes.define("WillowGame.WillowAnimNodeBlendList", Some(list), vec![]).unwrap();
    let seq_props = vec![
        decl(&mut vm, "Rate", PropKind::Float),
        decl(&mut vm, "bPlaying", PropKind::Bool),
        decl(&mut vm, "bLooping", PropKind::Bool),
        decl(&mut vm, "CurrentTime", PropKind::Float),
        decl(&mut vm, "PreviousTime", PropKind::Float),
        decl(&mut vm, "AnimSeq", o.clone()),
        decl(&mut vm, "bForceRefposeWhenNotPlaying", PropKind::Bool),
        decl(&mut vm, "bCauseActorAnimPlay", PropKind::Bool),
        decl(&mut vm, "CameraAnim", o.clone()),
    ];
    let seq = vm.space.classes.define("Engine.AnimNodeSequence", Some(node), seq_props).unwrap();
    let willow_seq = vm.space.classes.define("WillowGame.WillowAnimNodeSequence", Some(seq), vec![]).unwrap();
    let anim_seq_props = vec![decl(&mut vm, "SequenceLength", PropKind::Float)];
    let anim_seq = vm.space.classes.define("Engine.AnimSequence", Some(object), anim_seq_props).unwrap();
    let a = decl(&mut vm, "ChildIndex", PropKind::Int).with_flags(PropertyDecl::PARAM);
    let b = decl(&mut vm, "BlendTime", PropKind::Float).with_flags(PropertyDecl::PARAM);
    let active_child = native(&mut vm, "Engine.AnimNodeBlendList.SetActiveChild", SET_ACTIVE_CHILD_KEY, list, vec![a, b]);
    register(&mut vm).unwrap();
    ListFx { vm, active_child, component, actor, willow_list, willow_seq, anim_seq, child, scene }
}

impl ListFx {
    fn make(&mut self, class: ClassId, name: &str) -> ObjRef {
        self.vm.space.alloc(class, name, None, Origin::Runtime).unwrap()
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

    fn list_node(&mut self, entries: &[(Option<ObjRef>, f32)]) -> ObjRef {
        let n = self.make(self.willow_list, "BlendList");
        let kids: Vec<Value> =
            entries.iter().map(|&(a, w)| Value::structure(self.child, vec![Value::Object(a), Value::Float(w)])).collect();
        let tw: Vec<Value> = entries.iter().map(|_| Value::Float(0.0)).collect();
        self.set(n, "Children", Value::array(kids));
        self.set(n, "TargetWeight", Value::array(tw));
        n
    }

    fn weights(&self, n: ObjRef) -> Vec<f32> {
        self.get(n, "Children")
            .elements()
            .unwrap()
            .iter()
            .map(|c| match c.as_struct().unwrap().fields[1] {
                Value::Float(w) => w,
                _ => panic!("not float"),
            })
            .collect()
    }

    fn target_weights(&self, n: ObjRef) -> Vec<f32> {
        self.get(n, "TargetWeight")
            .elements()
            .unwrap()
            .iter()
            .map(|v| match *v {
                Value::Float(w) => w,
                _ => panic!("not float"),
            })
            .collect()
    }

    fn call(&mut self, n: ObjRef, idx: i32, time: f32) -> Result<(), VmError> {
        let f = self.active_child;
        self.vm.call(f, Some(n), vec![Value::Int(idx), Value::Float(time)]).map(|_| ())
    }
}

/// Section 5.3 part 1 (`NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md` section 3): clamping out-of-range `ChildIndex`,
/// timed `(1 - w) * BlendTime` with same-anim vs different-anim weight selection, becoming-relevant and not-rendered
/// skips (including `SkelComponent == None` NOT skipping!), `BlendTime == 0.0` vs `< 0.0`, and empty `Children`.
#[test]
fn set_active_child_clamping_timed_skips_and_negative_time() {
    let mut x = list_fx();
    let s0 = x.make(x.willow_seq, "Seq0");
    let s1 = x.make(x.willow_seq, "Seq1");

    // 1. Out-of-range ChildIndex (-1 and >= len) clamps to 0; BlendTime == 0.0 snaps weights.
    let n = x.list_node(&[(Some(s0), 0.2), (Some(s1), 0.8)]);
    x.call(n, -1, 0.0).unwrap();
    assert_eq!(x.get(n, "ActiveChildIndex"), Value::Int(0));
    assert_eq!(x.target_weights(n), vec![1.0, 0.0]);
    assert_eq!(x.weights(n), vec![1.0, 0.0]);
    x.call(n, 99, 0.0).unwrap();
    assert_eq!(x.get(n, "ActiveChildIndex"), Value::Int(0));

    // 2. Timed blend: different anim uses Children[ChildIndex].Weight; same anim uses Children[ActiveChildIndex].Weight.
    let n = x.list_node(&[(Some(s0), 0.25), (Some(s1), 0.4), (Some(s0), 0.1)]);
    x.set(n, "ActiveChildIndex", Value::Int(0));
    x.call(n, 1, 2.0).unwrap();
    assert_eq!(x.get(n, "BlendTimeToGo"), Value::Float((1.0 - 0.4) * 2.0));
    assert_eq!(x.get(n, "ActiveChildIndex"), Value::Int(1));
    assert_eq!(x.target_weights(n), vec![0.0, 1.0, 0.0]);
    assert_eq!(x.weights(n), vec![0.25, 0.4, 0.1], "timed blend does not snap weights");

    // ActiveChildIndex = 0 (s0, w=0.25) -> ChildIndex = 2 (same s0, w=0.1) => uses active's weight 0.25!
    x.set(n, "ActiveChildIndex", Value::Int(0));
    x.call(n, 2, 2.0).unwrap();
    assert_eq!(x.get(n, "BlendTimeToGo"), Value::Float((1.0 - 0.25) * 2.0));

    // 3. Becoming-relevant skip snaps weights and sets BlendTimeToGo = 0.0.
    let n = x.list_node(&[(Some(s0), 0.2), (Some(s1), 0.3)]);
    x.set(n, "bForceChildFullWeightWhenBecomingRelevant", Value::Bool(true));
    x.set(n, "bJustBecameRelevant", Value::Bool(true));
    x.call(n, 1, 1.0).unwrap();
    assert_eq!(x.get(n, "BlendTimeToGo"), Value::Float(0.0));
    assert_eq!(x.weights(n), vec![0.0, 1.0]);

    // 4. Not-rendered skip: SkelComponent == None does NOT skip! Resident !bRecentlyRendered DOES skip.
    let n = x.list_node(&[(Some(s0), 0.2), (Some(s1), 0.25)]);
    x.set(n, "bSkipBlendWhenNotRendered", Value::Bool(true));
    x.call(n, 1, 2.0).unwrap();
    assert_eq!(x.get(n, "BlendTimeToGo"), Value::Float(1.5), "None SkelComponent keeps timed blend");
    assert_eq!(x.weights(n), vec![0.2, 0.25]);
    let comp = x.make(x.component, "Mesh");
    x.set(n, "SkelComponent", Value::Object(Some(comp)));
    x.call(n, 1, 2.0).unwrap();
    assert_eq!(x.get(n, "BlendTimeToGo"), Value::Float(0.0), "!bRecentlyRendered forces immediate snap");
    assert_eq!(x.weights(n), vec![0.0, 1.0]);

    // 5. Negative BlendTime updates TargetWeight and writes negative BlendTimeToGo WITHOUT snapping Children.
    let n = x.list_node(&[(Some(s0), 0.6), (Some(s1), 0.4)]);
    x.call(n, 1, -0.5).unwrap();
    assert_eq!(x.get(n, "BlendTimeToGo"), Value::Float(-0.5));
    assert_eq!(x.target_weights(n), vec![0.0, 1.0]);
    assert_eq!(x.weights(n), vec![0.6, 0.4], "negative BlendTime does not snap weights");

    // 6. Empty Children: BlendTime > 0 or bPlayActiveChild is Script error; BlendTime <= 0 with !bPlayActiveChild succeeds.
    let empty = x.list_node(&[]);
    assert!(matches!(x.call(empty, 0, 0.5), Err(VmError::Script { .. })));
    x.call(empty, 0, 0.0).unwrap();
    assert_eq!((x.get(empty, "BlendTimeToGo"), x.get(empty, "ActiveChildIndex")), (Value::Float(0.0), Value::Int(0)));
}

/// Section 5.3 part 2 (`NATIVE_BLEND_SETTERS_AND_SKELMESH_GAPS.md` section 3.3): `bPlayActiveChild == true` calls
/// `AnimNodeSequence.ReplayAnim()` on sequence subclasses (`WillowAnimNodeSequence`), handling positive/negative
/// `Rate`, cache clearing (`CachedNumDesiredBones = Byte(0)`), `bForceRefposeWhenNotPlaying`, `Owner.OnAnimPlay`,
/// and `CameraAnim` `LayerAbsent`.
#[test]
fn set_active_child_play_active_child_replay_anim_refpose_callback_and_camera_anim() {
    let mut x = list_fx();
    let actor = x.make(x.actor, "PawnOwner");
    let seq_p = decl(&mut x.vm, "SeqNode", PropKind::Object { class: x.willow_seq }).with_flags(PropertyDecl::PARAM);
    let on_play = native(&mut x.vm, "Engine.Actor.OnAnimPlay", "Test.Actor.OnAnimPlay(object)", x.actor, vec![seq_p]);
    x.vm.declare_method(x.actor, "OnAnimPlay", None, on_play).unwrap();
    x.vm.register_native(
        "Test.Actor.OnAnimPlay(object)",
        Rc::new(|c| {
            let owner = c.this.unwrap();
            let seq = c.arg(0)?.clone();
            // Verify blend-list and sequence writes are ALREADY committed before OnAnimPlay runs.
            let seq_ref = match seq {
                Value::Object(Some(o)) => o,
                _ => panic!("expected seq"),
            };
            let cls = c.vm.space.heap.get(seq_ref)?.class;
            let p_playing = c.vm.space.prop(cls, "bPlaying").unwrap();
            assert_eq!(*c.vm.space.read(seq_ref, PropAddr::scalar(p_playing))?, Value::Bool(true));
            let o_cls = c.vm.space.heap.get(owner)?.class;
            let p_played = c.vm.space.prop(o_cls, "PlayedSeq").unwrap();
            c.vm.space.write(owner, PropAddr::scalar(p_played), seq)?;
            Ok(Value::None)
        }),
    )
    .unwrap();

    let comp = x.make(x.component, "Mesh");
    x.set(comp, "Owner", Value::Object(Some(actor)));
    x.set(comp, "Scene", Value::structure(x.scene, vec![Value::Int(0)]));
    x.set(comp, "bForceRefpose", Value::Int(1));

    let aseq = x.make(x.anim_seq, "RunSeq");
    x.set(aseq, "SequenceLength", Value::Float(2.5));

    // Positive Rate: resets to 0.0, clears caches, clears bForceRefpose + sets bNeedsReattach, fires OnAnimPlay.
    let seq = x.make(x.willow_seq, "PlaySeq");
    x.set(seq, "SkelComponent", Value::Object(Some(comp)));
    x.set(seq, "Rate", Value::Float(1.0));
    x.set(seq, "CurrentTime", Value::Float(1.2));
    x.set(seq, "PreviousTime", Value::Float(1.1));
    x.set(seq, "CachedBoneAtoms", Value::array(vec![Value::Int(7)]));
    x.set(seq, "CachedCurveKeys", Value::array(vec![Value::Int(8)]));
    x.set(seq, "CachedNumDesiredBones", Value::Byte(42));
    x.set(seq, "bForceRefposeWhenNotPlaying", Value::Bool(true));
    x.set(seq, "bCauseActorAnimPlay", Value::Bool(true));
    let n = x.list_node(&[(Some(seq), 1.0)]);
    x.set(n, "bPlayActiveChild", Value::Bool(true));
    x.call(n, 0, 0.0).unwrap();
    assert_eq!(x.get(seq, "CurrentTime"), Value::Float(0.0));
    assert_eq!(x.get(seq, "PreviousTime"), Value::Float(0.0));
    assert_eq!(x.get(seq, "bPlaying"), Value::Bool(true));
    assert_eq!(x.get(seq, "CachedBoneAtoms"), Value::array(vec![]));
    assert_eq!(x.get(seq, "CachedCurveKeys"), Value::array(vec![]));
    assert_eq!(x.get(seq, "CachedNumDesiredBones"), Value::Byte(0));
    assert_eq!(x.get(comp, "bForceRefpose"), Value::Int(0));
    assert_eq!(x.get(comp, "bNeedsReattach"), Value::Bool(true));
    assert_eq!(x.get(actor, "PlayedSeq"), Value::Object(Some(seq)));

    // Negative Rate with AnimSeq sets CurrentTime and PreviousTime to AnimSeq.SequenceLength.
    x.set(seq, "Rate", Value::Float(-1.0));
    x.set(seq, "AnimSeq", Value::Object(Some(aseq)));
    x.set(seq, "bCauseActorAnimPlay", Value::Bool(false));
    x.call(n, 0, 0.0).unwrap();
    assert_eq!(x.get(seq, "CurrentTime"), Value::Float(2.5));
    assert_eq!(x.get(seq, "PreviousTime"), Value::Float(2.5));

    // CameraAnim != None && !bLooping refuses with LayerAbsent("camera animation playback") before any write.
    let cam = x.make(x.anim_seq, "CamAnim");
    x.set(seq, "CameraAnim", Value::Object(Some(cam)));
    x.set(seq, "bLooping", Value::Bool(false));
    x.set(seq, "bPlaying", Value::Bool(false));
    let before = x.vm.space.heap.committed_writes();
    match x.call(n, 0, 0.0).unwrap_err() {
        VmError::NotYet(ny) => {
            assert_eq!((ny.missing, ny.what.as_ref(), ny.record), (Missing::LayerAbsent(CAMERA_ANIM_LAYER), CAMERA_ANIM, GAPS_RECORD));
        }
        other => panic!("expected LayerAbsent, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "CameraAnim refusal is write-free");

    // bForceRefposeWhenNotPlaying with SkelComponent == None is a Script error before any write.
    x.set(seq, "CameraAnim", Value::Object(None));
    x.set(seq, "SkelComponent", Value::Object(None));
    let before = x.vm.space.heap.committed_writes();
    assert!(matches!(x.call(n, 0, 0.0), Err(VmError::Script { .. })));
    assert_eq!(x.vm.space.heap.committed_writes(), before);

    // Pre-Sol audit (`1e1ab18a9`):
    // 1. Unloaded SkelComponent.Owner when bCauseActorAnimPlay == true refuses write-free (`NotRead`).
    let unloaded_owner = x
        .vm
        .space
        .alloc_stand_in(x.actor, "UnloadedOwner", Origin::Default { class: x.actor })
        .unwrap();
    x.set(comp, "Owner", Value::Object(Some(unloaded_owner)));
    x.set(seq, "SkelComponent", Value::Object(Some(comp)));
    x.set(seq, "bForceRefposeWhenNotPlaying", Value::Bool(false));
    x.set(seq, "bCauseActorAnimPlay", Value::Bool(true));
    x.set(seq, "bPlaying", Value::Bool(false));
    let before = x.vm.space.heap.committed_writes();
    match x.call(n, 0, 0.0).unwrap_err() {
        VmError::NotYet(ny) => assert_eq!((ny.missing, ny.what.as_ref()), (Missing::NotRead, FIND_NOT_LOADED)),
        other => panic!("expected NotRead on unloaded Owner, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "unloaded Owner refuses write-free");
    assert_eq!(x.get(seq, "bPlaying"), Value::Bool(false));

    // 2. Post-commit OnAnimPlay refusal carries `after_partial_writes` AFTER blend-list & sequence writes commit.
    let mut x2 = list_fx();
    let seq_p2 = decl(&mut x2.vm, "SeqNode", PropKind::Object { class: x2.willow_seq }).with_flags(PropertyDecl::PARAM);
    let fail_fn = native(
        &mut x2.vm,
        "Engine.Actor.OnAnimPlay",
        "Test.FailingActor.OnAnimPlay(object)",
        x2.actor,
        vec![seq_p2],
    );
    x2.vm.declare_method(x2.actor, "OnAnimPlay", None, fail_fn).unwrap();
    x2.vm.register_native(
        "Test.FailingActor.OnAnimPlay(object)",
        Rc::new(|_| Err(NotYet::not_read("body stop inside OnAnimPlay", GAPS_RECORD).into())),
    )
    .unwrap();
    let failing_actor = x2.make(x2.actor, "FailOwner");
    let comp2 = x2.make(x2.component, "Mesh2");
    x2.set(comp2, "Owner", Value::Object(Some(failing_actor)));
    let seq2 = x2.make(x2.willow_seq, "PlaySeq2");
    x2.set(seq2, "SkelComponent", Value::Object(Some(comp2)));
    x2.set(seq2, "Rate", Value::Float(1.0));
    x2.set(seq2, "bCauseActorAnimPlay", Value::Bool(true));
    let n2 = x2.list_node(&[(Some(seq2), 1.0)]);
    x2.set(n2, "bPlayActiveChild", Value::Bool(true));
    match x2.call(n2, 0, 0.0).unwrap_err() {
        VmError::NotYet(ny) => {
            assert_eq!(ny.missing, Missing::NotRead);
            assert!(ow_core::notyet::is_partial_writes(&ny.what), "expected partial-writes mark, got: {}", ny.what);
        }
        other => panic!("expected NotRead with partial-writes mark, got {other:?}"),
    }
    assert_eq!(x2.get(seq2, "bPlaying"), Value::Bool(true), "sequence writes committed before OnAnimPlay");
    assert!(x2.vm.native_shadows().is_empty(), "zero native shadows");
}

/// `ParityMode::Reference` leaves all eight blend-setter native keys unbound.
#[test]
fn reference_binds_none_of_the_eight_blend_setter_keys() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    ow_vm::api::NativePack::register(&crate::world::Pack, &mut vm).unwrap();
    for key in [
        FIND_ALL_ANIM_NODES,
        SET_BLEND_TARGET,
        ADDITIVE_SET_BLEND_TARGET,
        PER_BONE_SET_BLEND_TARGET,
        FEATHER_SET_BLEND_TARGET,
        ADD_CAMERA_BONE_SET_BLEND_TARGET,
        SIMPLE_SET_BLEND_TARGET,
        SET_ACTIVE_CHILD_KEY,
    ] {
        assert!(!vm.has_native(key), "Reference must not bind {key}");
    }
}

#[test]
fn read_as_rejects_static_array_property_write_free() {
    let mut x = list_fx();
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let mut bad_prop = decl(&mut x.vm, "ActiveChildIndex", PropKind::Int);
    bad_prop.array_dim = 2;
    let bad_cls = x
        .vm
        .space
        .classes
        .define("Test.StaticBlendList", Some(obj_cls), vec![bad_prop])
        .unwrap();
    let obj = x.make(bad_cls, "BadList");
    let before = x.vm.space.heap.committed_writes();
    match read_as(&x.vm, obj, "ActiveChildIndex", ACTIVE) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("array_dim"), "{message}"),
        other => panic!("expected VmError::Script for static-array ActiveChildIndex, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "static-array refusal must be write-free");
}

/// Wave 3 Class E hardening (#916): `SetActiveChild` rejects non-finite `BlendTime`, non-finite child `Weight`, and
/// overflowing `(1.0 - w) * time` write-free before writing `BlendTimeToGo`.
#[test]
fn set_active_child_rejects_non_finite_time_weight_and_overflow_write_free() {
    // 1. NaN / Inf BlendTime refuses write-free.
    let mut x = list_fx();
    let n = x.list_node(&[(None, 0.5), (None, 0.5)]);
    for bad_time in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let before = x.vm.space.heap.committed_writes();
        match x.call(n, 1, bad_time) {
            Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
            other => panic!("expected VmError::Script for bad_time={bad_time}, got {other:?}"),
        }
        assert_eq!(x.vm.space.heap.committed_writes(), before, "non-finite BlendTime must be write-free");
    }

    // 2. Non-finite child Weight refuses write-free.
    let s0 = x.make(x.willow_seq, "Seq0");
    let s1 = x.make(x.willow_seq, "Seq1");
    let n_nan_w = x.list_node(&[(Some(s0), 0.0), (Some(s1), f32::NAN)]);
    let before = x.vm.space.heap.committed_writes();
    match x.call(n_nan_w, 1, 0.5) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
        other => panic!("expected VmError::Script for NaN child Weight, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "NaN child Weight must be write-free");

    // 3. Overflowing `(1.0 - w) * time` refuses write-free.
    let n_ov = x.list_node(&[(Some(s0), 0.0), (Some(s1), -2.0)]);
    let before = x.vm.space.heap.committed_writes();
    match x.call(n_ov, 1, f32::MAX) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not finite"), "{message}"),
        other => panic!("expected VmError::Script for BlendTimeToGo overflow, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "BlendTimeToGo overflow must be write-free");
    assert_eq!(x.get(n_ov, "BlendTimeToGo"), Value::Float(0.0));
}

/// Pre-Sol audit fix: `FindAllAnimNodes` DFS fallback is iterative on a heap stack, so deep `AnimNodeBlendBase`
/// chains never overflow the call stack and preserve exact pre-order traversal.
#[test]
fn find_all_anim_nodes_dfs_handles_deep_chain_without_stack_overflow() {
    let mut x = fx();
    let base = x.vm.space.classes.by_path(BLEND_BASE_CLASS).unwrap();
    let hit = x.name("DeepHit");
    let miss = x.name("DeepSkip");
    let depth = 1_500usize;
    let mut chain = Vec::with_capacity(depth);
    for i in 0..depth {
        let n = x.make(base, &format!("DeepNode_{i}"));
        x.set(n, "NodeName", if i == 0 || i == depth - 1 { hit.clone() } else { miss.clone() });
        chain.push(n);
    }
    for i in 0..depth - 1 {
        let entry = Value::structure(x.child, vec![Value::Object(Some(chain[i + 1])), Value::Float(1.0)]);
        x.set(chain[i], "Children", Value::array(vec![entry]));
    }
    let got = x.find(chain[0], vec![], "DeepHit").unwrap();
    assert_eq!(
        got,
        Value::array(vec![Value::Object(Some(chain[0])), Value::Object(Some(chain[depth - 1]))]),
        "deep chain must visit root then tail in pre-order without overflowing the stack"
    );
}

/// Pre-Sol audit fix: in `SetActiveChild` -> `ReplayAnim`, steps 4-5 (`bForceRefposeWhenNotPlaying` /
/// `bCauseActorAnimPlay` requiring non-null `SkelComponent`) are validated BEFORE step 6 (`CameraAnim` `LayerAbsent`),
/// so a `VmError::Script` is never masked by a later unported layer refusal, and stays write-free.
#[test]
fn set_active_child_replay_validates_skel_component_before_camera_anim_layer_refusal() {
    let mut x = list_fx();
    let seq = x.make(x.willow_seq, "ReplayOrderSeq");
    let cam = x.make(x.actor, "FakeCamAnim");
    x.set(seq, "Rate", Value::Float(1.0));
    x.set(seq, "bLooping", Value::Bool(false));
    x.set(seq, "bForceRefposeWhenNotPlaying", Value::Bool(true));
    x.set(seq, "SkelComponent", Value::Object(None));
    x.set(seq, "CameraAnim", Value::Object(Some(cam)));
    let n = x.list_node(&[(Some(seq), 1.0)]);
    x.set(n, "bPlayActiveChild", Value::Bool(true));

    let before = x.vm.space.heap.committed_writes();
    match x.call(n, 0, 0.0) {
        Err(VmError::Script { message, .. }) => {
            assert!(message.contains("non-null SkelComponent"), "expected SkelComponent script error, got: {message}");
        }
        other => panic!("expected VmError::Script before CameraAnim LayerAbsent, got {other:?}"),
    }
    assert_eq!(x.vm.space.heap.committed_writes(), before, "preflight refusal must be write-free");
}

/// Direct and inherited skipped properties (`DefStore::is_skipped_or_inherited`) refuse write-free with
/// `NotYet { NotRead }` in `blend_setters::read_as` and `skeletal_mesh` row 9, and `SetActiveChild` checks
/// `AnimNodeSequence` ancestry before child residency (non-sequence unloaded child succeeds without loading).
#[test]
fn skipped_direct_and_inherited_props_and_sequence_ancestry_before_residency() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::Declarations;
    use ow_package::testkit::{Export, PackageBuilder};

    let mut d = Declarations::new(&["Bool", "Object"]);
    let object = d.cls("Object", 0);
    d.default_object(object, "Object");
    let anim_node = d.cls("AnimNode", object);
    d.prop("Bool", anim_node, "bSkipBlendWhenNotRendered", 0);
    d.default_object(anim_node, "AnimNode");
    let skel = d.cls("SkeletalMeshComponent", object);
    d.prop("Bool", skel, "bAttached", 0);
    d.prop("Object", skel, "SkeletalMesh", object);
    d.default_object(skel, "SkeletalMeshComponent");
    let engine = d.build();

    let mut p = PackageBuilder::new_empty();
    let pkg_engine = p.add_import("Core", "Package", 0, "Engine");
    let cls_node = p.add_import("Core", "Class", pkg_engine, "AnimNode");
    let cls_skel = p.add_import("Core", "Class", pkg_engine, "SkeletalMeshComponent");
    let none = p.none();

    let mut n_arch_body = 0i32.to_le_bytes().to_vec();
    n_arch_body.extend(p.tag("bSkipBlendWhenNotRendered", "IntProperty", &[0u8; 8]));
    n_arch_body.extend_from_slice(&none);
    let n_arch = p.add_export(cls_node, "Node_DirectSkip", n_arch_body);
    let mut n_child_body = 0i32.to_le_bytes().to_vec();
    n_child_body.extend_from_slice(&none);
    let mut n_child = Export::new(cls_node, "Node_InheritedSkip", n_child_body);
    n_child.archetype = n_arch;
    p.add_export_with(n_child);

    let mut s_arch_body = 0i32.to_le_bytes().to_vec();
    s_arch_body.extend(p.tag("bAttached", "IntProperty", &[0u8; 8]));
    s_arch_body.extend_from_slice(&none);
    let s_arch = p.add_export(cls_skel, "Skel_DirectSkip", s_arch_body);
    let mut s_child_body = 0i32.to_le_bytes().to_vec();
    s_child_body.extend_from_slice(&none);
    let mut s_child = Export::new(cls_skel, "Skel_InheritedSkip", s_child_body);
    s_child.archetype = s_arch;
    p.add_export_with(s_child);
    let gd = p.build();

    let dir = std::env::temp_dir().join(format!("ow-world-blend-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", engine.as_slice()), ("GD_SkipBlend.upk", gd.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut space = ObjectSpace::new();
    let load = |defs: &mut DefStore, space: &mut ObjectSpace, path: &str| {
        let h = defs.find(space, &ow_core::ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        defs.load(space, h).unwrap()
    };
    let node_direct = load(&mut defs, &mut space, "GD_SkipBlend.Node_DirectSkip");
    let node_inherited = load(&mut defs, &mut space, "GD_SkipBlend.Node_InheritedSkip");
    let skel_direct = load(&mut defs, &mut space, "GD_SkipBlend.Skel_DirectSkip");
    let skel_inherited = load(&mut defs, &mut space, "GD_SkipBlend.Skel_InheritedSkip");
    let vm = Vm::new(space, defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);

    for (label, obj) in [("direct", node_direct), ("inherited", node_inherited)] {
        let err = read_as(&vm, obj, "bSkipBlendWhenNotRendered", BLEND).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "blend_setters {label}: {err:?}"
        );
    }
    for (label, comp) in [("direct", skel_direct), ("inherited", skel_inherited)] {
        let err = crate::world::skeletal_mesh::check_skip_for_test(&vm, comp, "bAttached").unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead),
            "skeletal_mesh {label}: {err:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);

    // Ancestry before residency in SetActiveChild -> ReplayAnim: an unloaded non-AnimNodeSequence child
    // (Engine.AnimNodeBlendList) is skipped cleanly without triggering FIND_NOT_LOADED.
    let mut x = list_fx();
    let non_seq_unloaded = x
        .vm
        .space
        .alloc_stand_in(x.willow_list, "UnloadedNonSeq", Origin::Resource { package: 0, index: 999 })
        .unwrap();
    assert!(!resident(&x.vm, non_seq_unloaded).unwrap());
    let n = x.list_node(&[(Some(non_seq_unloaded), 1.0)]);
    x.set(n, "bPlayActiveChild", Value::Bool(true));
    x.call(n, 0, 0.0).unwrap();
}
