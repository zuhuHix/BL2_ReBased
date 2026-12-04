//! NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (#833) section 1.3 and NATIVE_DIALOG.md (lines 265, 280) tests for
//! `WillowDialogGlobalsDefinition.TriggerTemplateEvent`, `StaticTriggerTemplateEvent`, and
//! `GearboxFramework.GearboxDialogComponent.TriggerEvent` on invented classes (AGENTS.md rule 9).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, NativePack, Vm};
use ow_vm::error::VmError;

use super::*;

struct Fx {
    vm: Vm,
    static_fn: FuncId,
    instance_fn: FuncId,
    trigger_event_fn: FuncId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn opt_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    let mut d = decl(vm, name, kind);
    d.flags |= PropertyDecl::OPTIONAL;
    d
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };

    let dmg_props = vec![decl(&mut vm, "DefaultTemplateGroup", o.clone())];
    let dlg_globals = vm.space.classes.define(DIALOG_GLOBALS_CLASS, Some(object), dmg_props).unwrap();
    // Base GearboxDialogManager declares scalar bool bEnabled; WillowDialogManager inherits it and adds a slot so
    // alloc_stand_in has short slots and residency rejects it as cold (review r1 of #837, item 4).
    let base_mgr_props = vec![decl(&mut vm, "bEnabled", PropKind::Bool)];
    let base_mgr = vm.space.classes.define(BASE_DIALOG_MANAGER_CLASS, Some(object), base_mgr_props).unwrap();
    let mgr_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    vm.space.classes.define(DIALOG_MANAGER_CLASS, Some(base_mgr), mgr_props).unwrap();
    let comp_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let dlg_comp = vm.space.classes.define(DIALOG_COMPONENT_CLASS, Some(object), comp_props).unwrap();
    let gdef_props = vec![decl(&mut vm, "Dialog", o.clone())];
    vm.space.classes.define("WillowGame.GlobalsDefinition", Some(object), gdef_props).unwrap();
    let globals_props = vec![
        decl(&mut vm, "TheGlobalsDefinition", o.clone()),
        decl(&mut vm, "TheDialogManager", o.clone()),
    ];
    vm.space.classes.define("WillowGame.WillowGlobals", Some(object), globals_props).unwrap();

    // Malformed variants (wrong kind or array_dim > 1).
    let arr_gdef = vec![decl(&mut vm, "TheGlobalsDefinition", o.clone()).with_array_dim(2), decl(&mut vm, "TheDialogManager", o.clone())];
    vm.space.classes.define("Test.ArrayGlobalsDef", Some(object), arr_gdef).unwrap();
    let bad_mgr = vec![decl(&mut vm, "TheGlobalsDefinition", o.clone()), decl(&mut vm, "TheDialogManager", PropKind::Int)];
    vm.space.classes.define("Test.IntDialogMgrGlobals", Some(object), bad_mgr).unwrap();
    let arr_dialog = vec![decl(&mut vm, "Dialog", o.clone()).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayDialogDef", Some(object), arr_dialog).unwrap();
    let arr_group = vec![decl(&mut vm, "DefaultTemplateGroup", o.clone()).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayGroupDialogGlobals", Some(dlg_globals), arr_group).unwrap();
    let arr_enabled = vec![decl(&mut vm, "bEnabled", PropKind::Bool).with_array_dim(2)];
    vm.space.classes.define("Test.ArrayEnabledDialogManager", Some(base_mgr), arr_enabled).unwrap();
    let int_enabled = vec![decl(&mut vm, "bEnabled", PropKind::Int)];
    vm.space.classes.define("Test.IntEnabledDialogManager", Some(base_mgr), int_enabled).unwrap();

    let params = |vm: &mut Vm| {
        vec![
            decl(vm, "EventTag", o.clone()),
            opt_decl(vm, "Instigator", o.clone()),
            opt_decl(vm, "Other", o.clone()),
            opt_decl(vm, "ObjectParameter", o.clone()),
        ]
    };
    let s_params = params(&mut vm);
    let mut s_decl = FunctionDecl::native(
        ObjectPath::parse(STATIC_TRIGGER_TEMPLATE_EVENT).unwrap(),
        "WillowDialogGlobalsDefinition.StaticTriggerTemplateEvent(object,object,object,object)",
    )
    .with_owner(dlg_globals)
    .with_params(s_params);
    s_decl.is_static = true;
    let static_fn = vm.declare_function(s_decl).unwrap();
    vm.declare_method(dlg_globals, "StaticTriggerTemplateEvent", None, static_fn).unwrap();

    let i_params = params(&mut vm);
    let i_decl = FunctionDecl::native(
        ObjectPath::parse(TRIGGER_TEMPLATE_EVENT).unwrap(),
        "WillowDialogGlobalsDefinition.TriggerTemplateEvent(object,object,object,object)",
    )
    .with_owner(dlg_globals)
    .with_params(i_params);
    let instance_fn = vm.declare_function(i_decl).unwrap();
    vm.declare_method(dlg_globals, "TriggerTemplateEvent", None, instance_fn).unwrap();

    let t_params = vec![
        decl(&mut vm, "EventTag", o.clone()),
        opt_decl(&mut vm, "Other", o.clone()),
        opt_decl(&mut vm, "ObjectParameter", o.clone()),
        opt_decl(&mut vm, "Reuse", o.clone()),
    ];
    let t_ret = decl(&mut vm, "ReturnValue", o);
    let t_decl = FunctionDecl::native(
        ObjectPath::parse(COMPONENT_TRIGGER_EVENT).unwrap(),
        "GearboxDialogComponent.TriggerEvent(object,object,object,object)",
    )
    .with_owner(dlg_comp)
    .with_params(t_params)
    .with_result(t_ret);
    let trigger_event_fn = vm.declare_function(t_decl).unwrap();
    vm.declare_method(dlg_comp, "TriggerEvent", None, trigger_event_fn).unwrap();

    Fx { vm, static_fn, instance_fn, trigger_event_fn }
}

fn fx() -> Fx {
    let mut x = fx_in(ParityMode::Off);
    register(&mut x.vm).unwrap();
    x
}

impl Fx {
    fn make(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc(c, "Toy", None, Origin::Runtime).unwrap()
    }
    fn lazy(&mut self, path: &str) -> ObjRef {
        let c = self.vm.space.classes.by_path(path).unwrap();
        self.vm.space.alloc_stand_in(c, "Lazy", Origin::Default { class: c }).unwrap()
    }
    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
    fn marks(&self) -> (u64, u64, u64, u64, usize) {
        let vm = &self.vm;
        (
            vm.space.heap.committed_writes(),
            vm.rng.draws(),
            vm.defs.load_transitions(),
            vm.class_code_loads(),
            vm.space.names.len(),
        )
    }
}

fn script<T: std::fmt::Debug>(r: Result<T, VmError>) {
    assert!(matches!(r, Err(VmError::Script { .. })), "expected VmError::Script, got {r:?}");
}

fn not_read<T: std::fmt::Debug>(r: Result<T, VmError>) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, Missing::NotRead, "{n}");
            n.what.to_string()
        }
        other => panic!("expected NotRead, got {other:?}"),
    }
}

#[test]
fn none_tag_and_missing_links_or_manager_are_exact_no_ops() {
    let mut x = fx();
    let tag = x.make("Core.Object");
    let group = x.make("Core.Object");
    let dlg = x.make(DIALOG_GLOBALS_CLASS);
    let other_obj = x.make("Core.Object");

    // 1. EventTag = None -> immediate no-op even with no WorldQuery / globals / unloaded receiver.
    let cold_dlg = x.lazy(DIALOG_GLOBALS_CLASS);
    let before = x.marks();
    x.vm.call(x.static_fn, None, vec![Value::Object(None)]).unwrap();
    x.vm.call(x.instance_fn, Some(cold_dlg), vec![Value::Object(None)]).unwrap();
    assert_eq!(x.marks(), before);

    // 2. No WorldQuery service -> StaticTriggerTemplateEvent and TriggerTemplateEvent (with group) are no-ops.
    x.set(dlg, "DefaultTemplateGroup", Value::Object(Some(group)));
    let before = x.marks();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);

    // 3. StaticTriggerTemplateEvent with missing TheGlobalsDefinition, missing Dialog, or non-Willow Dialog -> no-op.
    let q = ow_world::query::install(&mut x.vm).unwrap();
    let globals = x.make("WillowGame.WillowGlobals");
    let gdef = x.make("WillowGame.GlobalsDefinition");
    q.borrow_mut().set_globals(globals);
    let before = x.marks();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);

    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    let before = x.marks();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);

    x.set(gdef, "Dialog", Value::Object(Some(other_obj)));
    let before = x.marks();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);

    // 4. TriggerTemplateEvent with DefaultTemplateGroup = None -> no-op even when live WillowDialogManager exists.
    let mgr = x.make(DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(mgr)));
    x.set(dlg, "DefaultTemplateGroup", Value::Object(None));
    x.set(gdef, "Dialog", Value::Object(Some(dlg)));
    let before = x.marks();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);

    // 5. DefaultTemplateGroup set with TheDialogManager = None or non-WillowDialogManager -> exact no-op.
    x.set(dlg, "DefaultTemplateGroup", Value::Object(Some(group)));
    x.set(globals, "TheDialogManager", Value::Object(None));
    let before = x.marks();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);

    x.set(globals, "TheDialogManager", Value::Object(Some(other_obj)));
    let before = x.marks();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);
}

#[test]
fn live_dialog_manager_and_unloaded_objects_refuse_and_malformed_decls_are_script_errors() {
    let mut x = fx();
    let q = ow_world::query::install(&mut x.vm).unwrap();
    let tag = x.make("Core.Object");
    let group = x.make("Core.Object");
    let globals = x.make("WillowGame.WillowGlobals");
    let gdef = x.make("WillowGame.GlobalsDefinition");
    let dlg = x.make(DIALOG_GLOBALS_CLASS);
    let mgr = x.make(DIALOG_MANAGER_CLASS);
    x.set(dlg, "DefaultTemplateGroup", Value::Object(Some(group)));
    x.set(gdef, "Dialog", Value::Object(Some(dlg)));
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    x.set(globals, "TheDialogManager", Value::Object(Some(mgr)));
    q.borrow_mut().set_globals(globals);

    // Live WillowDialogManager + non-None DefaultTemplateGroup -> NotRead (hub ruling 2026-12-04-11), zero writes.
    let before = x.marks();
    assert_eq!(not_read(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))])), LIVE_DIALOG_MANAGER);
    assert_eq!(not_read(x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))])), LIVE_DIALOG_MANAGER);
    assert_eq!(x.marks(), before);

    // Non-resident globals, receiver, or TheDialogManager -> NotRead naming unloaded object (NOT LIVE_DIALOG_MANAGER).
    let cold_mgr = x.lazy(DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(cold_mgr)));
    let before = x.marks();
    let msg = not_read(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]));
    assert!(msg.contains("an object the store has not loaded"), "expected residency refusal, got {msg}");
    assert_ne!(msg, LIVE_DIALOG_MANAGER);
    assert_eq!(x.marks(), before);

    let cold_dlg = x.lazy(DIALOG_GLOBALS_CLASS);
    let before = x.marks();
    let msg = not_read(x.vm.call(x.instance_fn, Some(cold_dlg), vec![Value::Object(Some(tag))]));
    assert!(msg.contains("an object the store has not loaded"), "expected residency refusal, got {msg}");
    assert_eq!(x.marks(), before);

    let cold_globals = x.lazy("WillowGame.WillowGlobals");
    q.borrow_mut().set_globals(cold_globals);
    let before = x.marks();
    let msg_s = not_read(x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]));
    let msg_i = not_read(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]));
    assert!(msg_s.contains("an object the store has not loaded"), "{msg_s}");
    assert!(msg_i.contains("an object the store has not loaded"), "{msg_i}");
    assert_eq!(x.marks(), before);

    // Malformed declarations (array_dim > 1 or wrong kind) -> VmError::Script.
    let arr_g = x.make("Test.ArrayGlobalsDef");
    q.borrow_mut().set_globals(arr_g);
    script(x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]));

    let bad_mgr_g = x.make("Test.IntDialogMgrGlobals");
    q.borrow_mut().set_globals(bad_mgr_g);
    script(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]));

    let arr_def = x.make("Test.ArrayDialogDef");
    q.borrow_mut().set_globals(globals);
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(arr_def)));
    script(x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]));

    let arr_group_dlg = x.make("Test.ArrayGroupDialogGlobals");
    script(x.vm.call(x.instance_fn, Some(arr_group_dlg), vec![Value::Object(Some(tag))]));

    // Wrong receiver class or non-object EventTag -> VmError::Script.
    let plain = x.make("Core.Object");
    script(x.vm.call(x.instance_fn, Some(plain), vec![Value::Object(Some(tag))]));
    script(x.vm.call(x.static_fn, None, vec![Value::Int(7)]));
}

#[test]
fn component_trigger_event_no_ops_refusals_and_keep_existing() {
    let mut x = fx();
    let comp = x.make(DIALOG_COMPONENT_CLASS);
    let tag = x.make("Core.Object");
    let other_obj = x.make("Core.Object");

    // 1. EventTag = None (or Value::None) with valid optional object args -> exact no-op returning Object(None).
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(None)]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    let r = x
        .vm
        .call(
            x.trigger_event_fn,
            Some(comp),
            vec![Value::None, Value::Object(Some(other_obj)), Value::None, Value::Object(None)],
        )
        .unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    // 2. Absent WorldQuery -> exact no-op returning Object(None), zero writes/loads/draws/names.
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    // 3. WorldQuery with globals() == None, or TheDialogManager == None -> exact no-op returning Object(None).
    let q = ow_world::query::install(&mut x.vm).unwrap();
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    let globals = x.make("WillowGame.WillowGlobals");
    q.borrow_mut().set_globals(globals);
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    // 4. Resident GearboxDialogManager / WillowDialogManager with bEnabled == false -> exact no-op returning Object(None).
    let base_mgr = x.make(BASE_DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(base_mgr)));
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    let willow_mgr = x.make(DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(willow_mgr)));
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    // 5. Resident manager with bEnabled == true -> typed NotRead naming live GearboxDialogManager dispatch, zero writes.
    x.set(willow_mgr, "bEnabled", Value::Bool(true));
    let before = x.marks();
    assert_eq!(
        not_read(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))])),
        LIVE_COMPONENT_TRIGGER_EVENT
    );
    assert_eq!(x.marks(), before);

    // 6. Non-resident receiver, globals, or TheDialogManager -> typed NotRead (not LIVE_COMPONENT_TRIGGER_EVENT).
    let cold_comp = x.lazy(DIALOG_COMPONENT_CLASS);
    let before = x.marks();
    let msg = not_read(x.vm.call(x.trigger_event_fn, Some(cold_comp), vec![Value::Object(None)]));
    assert!(msg.contains("an object the store has not loaded"), "{msg}");
    assert_ne!(msg, LIVE_COMPONENT_TRIGGER_EVENT);
    assert_eq!(x.marks(), before);

    let cold_mgr = x.lazy(DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(cold_mgr)));
    let before = x.marks();
    let msg = not_read(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]));
    assert!(msg.contains("an object the store has not loaded"), "{msg}");
    assert_ne!(msg, LIVE_COMPONENT_TRIGGER_EVENT);
    assert_eq!(x.marks(), before);

    let cold_globals = x.lazy("WillowGame.WillowGlobals");
    q.borrow_mut().set_globals(cold_globals);
    let before = x.marks();
    let msg = not_read(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]));
    assert!(msg.contains("an object the store has not loaded"), "{msg}");
    assert_eq!(x.marks(), before);

    // 7. Malformed receiver, arguments, TheDialogManager class, or bEnabled declarations -> VmError::Script, zero writes.
    q.borrow_mut().set_globals(globals);
    x.set(globals, "TheDialogManager", Value::Object(Some(other_obj)));
    let before = x.marks();
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]));
    script(x.vm.call(x.trigger_event_fn, Some(other_obj), vec![Value::Object(None)]));
    script(x.vm.call(x.trigger_event_fn, None, vec![Value::Object(None)]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Int(7)]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(None), Value::Int(1)]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(None), Value::None, Value::Float(1.0)]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(None), Value::None, Value::None, Value::Bool(true)]));
    assert_eq!(x.marks(), before);

    let arr_mgr = x.make("Test.ArrayEnabledDialogManager");
    x.set(globals, "TheDialogManager", Value::Object(Some(arr_mgr)));
    let before = x.marks();
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]));
    assert_eq!(x.marks(), before);

    let int_mgr = x.make("Test.IntEnabledDialogManager");
    x.set(globals, "TheDialogManager", Value::Object(Some(int_mgr)));
    let before = x.marks();
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]));
    assert_eq!(x.marks(), before);

    let bad_mgr_g = x.make("Test.IntDialogMgrGlobals");
    q.borrow_mut().set_globals(bad_mgr_g);
    let before = x.marks();
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag))]));
    assert_eq!(x.marks(), before);

    // 8. Keep-existing: an earlier binding (such as ow-mission's MissionScript) is preserved by register().
    let mut pre = fx_in(ParityMode::Off);
    let sentinel = pre.make("Core.Object");
    bind_fn(&mut pre.vm, COMPONENT_TRIGGER_EVENT, move |_| Ok(Value::Object(Some(sentinel)))).unwrap();
    register(&mut pre.vm).unwrap();
    let pre_comp = pre.make(DIALOG_COMPONENT_CLASS);
    let r = pre
        .vm
        .call(pre.trigger_event_fn, Some(pre_comp), vec![Value::Object(None)])
        .unwrap();
    assert_eq!(r.ret, Value::Object(Some(sentinel)));

    // 9. Production wiring: ow_combat::hit::Pack binds TriggerEvent in Off without direct register().
    let mut pack_fx = fx_in(ParityMode::Off);
    assert!(!pack_fx.vm.is_bound(pack_fx.trigger_event_fn));
    crate::hit::Pack.register(&mut pack_fx.vm).unwrap();
    assert!(pack_fx.vm.is_bound(pack_fx.trigger_event_fn));
}

#[test]
fn reference_binds_nothing() {
    let mut x = fx_in(ParityMode::Reference);
    register(&mut x.vm).unwrap();
    assert!(!x.vm.is_bound(x.static_fn));
    assert!(!x.vm.is_bound(x.instance_fn));
    assert!(!x.vm.is_bound(x.trigger_event_fn));

    crate::hit::Pack.register(&mut x.vm).unwrap();
    assert!(!x.vm.is_bound(x.static_fn));
    assert!(!x.vm.is_bound(x.instance_fn));
    assert!(!x.vm.is_bound(x.trigger_event_fn));
}
