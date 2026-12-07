//! Tests of the per-actor component copy (decision 2026-11-19-44) on invented classes and objects (AGENTS.md rule 9).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{DelegateValue, StructValue, Value};
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{CPF_NEED_CTOR_LINK, instance_components, plan_components};

/// A VM with `Core.Object`, `Core.Component`, `Test.ToyComponent` (a `Peer` component field and a `Thing` field of
/// plain object type), the struct `Test.ToyBox` (`Held`, an object, and `Cb`, a delegate) and `Test.ToyActor` (`Comp`,
/// `Other` and a `Components` array of component type, `Plain` of object type, `Cb` a delegate and `Box` a
/// `ToyBox`). `with_component` false leaves `Core.Component` out (the toy component then extends `Core.Object`).
fn vm(with_component: bool) -> Vm {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let base = if with_component {
        space.classes.define("Core.Component", Some(object), vec![]).unwrap()
    } else {
        object
    };
    let peer = PropertyDecl::new(space.names.intern("Peer"), PropKind::Object { class: base });
    let thing = PropertyDecl::new(space.names.intern("Thing"), PropKind::Object { class: object });
    let toy = space.classes.define("Test.ToyComponent", Some(base), vec![peer, thing]).unwrap();
    let held = PropertyDecl::new(space.names.intern("Held"), PropKind::Object { class: object });
    let cb = PropertyDecl::new(space.names.intern("Cb"), PropKind::Delegate);
    let toy_box = space.classes.define_struct("Test.ToyBox", None, vec![held, cb]).unwrap();
    let decls = vec![
        PropertyDecl::new(space.names.intern("Comp"), PropKind::Object { class: toy }),
        PropertyDecl::new(space.names.intern("Other"), PropKind::Object { class: toy }),
        PropertyDecl::new(space.names.intern("Components"), PropKind::Array(Box::new(PropKind::Object { class: base }))),
        PropertyDecl::new(space.names.intern("Plain"), PropKind::Object { class: object }),
        PropertyDecl::new(space.names.intern("InstancedPlain"), PropKind::Object { class: object })
            .with_flags(CPF_NEED_CTOR_LINK),
        PropertyDecl::new(space.names.intern("Cb"), PropKind::Delegate),
        PropertyDecl::new(space.names.intern("Box"), PropKind::Struct(toy_box)),
    ];
    space.classes.define("Test.ToyActor", Some(object), decls).unwrap();
    Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off)
}

fn make(vm: &mut Vm, class: &str, name: &str, outer: Option<ObjRef>) -> ObjRef {
    let c = vm.find_class(class).unwrap();
    vm.space.alloc(c, name, outer, Origin::Runtime).unwrap()
}

fn set(vm: &mut Vm, o: ObjRef, name: &str, v: Value) {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.write(o, PropAddr::scalar(p), v).unwrap();
}

fn get(vm: &Vm, o: ObjRef, name: &str) -> Value {
    let class = vm.space.heap.get(o).unwrap().class;
    let p = vm.space.prop(class, name).unwrap();
    vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
}

fn obj(o: ObjRef) -> Value {
    Value::Object(Some(o))
}

fn delegate(vm: &mut Vm, o: ObjRef) -> Value {
    let function = vm.space.names.intern("OnToyEvent");
    Value::Delegate(Some(DelegateValue { object: Some(o), function }))
}

fn with_box_field(vm: &Vm, o: ObjRef, at: usize, v: Value) -> Value {
    let s = get(vm, o, "Box");
    let mut fields = StructValue::clone(s.as_struct().unwrap());
    fields.fields[at] = v;
    Value::Struct(Rc::new(fields))
}

/// A template with two components of its own (`CompA.Peer` is `CompB`) and a component of another archetype.
struct Fx {
    vm: Vm,
    template: ObjRef,
    a: ObjRef,
    b: ObjRef,
    foreign: ObjRef,
}

fn fx(with_component: bool) -> Fx {
    let mut vm = vm(with_component);
    let template = make(&mut vm, "Test.ToyActor", "ToyArchetype", None);
    let a = make(&mut vm, "Test.ToyComponent", "CompA", Some(template));
    let b = make(&mut vm, "Test.ToyComponent", "CompB", Some(template));
    let other_archetype = make(&mut vm, "Test.ToyActor", "Elsewhere", None);
    let foreign = make(&mut vm, "Test.ToyComponent", "CompF", Some(other_archetype));
    set(&mut vm, a, "Peer", obj(b));
    set(&mut vm, template, "Comp", obj(a));
    set(&mut vm, template, "Other", obj(foreign));
    set(&mut vm, template, "Components", Value::Array(Rc::new(vec![obj(a), obj(b), obj(foreign)])));
    Fx { vm, template, a, b, foreign }
}

impl Fx {
    /// A new actor of the template's class with the template's slots, as the spawn makes it.
    fn actor(&mut self) -> ObjRef {
        let c = self.vm.space.heap.get(self.template).unwrap().class;
        let actor = self.vm.instantiate(c, "").unwrap();
        let slots = self.vm.space.heap.get(self.template).unwrap().slots.clone();
        self.vm.space.heap.get_mut(actor).unwrap().slots = slots;
        actor
    }
}

fn refused_ported(e: VmError, what: &str) {
    match e {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotPorted);
            assert!(n.what.contains(what), "{n}");
        }
        e => panic!("expected NotYet(NotPorted) naming {what:?}, got {e}"),
    }
}

/// The template's own components are copied, outered to the actor, with the same class, name and values; every
/// reference to them (the named field, the `Components` array, a copy's own field) is re-pointed; another archetype's
/// component stays shared; the template is not changed.
#[test]
fn the_templates_own_components_are_copied_and_re_pointed() {
    let mut x = fx(true);
    let before = x.vm.space.heap.get(x.template).unwrap().slots.clone();
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert_eq!(pairs.iter().map(|p| p.0).collect::<Vec<_>>(), vec![x.a, x.b], "discovery order, each once");
    let (ca, cb) = (pairs[0].1, pairs[1].1);
    for (original, copy) in &pairs {
        let (o, c) = (x.vm.space.heap.get(*original).unwrap(), x.vm.space.heap.get(*copy).unwrap());
        assert_ne!(original, copy);
        assert_eq!(c.outer, Some(actor));
        assert_eq!((c.class, c.name), (o.class, o.name));
    }
    assert_eq!(get(&x.vm, actor, "Comp"), obj(ca));
    assert_eq!(get(&x.vm, actor, "Components"), Value::Array(Rc::new(vec![obj(ca), obj(cb), obj(x.foreign)])));
    assert_eq!(get(&x.vm, actor, "Other"), obj(x.foreign), "another archetype's component stays shared");
    assert_eq!(get(&x.vm, ca, "Peer"), obj(cb), "a copy's reference to a sibling is re-pointed");
    assert_eq!(x.vm.space.heap.get(x.template).unwrap().slots, before, "the template is not changed");
    assert_eq!(get(&x.vm, x.a, "Peer"), obj(x.b), "nor its components");
}

/// Without `Core.Component` in the class table, plain fields without `CPF_NEED_CTOR_LINK` stay shared (gaps section
/// 2.4), while a field carrying `CPF_NEED_CTOR_LINK` still instances its non-component sub-object outered to the actor.
#[test]
fn without_the_component_class_plain_fields_stay_shared_and_ctor_link_instances() {
    let mut x = fx(false);
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert!(pairs.is_empty(), "without Core.Component and without CPF_NEED_CTOR_LINK, plain fields stay shared");
    assert_eq!(get(&x.vm, actor, "Comp"), obj(x.a));

    let sub = make(&mut x.vm, "Core.Object", "InstancedThing", Some(x.template));
    set(&mut x.vm, x.template, "Plain", obj(sub));
    set(&mut x.vm, x.template, "InstancedPlain", obj(sub));
    let actor2 = x.actor();
    let pairs2 = instance_components(&mut x.vm, x.template, actor2).unwrap();
    assert_eq!(pairs2.len(), 1);
    assert_eq!(pairs2[0].0, sub);
    let copy = pairs2[0].1;
    assert_ne!(copy, sub);
    assert_eq!(x.vm.space.heap.get(copy).unwrap().outer, Some(actor2));
    assert_eq!(get(&x.vm, actor2, "InstancedPlain"), obj(copy));
    assert_eq!(get(&x.vm, actor2, "Plain"), obj(copy), "unified swap table re-points all refs to copied sub-object");
}

/// A second actor from the same template gets copies of its own, distinct from the first actor's.
#[test]
fn each_actor_gets_its_own_copies() {
    let mut x = fx(true);
    let first_actor = x.actor();
    let first = instance_components(&mut x.vm, x.template, first_actor).unwrap();
    let second_actor = x.actor();
    let second = instance_components(&mut x.vm, x.template, second_actor).unwrap();
    assert_eq!(second.len(), 2);
    for (f, s) in first.iter().zip(&second) {
        assert_eq!(f.0, s.0);
        assert_ne!(f.1, s.1);
        assert_eq!(x.vm.space.heap.get(s.1).unwrap().outer, Some(second_actor));
    }
    assert_eq!(get(&x.vm, first_actor, "Comp"), obj(first[0].1), "the first actor keeps its own");
}

/// A component reached only through another component (the template's `CompB.Peer`) is copied too, and the copy of
/// the one that holds it points at the copy (review r1 of #435): a write through it leaves the template as it was.
#[test]
fn a_component_reached_through_another_is_copied() {
    let mut x = fx(true);
    let deep = make(&mut x.vm, "Test.ToyComponent", "CompDeep", Some(x.template));
    set(&mut x.vm, x.b, "Peer", obj(deep));
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert_eq!(pairs.iter().map(|p| p.0).collect::<Vec<_>>(), vec![x.a, x.b, deep]);
    let (cb, cdeep) = (pairs[1].1, pairs[2].1);
    assert_eq!(get(&x.vm, cb, "Peer"), obj(cdeep));
    assert_eq!(x.vm.space.heap.get(cdeep).unwrap().outer, Some(actor));
    set(&mut x.vm, cdeep, "Peer", obj(x.a));
    assert_eq!(get(&x.vm, deep, "Peer"), Value::Object(None), "the template's component is not written");
}

/// Discovery goes by the object's run-time class and owner, not the field's declared type (review r2 of #435, item
/// 2): a template component held only through an `Object`-typed field, or inside a struct, is copied and re-pointed.
#[test]
fn a_component_held_through_an_object_field_or_a_struct_is_copied() {
    let mut x = fx(true);
    let via_object = make(&mut x.vm, "Test.ToyComponent", "CompViaObject", Some(x.template));
    let in_box = make(&mut x.vm, "Test.ToyComponent", "CompInBox", Some(x.template));
    set(&mut x.vm, x.a, "Thing", obj(via_object));
    let boxed = with_box_field(&x.vm, x.template, 0, obj(in_box));
    set(&mut x.vm, x.template, "Box", boxed);
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    let copy_of = |o: ObjRef| pairs.iter().find(|p| p.0 == o).map(|p| p.1).unwrap();
    assert_eq!(get(&x.vm, copy_of(x.a), "Thing"), obj(copy_of(via_object)));
    assert_eq!(get(&x.vm, actor, "Box").as_struct().unwrap().fields[0], obj(copy_of(in_box)));
}

/// Delegates bound to a copied component are rebound to the copy, also inside a struct (review r2 of #435, item 1).
#[test]
fn delegates_bound_to_a_copied_component_are_rebound() {
    let mut x = fx(true);
    let bound = delegate(&mut x.vm, x.a);
    set(&mut x.vm, x.template, "Cb", bound.clone());
    let in_box = delegate(&mut x.vm, x.b);
    let boxed = with_box_field(&x.vm, x.template, 1, in_box);
    set(&mut x.vm, x.template, "Box", boxed);
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    let (ca, cb) = (pairs[0].1, pairs[1].1);
    let target = |v: &Value| match v {
        Value::Delegate(Some(d)) => d.object,
        other => panic!("{other:?}"),
    };
    assert_eq!(target(&get(&x.vm, actor, "Cb")), Some(ca));
    assert_eq!(target(&get(&x.vm, actor, "Box").as_struct().unwrap().fields[1]), Some(cb));
    assert_eq!(get(&x.vm, x.template, "Cb"), bound, "the template's delegate is not changed");
}

/// Gaps section 2.3, 2.4, and 2.6:
/// - non-delegate references back to `template` stay pointing to `template`;
/// - non-CDO archetype delegates stay pointing to `template`, while CDO delegates (`Default__<Class>`) re-point to
///   `actor` (even with zero components!);
/// - non-component sub-objects without `CPF_NEED_CTOR_LINK` stay shared, while those with `CPF_NEED_CTOR_LINK` copy
///   outered to `actor`;
/// - parent-CDO components with no template sub-object stay shared.
#[test]
fn template_self_refs_ctor_link_and_bare_inherited_follow_exact_rules() {
    // 1. Non-delegate self-ref to non-CDO archetype & non-CDO delegate both stay pointing to template.
    let mut x = fx(true);
    set(&mut x.vm, x.template, "Plain", obj(x.template));
    let arch_del = delegate(&mut x.vm, x.template);
    set(&mut x.vm, x.template, "Cb", arch_del.clone());
    let actor = x.actor();
    instance_components(&mut x.vm, x.template, actor).unwrap();
    assert_eq!(get(&x.vm, actor, "Plain"), obj(x.template), "non-delegate ref stays template");
    assert_eq!(get(&x.vm, actor, "Cb"), arch_del, "non-CDO delegate stays template");

    // 2. CDO template with zero components: non-delegate ref stays CDO, CDO delegate re-points to actor.
    let mut vm2 = vm(true);
    let cdo_class = vm2.find_class("Test.ToyActor").unwrap();
    let cdo = vm2.space.alloc(cdo_class, "Default__ToyActor", None, Origin::Default { class: cdo_class }).unwrap();
    set(&mut vm2, cdo, "Plain", obj(cdo));
    let cdo_del = delegate(&mut vm2, cdo);
    set(&mut vm2, cdo, "Cb", cdo_del.clone());
    let actor2 = vm2.instantiate(cdo_class, "Spawned").unwrap();
    let cdo_slots = vm2.space.heap.get(cdo).unwrap().slots.clone();
    vm2.space.heap.get_mut(actor2).unwrap().slots = cdo_slots;
    let pairs = instance_components(&mut vm2, cdo, actor2).unwrap();
    assert!(pairs.is_empty());
    assert_eq!(get(&vm2, actor2, "Plain"), obj(cdo), "non-delegate ref to CDO stays CDO");
    let Value::Delegate(Some(repointed)) = get(&vm2, actor2, "Cb") else {
        panic!("expected delegate");
    };
    assert_eq!(repointed.object, Some(actor2), "CDO delegate re-points to NewActor");
    assert_eq!(get(&vm2, cdo, "Cb"), cdo_del, "CDO itself unchanged");

    // 3. Non-component sub-object without CPF_NEED_CTOR_LINK stays shared; with CPF_NEED_CTOR_LINK is copied.
    let mut x = fx(true);
    let plain = make(&mut x.vm, "Core.Object", "PlainThing", Some(x.template));
    let inst = make(&mut x.vm, "Core.Object", "InstThing", Some(x.template));
    set(&mut x.vm, x.template, "Plain", obj(plain));
    set(&mut x.vm, x.template, "InstancedPlain", obj(inst));
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert!(pairs.iter().all(|p| p.0 != plain), "plain non-component stays shared");
    let inst_copy = pairs.iter().find(|p| p.0 == inst).map(|p| p.1).expect("CPF_NEED_CTOR_LINK copied");
    assert_ne!(inst_copy, inst);
    assert_eq!(x.vm.space.heap.get(inst_copy).unwrap().outer, Some(actor));
    assert_eq!(get(&x.vm, actor, "Plain"), obj(plain));
    assert_eq!(get(&x.vm, actor, "InstancedPlain"), obj(inst_copy));

    // 4. Parent-CDO component with no template sub-object stays shared (gaps section 2.6).
    let mut x = fx(true);
    let parent = make(&mut x.vm, "Test.ToyActor", "Default__ToyParent", None);
    let inherited = make(&mut x.vm, "Test.ToyComponent", "CompInherited", Some(parent));
    set(&mut x.vm, x.template, "Other", obj(inherited));
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert!(pairs.iter().all(|p| p.0 != inherited));
    assert_eq!(get(&x.vm, actor, "Other"), obj(inherited));
}

/// Ownership is by handle, never by name (review r2 of #435, item 3): a component owned by another object of the
/// same name and class (another package's archetype of the same path) is not the template's, and stays shared.
#[test]
fn ownership_is_by_handle_not_by_name() {
    let mut x = fx(true);
    let twin = make(&mut x.vm, "Test.ToyActor", "ToyArchetype", None);
    let twins = make(&mut x.vm, "Test.ToyComponent", "CompTwin", Some(twin));
    set(&mut x.vm, x.template, "Other", obj(twins));
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert!(pairs.iter().all(|p| p.0 != twins), "the twin's component is not the template's");
    assert_eq!(get(&x.vm, actor, "Other"), obj(twins));
}

/// Gaps section 2.5: nested components (depth 1 and depth 2, even when discovered before their parent component)
/// are copied in parent-before-child order with `Outer` set to their copied parent, and all references re-pointed.
#[test]
fn nested_components_are_copied_outered_to_their_copied_parent() {
    for depth in [1, 2] {
        let mut x = fx(true);
        let nested1 = make(&mut x.vm, "Test.ToyComponent", "NestedComp", Some(x.a));
        let leaf = if depth == 2 {
            make(&mut x.vm, "Test.ToyComponent", "DeeperComp", Some(nested1))
        } else {
            nested1
        };
        // `Comp` (the first slot) names the deepest nested component before `CompA` is reached in `Components`.
        set(&mut x.vm, x.template, "Comp", obj(leaf));
        let actor = x.actor();
        let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
        let copy_of = |o: ObjRef| pairs.iter().find(|p| p.0 == o).map(|p| p.1).expect("copied");
        let ca = copy_of(x.a);
        let cn1 = copy_of(nested1);
        let cleaf = copy_of(leaf);
        assert_eq!(x.vm.space.heap.get(ca).unwrap().outer, Some(actor));
        assert_eq!(x.vm.space.heap.get(cn1).unwrap().outer, Some(ca));
        if depth == 2 {
            assert_eq!(x.vm.space.heap.get(cleaf).unwrap().outer, Some(cn1));
        }
        assert_eq!(get(&x.vm, actor, "Comp"), obj(cleaf));
        assert_eq!(get(&x.vm, x.template, "Comp"), obj(leaf), "template unchanged");
    }
    // A nested non-component without CPF_NEED_CTOR_LINK inside a component stays shared (gaps 2.4 & 2.5).
    let mut x = fx(true);
    let nested_plain = make(&mut x.vm, "Core.Object", "NestedThing", Some(x.a));
    set(&mut x.vm, x.a, "Thing", obj(nested_plain));
    let actor = x.actor();
    let pairs = instance_components(&mut x.vm, x.template, actor).unwrap();
    assert!(pairs.iter().all(|p| p.0 != nested_plain));
    let ca = pairs.iter().find(|p| p.0 == x.a).map(|p| p.1).unwrap();
    assert_eq!(get(&x.vm, ca, "Thing"), obj(nested_plain));
}

/// A template component whose properties are not loaded (a stand-in with no slots) is refused `NotPorted` (host
/// residency boundary, gaps section 2.1), never copied as an object with no slots.
#[test]
fn a_component_stand_in_is_refused() {
    let mut x = fx(true);
    let class = x.vm.find_class("Test.ToyComponent").unwrap();
    let stand_in = x.vm.space.alloc_stand_in(class, "CompStandIn", Origin::Resource { package: 0, index: 1 }).unwrap();
    x.vm.space.heap.get_mut(stand_in).unwrap().outer = Some(x.template);
    let components = Value::Array(Rc::new(vec![obj(x.a), obj(x.b), obj(stand_in)]));
    set(&mut x.vm, x.template, "Components", components);
    refused_ported(plan_components(&mut x.vm, x.template).unwrap_err(), "not loaded");
}

#[test]
fn collect_holder_refs_and_needs_repoint_propagate_layout_and_stale_errors() {
    let mut x = fx(true);

    // 1. collect_holder_refs on a holder whose class is declared-only (no layout) propagates VmError::Script.
    let undeclared_cls = x.vm.space.classes.declare("Test.DeclaredOnlyHolder").unwrap();
    let holder = make(&mut x.vm, "Core.Object", "Holder_0", None);
    x.vm.space.heap.get_mut(holder).unwrap().class = undeclared_cls;
    let mut out = Vec::new();
    let err = super::collect_holder_refs(&x.vm, holder, &mut out).unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("class layout missing")),
        "expected class layout missing Script error, got {err:?}"
    );

    // 2. needs_repoint & repoint on a delegate referencing a freed (stale) object propagate HeapError::Stale.
    let actor = x.actor();
    let actor_cls = x.vm.space.heap.get(actor).unwrap().class;
    let target = make(&mut x.vm, "Core.Object", "StaleTarget", None);
    let fn_name = x.vm.space.names.intern("OnEvent");
    x.vm.space.free(target).unwrap();
    let stale_del = Value::Delegate(Some(DelegateValue {
        object: Some(target),
        function: fn_name,
    }));
    let err = super::needs_repoint(&x.vm, &stale_del, &[], actor_cls, actor_cls).unwrap_err();
    assert!(
        matches!(err, VmError::Heap(ow_object::heap::HeapError::Stale(o)) if o == target),
        "expected HeapError::Stale from needs_repoint, got {err:?}"
    );
    let err = super::repoint(&x.vm, &stale_del, &[], actor, actor_cls, actor, actor_cls).unwrap_err();
    assert!(
        matches!(err, VmError::Heap(ow_object::heap::HeapError::Stale(o)) if o == target),
        "expected HeapError::Stale from repoint, got {err:?}"
    );
}

/// Hardening:
/// 1. `ArrayProperty` carrying outer `CPF_NEED_CTOR_LINK` (as every cooked UE3 dynamic array does) with `inner_flags == 0`
///    leaves non-component sub-objects shared, while `inner_flags` carrying `CPF_NEED_CTOR_LINK` instances them.
/// 2. `apply_plan` stages all repoints before writing any slot, so a stale delegate on a copied component frees the
///    copies without leaving `actor` holding dangling references to the freed copies.
#[test]
fn array_property_uses_inner_flags_and_apply_plan_repoints_atomically() {
    let mut x = fx(true);
    let obj_cls = x.vm.space.classes.by_path("Core.Object").unwrap();
    let actor_cls = x.vm.space.classes.by_path("Test.ToyActor").unwrap();
    let arr_holder_cls = x
        .vm
        .space
        .classes
        .define(
            "Test.ArrayFlagActor",
            Some(actor_cls),
            vec![
                PropertyDecl::new(
                    x.vm.space.names.intern("PlainObjArray"),
                    PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
                )
                .with_flags(CPF_NEED_CTOR_LINK),
                PropertyDecl::new(
                    x.vm.space.names.intern("InstancedObjArray"),
                    PropKind::Array(Box::new(PropKind::Object { class: obj_cls })),
                )
                .with_flags(CPF_NEED_CTOR_LINK)
                .with_inner_flags(CPF_NEED_CTOR_LINK),
            ],
        )
        .unwrap();
    let tmpl = x.vm.space.alloc(arr_holder_cls, "ArrTmpl", None, Origin::Runtime).unwrap();
    let plain_sub = make(&mut x.vm, "Core.Object", "PlainSub", Some(tmpl));
    let inst_sub = make(&mut x.vm, "Core.Object", "InstSub", Some(tmpl));
    set(&mut x.vm, tmpl, "PlainObjArray", Value::Array(Rc::new(vec![obj(plain_sub)])));
    set(&mut x.vm, tmpl, "InstancedObjArray", Value::Array(Rc::new(vec![obj(inst_sub)])));

    let spawned = x.vm.space.alloc(arr_holder_cls, "ArrSpawned", None, Origin::Runtime).unwrap();
    x.vm.space.heap.get_mut(spawned).unwrap().slots = x.vm.space.heap.get(tmpl).unwrap().slots.clone();
    let pairs = instance_components(&mut x.vm, tmpl, spawned).unwrap();
    assert_eq!(pairs.len(), 1, "only inner_flags CPF_NEED_CTOR_LINK sub-object is copied");
    assert_eq!(pairs[0].0, inst_sub);
    assert_eq!(get(&x.vm, spawned, "PlainObjArray"), Value::Array(Rc::new(vec![obj(plain_sub)])));
    assert_eq!(get(&x.vm, spawned, "InstancedObjArray"), Value::Array(Rc::new(vec![obj(pairs[0].1)])));

    // 2. Atomic repoint failure in apply_plan leaves actor slots untouched when a copy holds a stale delegate.
    let mut x = fx(true);
    let comp_cls = x.vm.space.classes.by_path("Test.ToyComponent").unwrap();
    let stale_comp_cls = x
        .vm
        .space
        .classes
        .define(
            "Test.StaleDelComponent",
            Some(comp_cls),
            vec![PropertyDecl::new(x.vm.space.names.intern("BadCb"), PropKind::Delegate)],
        )
        .unwrap();
    let bad_comp = x.vm.space.alloc(stale_comp_cls, "BadComp", Some(x.template), Origin::Runtime).unwrap();
    let victim = make(&mut x.vm, "Core.Object", "Victim", None);
    let fn_name = x.vm.space.names.intern("OnBad");
    set(&mut x.vm, x.template, "Components", Value::Array(Rc::new(vec![obj(x.a), obj(bad_comp)])));
    let plan = plan_components(&mut x.vm, x.template).unwrap();
    // Free `victim` first, then plant the stale delegate directly in `bad_comp`'s slot (bypassing free's ref-scrub).
    x.vm.space.free(victim).unwrap();
    let bad_cb_prop = x.vm.space.prop(stale_comp_cls, "BadCb").unwrap();
    x.vm.space.heap.get_mut(bad_comp).unwrap().slots[bad_cb_prop.slot as usize] =
        Value::Delegate(Some(DelegateValue { object: Some(victim), function: fn_name }));

    let actor = x.actor();
    let before_slots = x.vm.space.heap.get(actor).unwrap().slots.clone();
    let before_len = x.vm.space.heap.len();
    let err = super::apply_plan(&mut x.vm, &plan, actor).unwrap_err();
    assert!(
        matches!(err, VmError::Heap(ow_object::heap::HeapError::Stale(o)) if o == victim),
        "expected HeapError::Stale, got {err:?}"
    );
    assert_eq!(x.vm.space.heap.len(), before_len, "copies freed on repoint failure");
    assert_eq!(
        x.vm.space.heap.get(actor).unwrap().slots,
        before_slots,
        "actor slots must remain untouched on repoint failure"
    );
}

/// Skip-guard hardening (#976): direct and cooked-archetype-inherited decode skips on a template's reference-bearing
/// `Components` property refuse write-free with `Missing::NotRead` in `plan_components`, while a clean whole-slot
/// override clears ancestor taint.
#[test]
fn decode_skipped_component_property_refuses_write_free() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    let mut t = ScriptToy::with_imports(&["Class", "ObjectProperty", "ArrayProperty"]);
    let object = t.class("Object", 0);
    let actor = t.class("Actor", object);
    let comp_elem = t.prop("Object", 0, "CompElem", 0, object);
    t.prop("Array", actor, "Components", 0, comp_elem);

    let mut bad = ints(&[0]);
    bad.extend_from_slice(&t.p.str_tag("Components", "bad-type"));
    bad.extend_from_slice(&t.none);
    let skipped = t.p.add_export(actor, "SkippedActorTpl", bad);
    let mut inh_pl = ints(&[0]);
    inh_pl.extend_from_slice(&t.none);
    let mut inh_exp = Export::new(actor, "InheritedSkippedActorTpl", inh_pl);
    inh_exp.archetype = skipped;
    t.p.add_export_with(inh_exp);
    let mut clean_pl = ints(&[0]);
    clean_pl.extend_from_slice(&t.p.tag("Components", "ArrayProperty", &0u32.to_le_bytes()));
    clean_pl.extend_from_slice(&t.none);
    let mut clean_exp = Export::new(actor, "CleanOverrideActorTpl", clean_pl);
    clean_exp.archetype = skipped;
    t.p.add_export_with(clean_exp);

    let bytes = t.build();
    let dir = std::env::temp_dir().join(format!("ow-world-inst-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let _actor_cls = vm.find_class("Engine.Actor").unwrap();
    let tpl_d = vm.defs.find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.SkippedActorTpl").unwrap()).unwrap().unwrap();
    let tpl_i = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.InheritedSkippedActorTpl").unwrap())
        .unwrap()
        .unwrap();
    let tpl_clean = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.CleanOverrideActorTpl").unwrap())
        .unwrap()
        .unwrap();

    for tpl in [tpl_d, tpl_i] {
        let before = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
        match plan_components(&mut vm, tpl).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains("Components"), "{ny:?}");
            }
            other => panic!("expected NotRead on skipped Components, got {other:?}"),
        }
        assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), before);
    }
    // Clean whole-slot override clears ancestor taint (delegating directly to DefStore::is_skipped_or_inherited).
    assert!(plan_components(&mut vm, tpl_clean).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression for Runner R JOB 181 (`L9 phaselock_enemy` `Spawn`):
/// 1. A component sub-object carrying decode-skipped non-instanced properties (a non-reference nested struct like
///    `Zone { Bounds: ToyBounds, Index: int }`, a scalar `array<int>`, a plain non-component `ObjectProperty` without
///    `CPF_NEED_CTOR_LINK`, a container struct with only a plain non-component `ObjectProperty`, and a `CPF_NATIVE`
///    struct holding an object field) must NOT block `plan_components` / `instance_components` (both direct and
///    inherited from the component CDO), and the copied component must retain its skipped-decode taint via
///    `DefStore::inherit_skipped_taints`.
/// 2. Genuine subobject-bearing decode-skipped properties (a component property, a `CPF_NEED_CTOR_LINK` object
///    property, a `CPF_NEED_CTOR_LINK`-inner array, or a struct containing a component/delegate field) STILL refuse
///    with `Missing::NotRead` (and template-level refusals stay write-free and load-free).
#[test]
fn decode_skipped_non_instanced_component_props_succeed_while_subobject_bearing_props_still_refuse() {
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::reflect::{toy_array_of, toy_struct};
    use ow_package::testkit::script::ScriptToy;
    use ow_package::testkit::{Export, ints};

    use super::{CPF_COMPONENT, CPF_NATIVE};

    let core_bytes = {
        let mut t = ScriptToy::with_imports(&["Class"]);
        let object = t.class("Object", 0);
        t.class("Component", object);
        t.build()
    };

    let engine_bytes = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "ScriptStruct",
            "IntProperty",
            "FloatProperty",
            "ObjectProperty",
            "ComponentProperty",
            "DelegateProperty",
            "ArrayProperty",
            "StructProperty",
        ]);
        let core = t.p.add_import("Core", "Package", 0, "Core");
        let object = t.p.add_import("Core", "Class", core, "Object");
        let component = t.p.add_import("Core", "Class", core, "Component");

        let asset = t.class("ToyAsset", object);
        let toy_comp = t.class("ToyZoneComponent", component);

        // Non-reference nested struct: ToyZone { Bounds: ToyBounds { MinX: float }, Index: int }
        let toy_bounds = toy_struct(&mut t, toy_comp, "ToyBounds", None);
        t.prop("Float", toy_bounds, "MinX", 0, 0);
        let toy_zone = toy_struct(&mut t, toy_comp, "ToyZone", None);
        t.prop("Struct", toy_zone, "Bounds", 0, toy_bounds);
        t.prop("Int", toy_zone, "Index", 0, 0);

        // Container struct holding only a plain non-component ObjectProperty (outer CPF_NEED_CTOR_LINK does not make
        // the inner plain object field instanced).
        let toy_meta = toy_struct(&mut t, toy_comp, "ToyMeta", None);
        t.prop("Object", toy_meta, "Asset", 0, asset);
        t.prop("Int", toy_meta, "Tag", 0, 0);

        // Native-only struct holding an Object field (Pass 2 skips CPF_NATIVE structs).
        let toy_native = toy_struct(&mut t, toy_comp, "ToyNativeBox", None);
        t.prop("Object", toy_native, "Owner", 0, object);

        // Reference-bearing struct holding a component field (must still refuse when skipped).
        let toy_comp_box = toy_struct(&mut t, toy_comp, "ToyCompBox", None);
        t.prop("Component", toy_comp_box, "SubComp", CPF_COMPONENT, toy_comp);

        // Reference-bearing struct holding a delegate field (must still refuse when skipped).
        let toy_del_box = toy_struct(&mut t, toy_comp, "ToyDelBox", None);
        t.prop("Delegate", toy_del_box, "OnTick", 0, 0);

        // Non-instanced properties on ToyZoneComponent:
        t.prop("Struct", toy_comp, "LastZone", 0x2002, toy_zone);
        toy_array_of(&mut t, toy_comp, "Numbers", "Int", 0);
        t.prop("Object", toy_comp, "PlainAsset", 0, asset);
        t.prop("Struct", toy_comp, "Meta", CPF_NEED_CTOR_LINK, toy_meta);
        t.prop("Struct", toy_comp, "NativeBox", CPF_NATIVE | 0x2002, toy_native);

        // Instanced / subobject-bearing properties on ToyZoneComponent:
        t.prop("Component", toy_comp, "ChildComp", CPF_COMPONENT, toy_comp);
        t.prop("Object", toy_comp, "InstancedAsset", CPF_NEED_CTOR_LINK, asset);
        let inst_elem = t.prop("Object", 0, "InstElem", CPF_NEED_CTOR_LINK, asset);
        t.prop("Array", toy_comp, "InstancedAssets", CPF_NEED_CTOR_LINK, inst_elem);
        t.prop("Struct", toy_comp, "CompBox", 0, toy_comp_box);
        t.prop("Struct", toy_comp, "DelBox", 0, toy_del_box);

        // Default__ToyZoneComponent carries skipped tags on all five non-instanced properties so ToyComp0 inherits
        // every taint from its class default object (matching cooked Default__WillowAIComponent -> WillowAIComponent0).
        let mut cdo_pl = ints(&[0]);
        for name in ["LastZone", "Numbers", "PlainAsset", "Meta", "NativeBox"] {
            cdo_pl.extend_from_slice(&t.p.str_tag(name, "bad-type"));
        }
        cdo_pl.extend_from_slice(&t.none);
        t.p.add_export(toy_comp, "Default__ToyZoneComponent", cdo_pl);

        // Actor template owning ToyComp0 (inherits the non-instanced decode skips from Default__ToyZoneComponent).
        let actor = t.class("ToyMindActor", object);
        t.prop("Component", actor, "ZoneComp", CPF_COMPONENT, toy_comp);
        t.prop("Struct", actor, "ActorCompBox", 0, toy_comp_box);
        t.prop("Struct", actor, "ActorDelBox", 0, toy_del_box);
        let actor_inst_elem = t.prop("Object", 0, "ActorInstElem", CPF_NEED_CTOR_LINK, asset);
        t.prop("Array", actor, "ActorInstancedAssets", CPF_NEED_CTOR_LINK, actor_inst_elem);

        // Pre-allocate actor template export index: comp export needs template as outer, and template references comp.
        // Build clean actor template first with placeholder, or add component after with template as outer?
        // Export indices are 1-based; compute the next two indices cleanly.
        let tpl_idx = t.p.next_export();
        let comp_idx = tpl_idx + 1;

        let mut tpl_pl = ints(&[0]);
        tpl_pl.extend_from_slice(&t.p.tag("ZoneComp", "ObjectProperty", &comp_idx.to_le_bytes()));
        tpl_pl.extend_from_slice(&t.none);
        let made_tpl = t.p.add_export(actor, "GoodMindTpl", tpl_pl);
        assert_eq!(made_tpl, tpl_idx);

        let mut comp_pl = ints(&[0, 0]);
        comp_pl.extend_from_slice(&t.none);
        let mut comp_exp = Export::new(toy_comp, "ToyComp0", comp_pl);
        comp_exp.outer = tpl_idx;
        let made_comp = t.p.add_export_with(comp_exp);
        assert_eq!(made_comp, comp_idx);

        // Templates / sub-objects with genuinely subobject-bearing skipped properties:
        for (tpl_name, bad_prop) in [
            ("BadActorCompBoxTpl", "ActorCompBox"),
            ("BadActorDelBoxTpl", "ActorDelBox"),
            ("BadActorInstArrTpl", "ActorInstancedAssets"),
        ] {
            let mut pl = ints(&[0]);
            pl.extend_from_slice(&t.p.str_tag(bad_prop, "bad-type"));
            pl.extend_from_slice(&t.none);
            t.p.add_export(actor, tpl_name, pl);
        }

        for (tpl_name, comp_name, bad_prop) in [
            ("BadSubChildCompTpl", "BadChildComp0", "ChildComp"),
            ("BadSubInstAssetTpl", "BadInstAsset0", "InstancedAsset"),
            ("BadSubInstArrTpl", "BadInstArr0", "InstancedAssets"),
            ("BadSubCompBoxTpl", "BadCompBox0", "CompBox"),
            ("BadSubDelBoxTpl", "BadDelBox0", "DelBox"),
        ] {
            let t_idx = t.p.next_export();
            let c_idx = t_idx + 1;
            let mut pl = ints(&[0]);
            pl.extend_from_slice(&t.p.tag("ZoneComp", "ObjectProperty", &c_idx.to_le_bytes()));
            pl.extend_from_slice(&t.none);
            assert_eq!(t.p.add_export(actor, tpl_name, pl), t_idx);

            let mut c_pl = ints(&[0, 0]);
            c_pl.extend_from_slice(&t.p.str_tag(bad_prop, "bad-type"));
            c_pl.extend_from_slice(&t.none);
            let mut c_exp = Export::new(toy_comp, comp_name, c_pl);
            c_exp.outer = t_idx;
            assert_eq!(t.p.add_export_with(c_exp), c_idx);
        }

        t.build()
    };

    let dir = std::env::temp_dir().join(format!("ow-world-inst-nonref-skip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Core.upk", &core_bytes), ("Engine.upk", &engine_bytes)],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let actor_cls = vm.find_class("Engine.ToyMindActor").unwrap();
    let comp_cls = vm.find_class("Engine.ToyZoneComponent").unwrap();

    // 1. GoodMindTpl: ToyComp0 inherits decode-skipped LastZone, Numbers, PlainAsset, Meta, and NativeBox.
    //    plan_components and instance_components succeed, copy ToyComp0, repoint ZoneComp, and preserve all taints.
    let good_tpl = vm
        .defs
        .find(&mut vm.space, &ow_core::ObjectPath::parse("Engine.GoodMindTpl").unwrap())
        .unwrap()
        .unwrap();
    let spawned = vm.instantiate(actor_cls, "").unwrap();
    vm.space.heap.get_mut(spawned).unwrap().slots = vm.space.heap.get(good_tpl).unwrap().slots.clone();
    let pairs = instance_components(&mut vm, good_tpl, spawned).unwrap();
    assert_eq!(pairs.len(), 1, "ToyComp0 should be instanced cleanly");
    let (orig_comp, copy_comp) = pairs[0];
    assert_ne!(orig_comp, copy_comp);
    assert_eq!(vm.space.heap.get(copy_comp).unwrap().outer, Some(spawned));
    assert_eq!(get(&vm, spawned, "ZoneComp"), obj(copy_comp));
    for skipped_prop in ["LastZone", "Numbers", "PlainAsset", "Meta", "NativeBox"] {
        let p = vm.space.prop(comp_cls, skipped_prop).unwrap();
        assert!(
            vm.defs.is_skipped_or_inherited(&vm.space, orig_comp, p),
            "expected {skipped_prop} taint on original component"
        );
        assert!(
            vm.defs.is_skipped_or_inherited(&vm.space, copy_comp, p),
            "expected {skipped_prop} taint inherited onto copied component"
        );
    }

    // 2. Template-level skipped subobject-bearing properties refuse write-free and load-free with Missing::NotRead.
    for (tpl_name, bad_prop) in [
        ("Engine.BadActorCompBoxTpl", "ActorCompBox"),
        ("Engine.BadActorDelBoxTpl", "ActorDelBox"),
        ("Engine.BadActorInstArrTpl", "ActorInstancedAssets"),
    ] {
        let tpl = vm
            .defs
            .find(&mut vm.space, &ow_core::ObjectPath::parse(tpl_name).unwrap())
            .unwrap()
            .unwrap();
        let before = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
        match plan_components(&mut vm, tpl).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains(bad_prop), "{tpl_name}: {ny:?}");
            }
            other => panic!("{tpl_name}: expected NotRead on {bad_prop}, got {other:?}"),
        }
        assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), before);
    }

    // 3. Component-level skipped subobject-bearing properties still refuse with Missing::NotRead (allocating no
    //    copies, and write-free / load-free once the component is resident).
    for (tpl_name, bad_prop) in [
        ("Engine.BadSubChildCompTpl", "ChildComp"),
        ("Engine.BadSubInstAssetTpl", "InstancedAsset"),
        ("Engine.BadSubInstArrTpl", "InstancedAssets"),
        ("Engine.BadSubCompBoxTpl", "CompBox"),
        ("Engine.BadSubDelBoxTpl", "DelBox"),
    ] {
        let tpl = vm
            .defs
            .find(&mut vm.space, &ow_core::ObjectPath::parse(tpl_name).unwrap())
            .unwrap()
            .unwrap();
        let before_len = vm.space.heap.len();
        match plan_components(&mut vm, tpl).unwrap_err() {
            VmError::NotYet(ny) => {
                assert_eq!(ny.missing, Missing::NotRead);
                assert!(ny.what.contains(bad_prop), "{tpl_name}: {ny:?}");
            }
            other => panic!("{tpl_name}: expected NotRead on {bad_prop}, got {other:?}"),
        }
        assert_eq!(vm.space.heap.len(), before_len, "{tpl_name}: refusal must allocate nothing");
        // Re-running once the component is resident is strictly write-free and load-free.
        let before = (vm.space.heap.committed_writes(), vm.defs.load_transitions());
        assert!(matches!(plan_components(&mut vm, tpl), Err(VmError::NotYet(ny)) if ny.missing == Missing::NotRead));
        assert_eq!((vm.space.heap.committed_writes(), vm.defs.load_transitions()), before);
    }

    let _ = std::fs::remove_dir_all(&dir);
}
