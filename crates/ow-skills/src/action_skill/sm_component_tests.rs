//! Tests of `GearboxPawn.GetSMComponent` (NATIVE_SPECIAL_MOVE_COMPONENT.md; lane FIX-GETSMCOMPONENT) on invented
//! classes and objects (AGENTS.md rule 9), in both parity modes.

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;

use super::{GET_SM_COMPONENT, Pack, register_get_sm_component};

/// A VM with `Core.Object`, a `Test.GearboxPawn` (its `SMComponent`, an object) and a `Test.SpecialMoveComponent`, the
/// native declared on the pawn class under its key, and the bindings of `mode`.
fn vm(mode: ParityMode) -> (Vm, FuncId) {
    let mut space = ObjectSpace::new();
    let object = space.classes.define("Core.Object", None, vec![]).unwrap();
    let sm = PropertyDecl::new(space.names.intern("SMComponent"), PropKind::Object { class: object });
    let pawn = space.classes.define("Test.GearboxPawn", Some(object), vec![sm]).unwrap();
    space.classes.define("Test.SpecialMoveComponent", Some(object), vec![]).unwrap();
    let mut vm = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let path = ObjectPath::parse("Test.GearboxPawn.GetSMComponent").unwrap();
    let ret = PropertyDecl::new(vm.space.names.intern("ReturnValue"), PropKind::Object { class: object })
        .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT | PropertyDecl::RETURN);
    let f = vm
        .declare_function(FunctionDecl::native(path, GET_SM_COMPONENT).with_owner(pawn).with_params(vec![ret]))
        .unwrap();
    vm.audit_native_shadows();
    register_get_sm_component(&mut vm).unwrap();
    assert!(vm.native_shadows().is_empty());
    (vm, f)
}

fn make(vm: &mut Vm, class: &str, name: &str, outer: Option<ObjRef>) -> ObjRef {
    let c = vm.find_class(class).unwrap();
    vm.space.alloc(c, name, outer, Origin::Runtime).unwrap()
}

fn set_component(vm: &mut Vm, pawn: ObjRef, component: Option<ObjRef>) {
    let class = vm.space.heap.get(pawn).unwrap().class;
    let p = vm.space.prop(class, "SMComponent").unwrap();
    vm.space.write(pawn, PropAddr::scalar(p), Value::Object(component)).unwrap();
}

/// `SMComponent` is returned verbatim: `None` -> `None`, pawn's own component -> that component, and a component
/// whose outer is another object (e.g. a class default / archetype) -> that component too without raising `NotRead`
/// (NATIVE_MAYA_SKILL_TREE_GAPS.md §4.1).
#[test]
fn get_sm_component_reads_the_pawn_s_component_unconditionally() {
    let (mut vm, f) = vm(ParityMode::Off);
    let pawn = make(&mut vm, "Test.GearboxPawn", "Maya", None);
    let call = |vm: &mut Vm, pawn: ObjRef| -> Result<Value, VmError> { Ok(vm.call(f, Some(pawn), vec![])?.ret) };
    assert_eq!(call(&mut vm, pawn).unwrap(), Value::Object(None), "no component");
    let own = make(&mut vm, "Test.SpecialMoveComponent", "SpecialMoveComponent0", Some(pawn));
    set_component(&mut vm, pawn, Some(own));
    assert_eq!(call(&mut vm, pawn).unwrap(), Value::Object(Some(own)));
    assert_eq!(call(&mut vm, pawn).unwrap(), Value::Object(Some(own)), "the same one on every call");
    let template = make(&mut vm, "Test.GearboxPawn", "Default__GearboxPawn", None);
    let shared = make(&mut vm, "Test.SpecialMoveComponent", "SpecialMoveComponent0", Some(template));
    let other = make(&mut vm, "Test.GearboxPawn", "Other", None);
    set_component(&mut vm, other, Some(shared));
    assert_eq!(
        call(&mut vm, other).unwrap(),
        Value::Object(Some(shared)),
        "foreign-outer component returned verbatim"
    );
}

/// Reference: the C++ has no stand-in, so the native stays unbound (R3).
#[test]
fn get_sm_component_is_unbound_in_reference_mode() {
    let (vm, _) = vm(ParityMode::Reference);
    assert!(!vm.has_native(GET_SM_COMPONENT));
    let (vm, _) = vm_off();
    assert!(vm.has_native(GET_SM_COMPONENT));
}

fn vm_off() -> (Vm, FuncId) {
    vm(ParityMode::Off)
}

/// Lane IMPL-COMBAT-SPECIAL-MOVE-WIRING: `register_get_sm_component` and `action_skill::Pack` are idempotent in
/// either order (zero duplicate error, zero shadow), while an external binding still fails with `DuplicateNative`.
#[test]
fn get_sm_component_registration_is_idempotent_in_both_orders_and_rejects_external_duplicate() {
    // Order 1: standalone first, then Pack.
    let (mut vm1, _) = vm(ParityMode::Off);
    Pack.register(&mut vm1).unwrap();
    assert!(vm1.native_shadows().is_empty(), "shadows: {:?}", vm1.native_shadows());
    assert!(vm1.has_native(GET_SM_COMPONENT));

    // Order 2: Pack first, then standalone.
    let mut space = ObjectSpace::new();
    space.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm2 = Vm::new(space, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    Pack.register(&mut vm2).unwrap();
    register_get_sm_component(&mut vm2).unwrap();
    assert!(vm2.has_native(GET_SM_COMPONENT));
    assert!(vm2.native_shadows().is_empty());

    // External binding before standalone registration still fails cleanly.
    let mut space3 = ObjectSpace::new();
    space3.classes.define("Core.Object", None, vec![]).unwrap();
    let mut vm3 = Vm::new(space3, DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    vm3.register_native(GET_SM_COMPONENT, Rc::new(|_| Ok(Value::Object(None)))).unwrap();
    assert!(matches!(register_get_sm_component(&mut vm3), Err(VmError::Registration { .. })));

    // Reference mode stays unbound across both standalone and Pack.
    let (mut vm_ref, _) = vm(ParityMode::Reference);
    Pack.register(&mut vm_ref).unwrap();
    register_get_sm_component(&mut vm_ref).unwrap();
    assert!(!vm_ref.has_native(GET_SM_COMPONENT));
}

#[test]
fn get_sm_component_rejects_static_array_declaration_write_free() {
    let (mut vm, f) = vm_off();
    let obj_cls = vm.space.classes.by_path("Core.Object").unwrap();
    let mut sm_decl = PropertyDecl::new(
        vm.space.names.intern("SMComponent"),
        PropKind::Object { class: obj_cls },
    );
    sm_decl.array_dim = 2;
    let bad_cls = vm
        .space
        .classes
        .define("Test.StaticSMPawn", Some(obj_cls), vec![sm_decl])
        .unwrap();
    let pawn = vm.space.alloc(bad_cls, "BadPawn", None, Origin::Runtime).unwrap();
    let before = vm.space.heap.committed_writes();
    match vm.call(f, Some(pawn), vec![]) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("SMComponent"), "{message}"),
        other => panic!("expected VmError::Script for static-array SMComponent, got {other:?}"),
    }
    assert_eq!(vm.space.heap.committed_writes(), before, "static-array refusal must be write-free");
}
