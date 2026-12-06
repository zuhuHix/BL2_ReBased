//! Tests of the spawn's component update (lane IMPL-SPAWN-COMPONENT-ATTACH, NATIVE_SPAWN_COMPONENT_ATTACH.md and the
//! hub's final rules on #605 r1; gap closure by lane IMPL-COMPONENT-ATTACH-GAPS,
//! NATIVE_COMPONENT_ATTACH_AND_HIT_REGION_CAP_GAPS.md section 2) on invented classes with the game's class and field
//! names, defined straight into the class table (AGENTS.md rule 9). Every value is invented. The spawn-level cases are
//! in `crate::world::tests`. AI-assisted (Claude Code, Antigravity).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::*;
use crate::actors::instancing::Plan as Instancing;

struct Fx {
    vm: Vm,
    actor: ClassId,
    flag_actor: ClassId,
    ai: ClassId,
    willow_ai: ClassId,
    child_ai_a: ClassId,
    child_ai_b: ClassId,
    grandchild_ai: ClassId,
    other_ai: ClassId,
    primitive: ClassId,
    bare: ClassId,
}

/// `Actor` with `Components` and `AllComponents` (and `FlagActor` subclass with `bStatic` and `bTickIsDisabled`);
/// `ActorComponent` with the six fields; the recognized AI base classes (`GearboxFramework.AIComponent`,
/// `WillowGame.WillowAIComponent`) plus invented `Test.*` descendants under them and a primitive component under
/// `ActorComponent`; and a component class that declares none of the fields. The scene layer is added unless `layer`
/// is false.
fn fx(layer: bool) -> Fx {
    let mut s = ObjectSpace::new();
    let object = s.classes.define("Core.Object", None, vec![]).unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let arrays = vec![
        d(&mut s, "Components", PropKind::Array(Box::new(obj.clone()))),
        d(&mut s, "AllComponents", PropKind::Array(Box::new(obj.clone()))),
        d(&mut s, "AIComponent", obj.clone()),
    ];
    let actor = s.classes.define("Engine.Actor", Some(object), arrays).unwrap();
    let actor_flags = vec![
        d(&mut s, "bStatic", PropKind::Bool),
        d(&mut s, "bTickIsDisabled", PropKind::Bool),
    ];
    let flag_actor = s.classes.define("Test.FlagActor", Some(actor), actor_flags).unwrap();
    let mut fields = vec![d(&mut s, "Owner", obj.clone()), d(&mut s, "Scene", obj.clone())];
    for b in ["bAttached", "bNeedsReattach", "bNeedsUpdateTransform", "bSkipChildComponentUpdate"] {
        fields.push(d(&mut s, b, PropKind::Bool));
    }
    let component = s.classes.define("Engine.ActorComponent", Some(object), fields).unwrap();
    let ai = s.classes.define("GearboxFramework.AIComponent", Some(component), vec![]).unwrap();
    let willow_ai = s.classes.define("WillowGame.WillowAIComponent", Some(ai), vec![]).unwrap();
    let child_ai_a = s.classes.define("Test.ToyAIChildAComponent", Some(willow_ai), vec![]).unwrap();
    let child_ai_b = s.classes.define("Test.ToyAIChildBComponent", Some(willow_ai), vec![]).unwrap();
    let grandchild_ai = s.classes.define("Test.ToyAIGrandchildComponent", Some(child_ai_b), vec![]).unwrap();
    let other_ai = s.classes.define("Test.ToyAIComponent", Some(ai), vec![]).unwrap();
    let primitive = s.classes.define("Engine.PrimitiveComponent", Some(component), vec![]).unwrap();
    let bare = s.classes.define("Test.BareComponent", Some(object), vec![]).unwrap();
    let mut vm = Vm::new(s, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    if layer {
        assert!(add_empty_scene(&mut vm).unwrap());
        assert!(!add_empty_scene(&mut vm).unwrap(), "a second add keeps the one layer");
    }
    Fx { vm, actor, flag_actor, ai, willow_ai, child_ai_a, child_ai_b, grandchild_ai, other_ai, primitive, bare }
}

impl Fx {
    fn make(&mut self, class: ClassId) -> ObjRef {
        self.vm.space.alloc(class, "Toy", None, Origin::Runtime).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    fn get(&self, o: ObjRef, name: &str) -> Value {
        let c = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(c, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }

    fn components(&mut self, o: ObjRef, list: Vec<Option<ObjRef>>) {
        self.set(o, "Components", Value::array(list.into_iter().map(Value::Object).collect()));
    }

    fn all_components(&mut self, o: ObjRef, list: Vec<Option<ObjRef>>) {
        self.set(o, "AllComponents", Value::array(list.into_iter().map(Value::Object).collect()));
    }

    /// A template component of `class` with both update flags set, as a template may hold them.
    fn component(&mut self, class: ClassId) -> ObjRef {
        let c = self.make(class);
        self.set(c, "bNeedsReattach", Value::Bool(true));
        self.set(c, "bNeedsUpdateTransform", Value::Bool(true));
        c
    }

    /// The instancing plan of `source` whose template components are `originals`.
    fn instancing(&self, source: ObjRef, originals: Vec<ObjRef>) -> Instancing {
        Instancing { template: source, originals, inherited: Vec::new() }
    }

    /// The spawn's own half (`apply_plan`, by hand): a new actor with the source's slots and a copy of each original,
    /// re-pointed in the actor's `Components`, `AllComponents`, and `AIComponent`. Answers the actor and the
    /// `(original, copy)` pairs.
    fn make_copies(&mut self, source: ObjRef, originals: &[ObjRef]) -> (ObjRef, Vec<(ObjRef, ObjRef)>) {
        let source_class = self.vm.space.heap.get(source).unwrap().class;
        let actor = self.make(source_class);
        let slots = self.vm.space.heap.get(source).unwrap().slots.clone();
        self.vm.space.heap.get_mut(actor).unwrap().slots = slots;
        let mut pairs = Vec::new();
        for &o in originals {
            let class = self.vm.space.heap.get(o).unwrap().class;
            let copy = self.vm.space.alloc(class, "ToyCopy", Some(actor), Origin::Runtime).unwrap();
            let slots = self.vm.space.heap.get(o).unwrap().slots.clone();
            self.vm.space.heap.get_mut(copy).unwrap().slots = slots;
            pairs.push((o, copy));
        }
        let repoint = |v: Value| match v {
            Value::Object(Some(r)) => Value::Object(Some(pairs.iter().find(|(o, _)| *o == r).map_or(r, |p| p.1))),
            other => other,
        };
        let list = self.get(actor, "Components").elements().unwrap().iter().cloned().map(repoint).collect();
        self.set(actor, "Components", Value::array(list));
        let all = self.get(actor, "AllComponents").elements().unwrap().iter().cloned().map(repoint).collect();
        self.set(actor, "AllComponents", Value::array(all));
        let ai = repoint(self.get(actor, "AIComponent"));
        self.set(actor, "AIComponent", ai);
        (actor, pairs)
    }

    /// #518's three counters.
    fn counters(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), (self.vm.defs.load_transitions() + self.vm.class_code_loads()), self.vm.rng.draws())
    }

    /// The whole attach record (its `Debug` text, or none without a scene layer) and the name table's length (review
    /// r1 of #643, item 4).
    fn record(&self) -> (Option<String>, usize) {
        let layer = self.vm.service::<SceneLayer>().map(|l| format!("{:?}", l.borrow()));
        (layer, self.vm.space.names.len())
    }

    /// The plan for `source` must be the `NotYet` of `missing` with `what` and `expected_record`, and leave the
    /// counters as they were.
    fn refuses(&self, source: ObjRef, instancing: &Instancing, missing: Missing, what: &str, expected_record: &str) {
        let before = self.counters();
        let record = self.record();
        match plan(&self.vm, source, instancing) {
            Err(VmError::NotYet(n)) => {
                assert_eq!(n.missing, missing, "{n}");
                assert!(n.what.contains(what), "{n}");
                assert_eq!(n.record, expected_record);
            }
            other => panic!("expected the NotYet {what:?}, got {other:?}"),
        }
        assert_eq!(self.counters(), before, "a refusal writes, loads and draws nothing");
        assert_eq!(self.record(), record, "the attach record and the name table are as they were");
    }
}

/// The generic attach on every entry and the AI attach entry on every `AIComponent` subclass, written to the copies in
/// `Components` order: `Owner` the actor, both flags and the child-update bit false, `Scene` at its zero value; the
/// AI copies `bAttached` and in `AllComponents` once each, in order; the primitive copy's `bAttached` unchanged. A
/// None entry is skipped, and the templates keep their own values.
#[test]
fn every_copy_gets_its_owner_and_the_ai_copies_attach() {
    let mut x = fx(true);
    let source = x.make(x.actor);
    let (ai, prim, willow) = (x.component(x.ai), x.component(x.primitive), x.component(x.willow_ai));
    x.components(source, vec![Some(willow), None, Some(prim), Some(ai)]);
    let inst = x.instancing(source, vec![willow, prim, ai]);
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &[willow, prim, ai]);
    let before = x.counters();
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let copy = |o: ObjRef| pairs.iter().find(|(a, _)| *a == o).unwrap().1;
    for o in [ai, prim, willow] {
        let c = copy(o);
        assert_eq!(x.get(c, "Owner"), Value::Object(Some(actor)));
        for f in ["bNeedsReattach", "bNeedsUpdateTransform", "bSkipChildComponentUpdate"] {
            assert_eq!(x.get(c, f), Value::Bool(false), "{f}");
        }
        assert_eq!(x.get(c, "Scene"), Value::Object(None), "the empty layer leaves Scene at its zero value");
        assert_eq!(x.get(o, "Owner"), Value::Object(None), "the template keeps its own");
        assert_eq!(x.get(o, "bNeedsReattach"), Value::Bool(true), "the template keeps its own");
    }
    assert_eq!(x.get(copy(willow), "bAttached"), Value::Bool(true));
    assert_eq!(x.get(copy(ai), "bAttached"), Value::Bool(true));
    assert_eq!(x.get(copy(prim), "bAttached"), Value::Bool(false), "registration is not modelled");
    assert_eq!(
        x.get(actor, "AllComponents"),
        Value::array(vec![Value::Object(Some(copy(willow))), Value::Object(Some(copy(ai)))]),
        "the AI copies, in Components order, once each"
    );
    assert_eq!(x.get(source, "AllComponents"), Value::array(vec![]), "the source keeps its own");
    // Lane IMPL-COMPONENT-BOUNDS: every copy is recorded attached to the actor, and no template is.
    for o in [ai, prim, willow] {
        assert!(crate::actors::attached_to(&x.vm, copy(o), actor).unwrap(), "the copy is recorded");
        let layer = x.vm.service::<SceneLayer>().unwrap();
        assert_eq!(layer.borrow().recorded_owner(o), None, "the template is not");
    }
    let after = x.counters();
    assert!(after.0 > before.0, "the step writes");
    assert_eq!((after.1, after.2), (before.1, before.2), "nothing is loaded or drawn");
}

/// CA6: every `AIComponent` descendant (direct and multi-hop subclasses) shares the identical native attach entry, so
/// every one gets `bAttached = true` and is appended to `AllComponents` in order.
#[test]
fn all_ai_component_subclasses_attach_cleanly() {
    let mut x = fx(true);
    let source = x.make(x.actor);
    let comps = [
        x.component(x.ai),
        x.component(x.willow_ai),
        x.component(x.child_ai_a),
        x.component(x.child_ai_b),
        x.component(x.grandchild_ai),
        x.component(x.other_ai),
    ];
    x.components(source, comps.iter().copied().map(Some).collect());
    let inst = x.instancing(source, comps.to_vec());
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &comps);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let expected_all: Vec<Value> = pairs.iter().map(|&(_, c)| Value::Object(Some(c))).collect();
    for &(_, copy) in &pairs {
        assert_eq!(x.get(copy, "Owner"), Value::Object(Some(actor)));
        assert_eq!(x.get(copy, "bAttached"), Value::Bool(true));
        assert!(crate::actors::attached_to(&x.vm, copy, actor).unwrap());
    }
    assert_eq!(x.get(actor, "AllComponents"), Value::array(expected_all));
}

/// The mind's `AIComponent` slot and its `Components` entry name the same template component: after the spawn both
/// name the same copy, the one that got the actor as `Owner`.
#[test]
fn the_ai_component_slot_holds_the_same_attached_copy() {
    let mut x = fx(true);
    let source = x.make(x.actor);
    let willow = x.component(x.willow_ai);
    x.components(source, vec![Some(willow)]);
    x.set(source, "AIComponent", Value::Object(Some(willow)));
    let p = plan(&x.vm, source, &x.instancing(source, vec![willow])).unwrap();
    let (actor, pairs) = x.make_copies(source, &[willow]);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let Value::Object(Some(slot)) = x.get(actor, "AIComponent") else { panic!("no AIComponent") };
    assert_eq!(x.get(actor, "Components"), Value::array(vec![Value::Object(Some(slot))]));
    assert_ne!(slot, willow);
    assert_eq!(x.get(slot, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(slot, "bAttached"), Value::Bool(true));
}

/// No components, or only None entries (in `Components` and `AllComponents`): nothing to attach, so the layer is not
/// asked for (a bare VM passes), and nothing is written.
#[test]
fn no_components_asks_for_no_layer() {
    let mut x = fx(false);
    let source = x.make(x.actor);
    for list in [vec![], vec![None, None]] {
        x.components(source, list.clone());
        x.all_components(source, list);
        let p = plan(&x.vm, source, &x.instancing(source, vec![])).unwrap();
        let (actor, pairs) = x.make_copies(source, &[]);
        let before = x.counters();
        apply(&mut x.vm, actor, &p, &pairs).unwrap();
        assert_eq!(x.counters(), before);
    }
}

/// The refusals, each with no write, load or draw (and so, at the spawn, before any actor is made), zero `NotRead`:
/// - an entry in `Components` that is not one of this spawn's copies (`NotPorted`, CA2);
/// - no scene layer, with a component to attach (`LayerAbsent`);
/// - an unowned entry in `AllComponents`, a `bStatic` actor with non-empty `AllComponents`, or an `AllComponents`
///   entry whose owner has `bTickIsDisabled` (`NotPorted`, CA1);
/// - a non-`AIComponent` with `bAttached && bNeedsReattach`, or an `AIComponent` with `bAttached && bNeedsReattach`
///   and an external `Owner` (`NotPorted`, CA5);
/// - a stand-in component with no slots (`NotPorted`, CA4).
#[test]
fn the_refusals_write_nothing() {
    // CA2: Components entry not in instancing plan -> NotPorted.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let stray = x.component(x.ai);
    x.components(source, vec![Some(stray)]);
    x.refuses(source, &x.instancing(source, vec![]), Missing::NotPorted, NOT_A_COPY, GAPS_RECORD);

    // Missing SceneLayer -> LayerAbsent (RECORD).
    let mut x = fx(false);
    let source = x.make(x.actor);
    let ai = x.component(x.ai);
    x.components(source, vec![Some(ai)]);
    x.refuses(source, &x.instancing(source, vec![ai]), Missing::LayerAbsent(SCENE_LAYER), NO_LAYER, RECORD);

    // CA1: AllComponents entry not in instancing plan -> NotPorted.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let (ai, other) = (x.component(x.ai), x.component(x.ai));
    x.all_components(source, vec![Some(other)]);
    x.components(source, vec![Some(ai)]);
    x.refuses(source, &x.instancing(source, vec![ai]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);

    // CA1: bStatic actor with non-empty AllComponents -> NotPorted.
    let mut x = fx(true);
    let source = x.make(x.flag_actor);
    x.set(source, "bStatic", Value::Bool(true));
    let ai = x.component(x.ai);
    x.all_components(source, vec![Some(ai)]);
    x.refuses(source, &x.instancing(source, vec![ai]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);

    // CA1: AllComponents entry whose owner has bTickIsDisabled = true (recursive UpdateComponentsInternal) -> NotPorted.
    let mut x = fx(true);
    let source = x.make(x.flag_actor);
    let ext_owner = x.make(x.flag_actor);
    x.set(ext_owner, "bTickIsDisabled", Value::Bool(true));
    let ai = x.component(x.ai);
    x.set(ai, "Owner", Value::Object(Some(ext_owner)));
    x.all_components(source, vec![Some(ai)]);
    x.refuses(source, &x.instancing(source, vec![ai]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);

    // CA5: non-AIComponent with bAttached == true && bNeedsReattach == true -> NotPorted, earlier SceneLayer kept.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let prim = x.component(x.primitive);
    publish_attach(&mut x.vm, prim, source).unwrap();
    assert_eq!(x.vm.service::<SceneLayer>().unwrap().borrow().len(), 1);
    x.set(prim, "bAttached", Value::Bool(true));
    x.components(source, vec![Some(prim)]);
    x.refuses(source, &x.instancing(source, vec![prim]), Missing::NotPorted, ATTACHED, GAPS_RECORD);
    assert_eq!(x.vm.service::<SceneLayer>().unwrap().borrow().recorded_owner(prim), Some(source), "the earlier record");

    // CA5: AIComponent with bAttached == true && bNeedsReattach == true and external Owner -> NotPorted.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let other_actor = x.make(x.actor);
    let ai = x.component(x.child_ai_b);
    x.set(ai, "bAttached", Value::Bool(true));
    x.set(ai, "Owner", Value::Object(Some(other_actor)));
    x.components(source, vec![Some(ai)]);
    x.refuses(source, &x.instancing(source, vec![ai]), Missing::NotPorted, ATTACHED, GAPS_RECORD);

    // CA4: stand-in component with no slots -> NotPorted.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let stand_in = x.vm.space.alloc_stand_in(x.ai, "ToyStandIn", Origin::Resource { package: 0, index: -1 }).unwrap();
    x.components(source, vec![Some(stand_in)]);
    x.refuses(source, &x.instancing(source, vec![stand_in]), Missing::NotPorted, "is not loaded", GAPS_RECORD);
}

/// CA3 (spec §2.4): a duplicate `AIComponent` in `Components` (direct or inherited + own) attaches once and executes
/// the second visit's `bSkipChildComponentUpdate = false` write with zero duplicate `Owner`, `bAttached`,
/// `AllComponents` append, or `publish_attach`; a duplicate non-`AIComponent` refuses `NotPorted` before actor
/// creation.
#[test]
fn a_component_listed_twice_is_a_reflected_noop() {
    // 1. Direct duplicate AIComponent: second visit writes only bSkipChildComponentUpdate = false.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let ai = x.component(x.ai);
    x.components(source, vec![Some(ai), None, Some(ai)]);
    let inst = x.instancing(source, vec![ai]);
    let p = plan(&x.vm, source, &inst).unwrap();
    assert_eq!(p.components.len(), 2, "second occurrence plans an AlreadyAttachedNoOp visit");
    let (actor, pairs) = x.make_copies(source, &[ai]);
    let copy = pairs[0].1;
    let p_skip = x.vm.space.prop(x.ai, "bSkipChildComponentUpdate").unwrap();
    let p_owner = x.vm.space.prop(x.ai, "Owner").unwrap();
    let p_attached = x.vm.space.prop(x.ai, "bAttached").unwrap();
    x.vm.space.heap.watch(p_skip);
    x.vm.space.heap.watch(p_owner);
    x.vm.space.heap.watch(p_attached);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    assert_eq!(x.get(copy, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(copy, "bAttached"), Value::Bool(true));
    assert_eq!(x.get(copy, "bSkipChildComponentUpdate"), Value::Bool(false));
    assert_eq!(x.vm.space.heap.watched_writes(copy, p_skip), 2, "second visit clears bSkipChildComponentUpdate again");
    assert_eq!(x.vm.space.heap.watched_writes(copy, p_owner), 1, "Owner written once");
    assert_eq!(x.vm.space.heap.watched_writes(copy, p_attached), 1, "bAttached written once");
    assert_eq!(x.get(actor, "AllComponents"), Value::array(vec![Value::Object(Some(copy))]));
    assert!(crate::actors::attached_to(&x.vm, copy, actor).unwrap());

    // 2. Inherited + own duplicate AIComponent: same second-visit skip-bit write, single attach.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let (parents, own) = (x.component(x.willow_ai), x.component(x.willow_ai));
    x.components(source, vec![Some(parents), Some(own)]);
    let inst = Instancing { template: source, originals: vec![own], inherited: vec![(parents, own)] };
    let p = plan(&x.vm, source, &inst).unwrap();
    assert_eq!(p.components.len(), 2, "inherited + own duplicate plans an AlreadyAttachedNoOp visit");
    let (actor, pairs) = x.make_copies(source, &[own]);
    let copy = pairs[0].1;
    let p_skip = x.vm.space.prop(x.willow_ai, "bSkipChildComponentUpdate").unwrap();
    let p_owner = x.vm.space.prop(x.willow_ai, "Owner").unwrap();
    x.vm.space.heap.watch(p_skip);
    x.vm.space.heap.watch(p_owner);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    assert_eq!(x.get(copy, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(copy, "bAttached"), Value::Bool(true));
    assert_eq!(x.vm.space.heap.watched_writes(copy, p_skip), 2, "second visit clears bSkipChildComponentUpdate again");
    assert_eq!(x.vm.space.heap.watched_writes(copy, p_owner), 1, "Owner written once");
    assert_eq!(x.get(actor, "AllComponents"), Value::array(vec![Value::Object(Some(copy))]));

    // 3. Duplicate non-AIComponent (direct and inherited + own) refuses NotPorted in plan before actor creation.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let prim = x.component(x.primitive);
    x.components(source, vec![Some(prim), Some(prim)]);
    x.refuses(source, &x.instancing(source, vec![prim]), Missing::NotPorted, DUPLICATE, GAPS_RECORD);

    let mut x = fx(true);
    let source = x.make(x.actor);
    let (parents_p, own_p) = (x.component(x.primitive), x.component(x.primitive));
    x.components(source, vec![Some(parents_p), Some(own_p)]);
    let inst = Instancing { template: source, originals: vec![own_p], inherited: vec![(parents_p, own_p)] };
    x.refuses(source, &inst, Missing::NotPorted, DUPLICATE, GAPS_RECORD);
}

/// CA1 (spec §2.2): `AllComponents` pre-pass (`ForceUpdateComponents(false, false)` -> `MarkComponentsAsDirty(false)`)
/// supports unattached ownerless `AIComponent` copies and self-owned (`Owner == source`, remapped to `actor`) copies,
/// and refuses unsupported entries (resident tick-enabled external owner, ownerless attached or non-`AIComponent`
/// deferred scene reattach, static/tick-disabled source) with `NotPorted` before actor creation.
#[test]
fn all_components_pre_pass_dirties_copies_and_feeds_conditional_attach() {
    // 1. Unattached ownerless AIComponent only in AllComponents: bNeedsReattach set to true, kept in AllComponents.
    let mut x = fx(false);
    let source = x.make(x.actor);
    let only_all = x.make(x.ai);
    assert_eq!(x.get(only_all, "bNeedsReattach"), Value::Bool(false));
    x.all_components(source, vec![Some(only_all)]);
    let inst = x.instancing(source, vec![only_all]);
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &[only_all]);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let copy = pairs[0].1;
    assert_eq!(x.get(copy, "bNeedsReattach"), Value::Bool(true));
    assert_eq!(x.get(only_all, "bNeedsReattach"), Value::Bool(false), "template untouched");
    assert_eq!(x.get(actor, "AllComponents"), Value::array(vec![Value::Object(Some(copy))]));

    // 2. Attached AIComponent in both AllComponents and Components with bNeedsReattach == false and Owner == source:
    //    pre-pass remaps Owner -> actor and dirties bNeedsReattach -> triggers Reattach cleanly.
    let mut x = fx(true);
    let source = x.make(x.flag_actor);
    let ai = x.make(x.grandchild_ai);
    x.set(ai, "bAttached", Value::Bool(true));
    x.set(ai, "bNeedsReattach", Value::Bool(false));
    x.set(ai, "bSkipChildComponentUpdate", Value::Bool(true));
    x.set(ai, "Owner", Value::Object(Some(source)));
    x.all_components(source, vec![Some(ai)]);
    x.components(source, vec![Some(ai)]);
    let inst = x.instancing(source, vec![ai]);
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &[ai]);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let copy = pairs[0].1;
    assert_eq!(x.get(copy, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(copy, "bAttached"), Value::Bool(true));
    assert_eq!(x.get(copy, "bNeedsReattach"), Value::Bool(false));
    assert_eq!(x.get(copy, "bSkipChildComponentUpdate"), Value::Bool(false));
    assert_eq!(
        x.get(actor, "AllComponents"),
        Value::array(vec![Value::Object(Some(copy))]),
        "detached then re-appended once"
    );
    assert_eq!(x.get(source, "AllComponents"), Value::array(vec![Value::Object(Some(ai))]), "source untouched");
    assert!(crate::actors::attached_to(&x.vm, copy, actor).unwrap());

    // 3. Self-owned AIComponent only in AllComponents (not in Components): Owner remaps from source to actor and
    //    bNeedsReattach becomes true.
    let mut x = fx(false);
    let source = x.make(x.flag_actor);
    let self_all = x.make(x.child_ai_a);
    x.set(self_all, "Owner", Value::Object(Some(source)));
    x.all_components(source, vec![Some(self_all)]);
    let inst = x.instancing(source, vec![self_all]);
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &[self_all]);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let copy = pairs[0].1;
    assert_eq!(x.get(copy, "Owner"), Value::Object(Some(actor)), "Owner remapped to spawned actor");
    assert_eq!(x.get(copy, "bNeedsReattach"), Value::Bool(true));

    // 4. Sol r1 High #1a (spec §2.2): resident, non-static, tick-enabled external owner in AllComponents -> NotPorted
    //    before actor creation.
    let mut x = fx(true);
    let source = x.make(x.flag_actor);
    let ext_owner = x.make(x.flag_actor);
    x.set(ext_owner, "bStatic", Value::Bool(false));
    x.set(ext_owner, "bTickIsDisabled", Value::Bool(false));
    let ai_ext = x.make(x.ai);
    x.set(ai_ext, "Owner", Value::Object(Some(ext_owner)));
    x.all_components(source, vec![Some(ai_ext)]);
    x.refuses(source, &x.instancing(source, vec![ai_ext]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);

    // 5. Sol r1 High #1b (spec §2.2): ownerless attached AIComponent listed ONLY in AllComponents -> NotPorted before
    //    actor creation (deferred scene reattach).
    let mut x = fx(true);
    let source = x.make(x.actor);
    let attached_ownerless = x.make(x.ai);
    x.set(attached_ownerless, "bAttached", Value::Bool(true));
    x.all_components(source, vec![Some(attached_ownerless)]);
    x.refuses(source, &x.instancing(source, vec![attached_ownerless]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);

    // 6. Ownerless non-AIComponent (attached or unattached) in AllComponents -> NotPorted before actor creation.
    for is_attached in [false, true] {
        let mut x = fx(true);
        let source = x.make(x.actor);
        let prim = x.make(x.primitive);
        x.set(prim, "bAttached", Value::Bool(is_attached));
        x.all_components(source, vec![Some(prim)]);
        x.refuses(source, &x.instancing(source, vec![prim]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);
    }

    // 7. Attached non-AIComponent with Owner == source in AllComponents -> NotPorted before actor creation.
    let mut x = fx(true);
    let source = x.make(x.actor);
    let prim = x.make(x.primitive);
    x.set(prim, "bAttached", Value::Bool(true));
    x.set(prim, "Owner", Value::Object(Some(source)));
    x.all_components(source, vec![Some(prim)]);
    x.components(source, vec![Some(prim)]);
    x.refuses(source, &x.instancing(source, vec![prim]), Missing::NotPorted, PRE_PASS, GAPS_RECORD);
}

/// CA5: all `ConditionalAttach` already-attached branches (`bAttached == true`):
/// - clean (neither dirty bit): clears only `bSkipChildComponentUpdate`; leaves `Owner`, `bAttached`, `AllComponents`
///   and `SceneLayer` untouched;
/// - `bNeedsUpdateTransform == true`: clears `bNeedsUpdateTransform` and `bSkipChildComponentUpdate` only;
/// - `bNeedsReattach == true` on an `AIComponent` subclass (with null `Owner`): detaches and runs full attach.
#[test]
fn already_attached_conditional_attach_branches() {
    let mut x = fx(true);
    let source = x.make(x.actor);

    // Branch 4: clean already-attached (no dirty bits).
    let clean_ai = x.make(x.ai);
    x.set(clean_ai, "bAttached", Value::Bool(true));
    x.set(clean_ai, "bSkipChildComponentUpdate", Value::Bool(true));

    // Branch 3: transform refresh only (works for both AIComponent and PrimitiveComponent under empty scene).
    let xform_prim = x.make(x.primitive);
    x.set(xform_prim, "bAttached", Value::Bool(true));
    x.set(xform_prim, "bNeedsUpdateTransform", Value::Bool(true));
    x.set(xform_prim, "bSkipChildComponentUpdate", Value::Bool(true));

    // Branch 2: reattach on an AIComponent subclass with null Owner.
    let reattach_child = x.component(x.child_ai_b);
    x.set(reattach_child, "bAttached", Value::Bool(true));
    x.set(reattach_child, "bSkipChildComponentUpdate", Value::Bool(true));

    x.components(source, vec![Some(clean_ai), Some(xform_prim), Some(reattach_child)]);
    let inst = x.instancing(source, vec![clean_ai, xform_prim, reattach_child]);
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &[clean_ai, xform_prim, reattach_child]);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    let copy = |o: ObjRef| pairs.iter().find(|(a, _)| *a == o).unwrap().1;

    // Clean no-op: only bSkipChildComponentUpdate cleared; Owner still None, not added to AllComponents or SceneLayer.
    let c_clean = copy(clean_ai);
    assert_eq!(x.get(c_clean, "bSkipChildComponentUpdate"), Value::Bool(false));
    assert_eq!(x.get(c_clean, "bAttached"), Value::Bool(true));
    assert_eq!(x.get(c_clean, "Owner"), Value::Object(None));
    assert!(!crate::actors::attached_to(&x.vm, c_clean, actor).unwrap());

    // Transform refresh: bNeedsUpdateTransform and bSkipChildComponentUpdate cleared; Owner still None.
    let c_xform = copy(xform_prim);
    assert_eq!(x.get(c_xform, "bNeedsUpdateTransform"), Value::Bool(false));
    assert_eq!(x.get(c_xform, "bSkipChildComponentUpdate"), Value::Bool(false));
    assert_eq!(x.get(c_xform, "bAttached"), Value::Bool(true));
    assert_eq!(x.get(c_xform, "Owner"), Value::Object(None));
    assert!(!crate::actors::attached_to(&x.vm, c_xform, actor).unwrap());

    // Reattach: full attach writes + AllComponents append + SceneLayer publish.
    let c_re = copy(reattach_child);
    assert_eq!(x.get(c_re, "bNeedsReattach"), Value::Bool(false));
    assert_eq!(x.get(c_re, "bNeedsUpdateTransform"), Value::Bool(false));
    assert_eq!(x.get(c_re, "bSkipChildComponentUpdate"), Value::Bool(false));
    assert_eq!(x.get(c_re, "Owner"), Value::Object(Some(actor)));
    assert_eq!(x.get(c_re, "bAttached"), Value::Bool(true));
    assert!(crate::actors::attached_to(&x.vm, c_re, actor).unwrap());
    assert_eq!(x.get(actor, "AllComponents"), Value::array(vec![Value::Object(Some(c_re))]));
}

/// An inherited reference (a parent class default's component) maps to the template's own sub-object, whose copy is
/// written.
#[test]
fn an_inherited_reference_maps_to_its_stand_in() {
    let mut x = fx(true);
    let source = x.make(x.actor);
    let (parents, own) = (x.component(x.ai), x.component(x.ai));
    x.components(source, vec![Some(parents)]);
    let inst = Instancing { template: source, originals: vec![own], inherited: vec![(parents, own)] };
    let p = plan(&x.vm, source, &inst).unwrap();
    let (actor, pairs) = x.make_copies(source, &[own]);
    apply(&mut x.vm, actor, &p, &pairs).unwrap();
    assert_eq!(x.get(pairs[0].1, "Owner"), Value::Object(Some(actor)));
}

/// The refusals come in the note's order: an unported attached component is refused before the missing layer (step 3
/// before step 4), and the plan is decided whole before any write.
#[test]
fn an_attached_component_is_refused_before_the_missing_layer() {
    let mut x = fx(false);
    let source = x.make(x.actor);
    let (first, attached) = (x.component(x.ai), x.component(x.primitive));
    x.set(attached, "bAttached", Value::Bool(true));
    x.components(source, vec![Some(first), Some(attached)]);
    x.refuses(source, &x.instancing(source, vec![first, attached]), Missing::NotPorted, ATTACHED, GAPS_RECORD);
    assert_eq!(x.get(first, "Owner"), Value::Object(None));
}

/// Malformed classes (missing field or non-scalar `array_dim != 1`) are `VmError::Script` naming the field. Nothing is
/// written.
#[test]
fn undeclared_and_fixed_array_fields_are_script_errors() {
    let mut x = fx(true);
    let bare_actor_class = x.vm.space.classes.define("Test.BareActor", None, vec![]).unwrap();
    let bare_actor = x.make(bare_actor_class);
    let before = x.counters();
    let e = plan(&x.vm, bare_actor, &x.instancing(bare_actor, vec![])).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("declares no Components")), "{e:?}");
    assert_eq!(x.counters(), before);
    let source = x.make(x.actor);
    let bare = x.make(x.bare);
    x.components(source, vec![Some(bare)]);
    let before = x.counters();
    let e = plan(&x.vm, source, &x.instancing(source, vec![bare])).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("declares no Owner")), "{e:?}");
    assert_eq!(x.counters(), before);

    // Fixed-size array on `bAttached` (array_dim == 2) is rejected as a script error (scalar check).
    let object = x.vm.space.classes.by_path("Core.Object").unwrap();
    let obj = PropKind::Object { class: object };
    let d = |s: &mut ObjectSpace, n: &str, k: PropKind| PropertyDecl::new(s.names.intern(n), k);
    let mut bad_attached = d(&mut x.vm.space, "bAttached", PropKind::Bool);
    bad_attached.array_dim = 2;
    let bad_fields = vec![
        d(&mut x.vm.space, "Owner", obj.clone()),
        d(&mut x.vm.space, "Scene", obj),
        bad_attached,
        d(&mut x.vm.space, "bNeedsReattach", PropKind::Bool),
        d(&mut x.vm.space, "bNeedsUpdateTransform", PropKind::Bool),
        d(&mut x.vm.space, "bSkipChildComponentUpdate", PropKind::Bool),
    ];
    let bad_class = x.vm.space.classes.define("Test.BadArrayComp", Some(object), bad_fields).unwrap();
    let bad_comp = x.make(bad_class);
    x.components(source, vec![Some(bad_comp)]);
    let before = x.counters();
    let e = plan(&x.vm, source, &x.instancing(source, vec![bad_comp])).unwrap_err();
    assert!(matches!(&e, VmError::Script { message, .. } if message.contains("bAttached is not a bool")), "{e:?}");
    assert_eq!(x.counters(), before);
}

#[test]
fn plan_refuses_direct_and_inherited_skipped_properties_with_not_read() {
    use ow_core::{ObjectPath, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{Export, ints, reflect::toy_array_of, script::ScriptToy};

    let dir = std::env::temp_dir().join(format!("ow-world-comp-attach-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let eng_pkg = {
        let mut t = ScriptToy::new(&["Object", "Bool", "Array"]);
        let obj = t.class("Object", 0);
        let actor = t.class("Actor", obj);
        toy_array_of(&mut t, actor, "Components", "Object", obj);
        toy_array_of(&mut t, actor, "AllComponents", "Object", obj);
        let comp = t.class("ToyAttachComp", obj);
        t.prop("Object", comp, "Owner", 0, actor);
        t.prop("Object", comp, "Scene", 0, obj);
        t.prop("Bool", comp, "bAttached", 0, 0);
        t.prop("Bool", comp, "bNeedsReattach", 0, 0);
        t.prop("Bool", comp, "bNeedsUpdateTransform", 0, 0);
        t.prop("Bool", comp, "bSkipChildComponentUpdate", 0, 0);
        t.build()
    };
    let data_pkg = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let eng = t.p.add_import("Core", "Package", 0, "Engine");
        let comp_imp = t.p.add_import("Core", "Class", eng, "ToyAttachComp");

        // Direct skip on ActorComponent.bAttached + child inheriting that skip.
        let mut arch_body = ints(&[0]);
        arch_body.extend(t.p.tag("bAttached", "IntProperty", &[0x01]));
        arch_body.extend_from_slice(&t.none);
        let arch = t.p.add_export(comp_imp, "Comp_SkippedAttached", arch_body);

        let mut child_body = ints(&[0]);
        child_body.extend_from_slice(&t.none);
        let mut child = Export::new(comp_imp, "Comp_InheritsSkippedAttached", child_body);
        child.archetype = arch;
        t.p.add_export_with(child);

        t.build()
    };

    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", eng_pkg.as_slice()), ("GD_CompAttachSkip.upk", data_pkg.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(
        ObjectSpace::new(),
        defs,
        std::rc::Rc::new(ow_attr::AttributeSystem::new_empty()),
        ParityMode::Off,
    );
    add_empty_scene(&mut vm).unwrap();
    let actor_c = vm.find_class("Engine.Actor").unwrap();
    let _comp_c = vm.find_class("Engine.ToyAttachComp").unwrap();
    let comp_direct = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("GD_CompAttachSkip.Comp_SkippedAttached").unwrap())
        .unwrap()
        .unwrap();
    let comp_inh = vm
        .defs
        .find(
            &mut vm.space,
            &ObjectPath::parse("GD_CompAttachSkip.Comp_InheritsSkippedAttached").unwrap(),
        )
        .unwrap()
        .unwrap();

    let source = vm.space.alloc(actor_c, "SrcActor", None, ow_object::heap::Origin::Runtime).unwrap();
    let p_comps = vm.space.prop(actor_c, "Components").unwrap();

    for (label, comp) in [("direct bAttached skip", comp_direct), ("inherited bAttached skip", comp_inh)] {
        vm.space
            .write(source, PropAddr::scalar(p_comps), Value::array(vec![Value::Object(Some(comp))]))
            .unwrap();
        let inst = super::super::instancing::Plan {
            template: source,
            originals: vec![comp],
            inherited: Vec::new(),
        };
        let before = vm.space.heap.committed_writes();
        let err = plan(&vm, source, &inst).unwrap_err();
        assert!(
            matches!(err, VmError::NotYet(ref n) if n.missing == ow_core::notyet::Missing::NotRead && n.what.contains("skipped")),
            "{label}: expected NotRead, got {err:?}"
        );
        assert_eq!(vm.space.heap.committed_writes(), before);
    }

    let _ = std::fs::remove_dir_all(&dir);
}
