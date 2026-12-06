//! NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (#833) section 1.3 and NATIVE_DIALOG.md (lines 265, 280) tests for
//! `WillowDialogGlobalsDefinition.TriggerTemplateEvent`, `StaticTriggerTemplateEvent`, and
//! `GearboxFramework.GearboxDialogComponent.TriggerEvent` on invented classes (AGENTS.md rule 9).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_package::testkit::script::ScriptToy;
use ow_vm::api::{FunctionDecl, NativeFn, NativePack, Vm, audit_new_vms};
use ow_vm::error::VmError;

use super::*;

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

struct Fx {
    vm: Vm,
    static_fn: FuncId,
    instance_fn: FuncId,
    trigger_event_fn: FuncId,
}

fn decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind)
}

fn param_decl(vm: &mut Vm, name: &str, kind: PropKind, extra_flags: u64) -> PropertyDecl {
    decl(vm, name, kind).with_flags(PropertyDecl::PARAM | extra_flags)
}

fn opt_decl(vm: &mut Vm, name: &str, kind: PropKind) -> PropertyDecl {
    param_decl(vm, name, kind, PropertyDecl::OPTIONAL)
}

fn fx_in(mode: ParityMode) -> Fx {
    let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
    let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
    let o = PropKind::Object { class: object };

    // Exact cooked parameter / return classes of GearboxFramework.GearboxDialogComponent.TriggerEvent:
    // EventTag: GearboxDialogEventTag, Other: Engine.Actor, ObjectParameter: Core.Object,
    // TemplateEventData: GearboxDialogEventData -> GearboxDialogEventData.
    let event_tag_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let event_tag_cls = vm
        .space
        .classes
        .define("GearboxFramework.GearboxDialogEventTag", Some(object), event_tag_props)
        .unwrap();
    let actor_cls = vm.space.classes.define("Engine.Actor", Some(object), vec![]).unwrap();
    vm.space.classes.define("WillowGame.WillowAIPawn", Some(actor_cls), vec![]).unwrap();
    let event_data_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    let event_data_cls = vm
        .space
        .classes
        .define("GearboxFramework.GearboxDialogEventData", Some(object), event_data_props)
        .unwrap();
    let unrelated_props = vec![decl(&mut vm, "ToySlot", PropKind::Int)];
    vm.space.classes.define("Test.Unrelated", Some(object), unrelated_props).unwrap();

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

    // Cooked GearboxFramework.upk signature:
    // TriggerEvent(GearboxDialogEventTag EventTag, optional Actor Other, optional Object ObjectParameter,
    //              optional GearboxDialogEventData TemplateEventData) -> GearboxDialogEventData
    let t_params = vec![
        param_decl(&mut vm, "EventTag", PropKind::Object { class: event_tag_cls }, 0),
        opt_decl(&mut vm, "Other", PropKind::Object { class: actor_cls }),
        opt_decl(&mut vm, "ObjectParameter", o),
        opt_decl(&mut vm, "TemplateEventData", PropKind::Object { class: event_data_cls }),
    ];
    let t_ret = param_decl(
        &mut vm,
        "ReturnValue",
        PropKind::Object { class: event_data_cls },
        PropertyDecl::OUT | PropertyDecl::RETURN,
    );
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

    // Wrong receiver class or non-object EventTag / optional args -> VmError::Script.
    let plain = x.make("Core.Object");
    script(x.vm.call(x.instance_fn, Some(plain), vec![Value::Object(Some(tag))]));
    script(x.vm.call(x.static_fn, None, vec![Value::Int(7)]));
    script(x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag)), Value::Int(3)]));
}

#[test]
fn hit_pack_wires_dialog_templates_in_off_only() {
    use ow_vm::api::NativePack;
    let mut off = fx_in(ParityMode::Off);
    crate::hit::Pack.register(&mut off.vm).unwrap();
    assert!(off.vm.is_bound(off.static_fn));
    assert!(off.vm.is_bound(off.instance_fn));

    let mut rf = fx_in(ParityMode::Reference);
    crate::hit::Pack.register(&mut rf.vm).unwrap();
    assert!(!rf.vm.is_bound(rf.static_fn));
    assert!(!rf.vm.is_bound(rf.instance_fn));
}

#[test]
fn component_trigger_event_no_ops_refusals_and_class_validation() {
    let mut x = fx();
    let comp = x.make(DIALOG_COMPONENT_CLASS);
    let tag = x.make("GearboxFramework.GearboxDialogEventTag");
    let pawn = x.make("WillowGame.WillowAIPawn");
    let other_obj = x.make("Core.Object");
    let ev_data = x.make("GearboxFramework.GearboxDialogEventData");

    // 1. EventTag = None (or Value::None) with valid cooked optional args -> exact no-op returning Object(None).
    let before = x.marks();
    let r = x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(None)]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
    let r = x
        .vm
        .call(
            x.trigger_event_fn,
            Some(comp),
            vec![
                Value::None,
                Value::Object(Some(pawn)),
                Value::Object(Some(other_obj)),
                Value::Object(Some(ev_data)),
            ],
        )
        .unwrap();
    assert_eq!(r.ret, Value::Object(None));
    assert_eq!(x.marks(), before);

    // 1b. Reflected parameter class mismatches -> VmError::Script without loading (PR #862 r1 finding 2).
    let cold_unrelated = x.lazy("Test.Unrelated");
    let cold_tag = x.lazy("GearboxFramework.GearboxDialogEventTag");
    let cold_ev_data = x.lazy("GearboxFramework.GearboxDialogEventData");
    let before = x.marks();
    // Unrelated Core.Object / Actor / cold unrelated object for EventTag:
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(other_obj))]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(pawn))]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(cold_unrelated))]));
    // Unrelated Core.Object / EventTag for Other (expects Engine.Actor):
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(None), Value::Object(Some(other_obj))]));
    script(x.vm.call(x.trigger_event_fn, Some(comp), vec![Value::Object(Some(tag)), Value::Object(Some(tag))]));
    // Unrelated Core.Object / Actor / EventTag / cold unrelated for TemplateEventData (expects GearboxDialogEventData):
    script(x.vm.call(
        x.trigger_event_fn,
        Some(comp),
        vec![Value::Object(None), Value::None, Value::None, Value::Object(Some(other_obj))],
    ));
    script(x.vm.call(
        x.trigger_event_fn,
        Some(comp),
        vec![Value::Object(Some(tag)), Value::None, Value::None, Value::Object(Some(pawn))],
    ));
    script(x.vm.call(
        x.trigger_event_fn,
        Some(comp),
        vec![Value::Object(Some(tag)), Value::None, Value::None, Value::Object(Some(cold_unrelated))],
    ));
    // Cold unloaded valid-class EventTag & TemplateEventData pass class checks with zero loads!
    let r = x
        .vm
        .call(
            x.trigger_event_fn,
            Some(comp),
            vec![Value::Object(Some(cold_tag)), Value::None, Value::None, Value::Object(Some(cold_ev_data))],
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

/// Shared registration / routing for `GearboxFramework.GearboxDialogComponent.TriggerEvent` (PR #862 r1 finding 1):
/// in `Off`, both registration orders (`combat -> mission` and `mission -> combat`) register with zero errors and zero
/// shadows, dispatch the director's component to `ow-mission`'s handler, and dispatch non-director components to
/// `ow-combat`'s `bEnabled`/absent-manager gate. In `Reference`, `ow-combat` binds nothing and `ow-mission`'s route
/// handles every receiver unchanged.
#[test]
fn component_trigger_event_shared_routing_both_orders_and_reference() {
    let make_mission_route =
        |director_comp: ObjRef, sentinel: ObjRef, calls: Rc<Cell<usize>>| -> (Rc<dyn Fn(ObjRef) -> bool>, NativeFn) {
            let pred: Rc<dyn Fn(ObjRef) -> bool> = Rc::new(move |r| r == director_comp);
            let body: NativeFn = Rc::new(move |_| {
                calls.set(calls.get() + 1);
                Ok(Value::Object(Some(sentinel)))
            });
            (pred, body)
        };

    // Both registration orders in Off under shadow audit: zero errors, zero shadows.
    for (label, combat_first) in [("combat_first", true), ("mission_first", false)] {
        audit_new_vms(true);
        let mut x = fx_in(ParityMode::Off);
        audit_new_vms(false);
        let director_comp = x.make(DIALOG_COMPONENT_CLASS);
        let other_comp = x.make(DIALOG_COMPONENT_CLASS);
        let sentinel = x.make("GearboxFramework.GearboxDialogEventData");
        let tag = x.make("GearboxFramework.GearboxDialogEventTag");
        let unrelated = x.make("Core.Object");
        let calls = Rc::new(Cell::new(0usize));
        let (pred, body) = make_mission_route(director_comp, sentinel, calls.clone());

        if combat_first {
            register(&mut x.vm).unwrap();
            route_component_trigger_event(&mut x.vm, pred, body).unwrap();
        } else {
            route_component_trigger_event(&mut x.vm, pred, body).unwrap();
            register(&mut x.vm).unwrap();
        }
        assert!(x.vm.native_shadows().is_empty(), "{label}: unexpected shadows: {:?}", x.vm.native_shadows());

        // Duplicate mission route is refused cleanly.
        let (dup_pred, dup_body) = make_mission_route(director_comp, sentinel, calls.clone());
        assert!(matches!(
            route_component_trigger_event(&mut x.vm, dup_pred, dup_body),
            Err(VmError::Registration { .. })
        ));

        // PR #862 r2 finding 1: malformed director calls in Off fail validation BEFORE reaching mission handler!
        let before = x.marks();
        script(x.vm.call(
            x.trigger_event_fn,
            Some(director_comp),
            vec![Value::Object(Some(tag)), Value::Object(Some(unrelated))],
        ));
        script(x.vm.call(
            x.trigger_event_fn,
            Some(director_comp),
            vec![Value::Object(Some(tag)), Value::None, Value::Int(5)],
        ));
        script(x.vm.call(
            x.trigger_event_fn,
            Some(director_comp),
            vec![Value::Object(Some(tag)), Value::None, Value::None, Value::Object(Some(unrelated))],
        ));
        assert_eq!(calls.get(), 0, "{label}: malformed director call must never invoke mission handler");
        assert_eq!(x.marks(), before);

        // Valid director call routes to mission handler.
        let r_dir = x
            .vm
            .call(x.trigger_event_fn, Some(director_comp), vec![Value::Object(Some(tag))])
            .unwrap();
        assert_eq!(r_dir.ret, Value::Object(Some(sentinel)), "{label}: director must reach mission handler");
        assert_eq!(calls.get(), 1);

        // Non-director component routes to combat gate (absent manager -> Object(None), wrong class -> Script,
        // live manager bEnabled == true -> NotRead).
        let r_other = x
            .vm
            .call(x.trigger_event_fn, Some(other_comp), vec![Value::Object(Some(tag))])
            .unwrap();
        assert_eq!(r_other.ret, Value::Object(None), "{label}: non-director absent manager -> Object(None)");
        script(x.vm.call(x.trigger_event_fn, Some(other_comp), vec![Value::Object(Some(unrelated))]));

        let q = ow_world::query::install(&mut x.vm).unwrap();
        let globals = x.make("WillowGame.WillowGlobals");
        let mgr = x.make(DIALOG_MANAGER_CLASS);
        x.set(mgr, "bEnabled", Value::Bool(true));
        x.set(globals, "TheDialogManager", Value::Object(Some(mgr)));
        q.borrow_mut().set_globals(globals);
        assert_eq!(
            not_read(x.vm.call(x.trigger_event_fn, Some(other_comp), vec![Value::Object(Some(tag))])),
            LIVE_COMPONENT_TRIGGER_EVENT,
            "{label}: non-director live manager -> NotRead"
        );
        // Director's component still routes to mission handler even with bEnabled == true!
        let r_dir2 = x
            .vm
            .call(x.trigger_event_fn, Some(director_comp), vec![Value::Object(Some(tag))])
            .unwrap();
        assert_eq!(r_dir2.ret, Value::Object(Some(sentinel)), "{label}: director stays on mission handler");
        assert_eq!(calls.get(), 2);
    }

    // Cold unloaded director component in Off refuses with NotRead BEFORE invoking mission handler.
    {
        let mut x = fx_in(ParityMode::Off);
        let cold_dir = x.lazy(DIALOG_COMPONENT_CLASS);
        let sentinel = x.make("GearboxFramework.GearboxDialogEventData");
        let tag = x.make("GearboxFramework.GearboxDialogEventTag");
        let calls = Rc::new(Cell::new(0usize));
        let (pred, body) = make_mission_route(cold_dir, sentinel, calls.clone());
        route_component_trigger_event(&mut x.vm, pred, body).unwrap();
        let msg = not_read(x.vm.call(x.trigger_event_fn, Some(cold_dir), vec![Value::Object(Some(tag))]));
        assert!(msg.contains("an object the store has not loaded"), "{msg}");
        assert_eq!(calls.get(), 0, "cold director receiver must refuse before invoking mission handler");
    }

    // Reference mode (both orders): combat register is a no-op; mission handler answers BOTH director (even with
    // unvalidated optional args) and non-director unchanged.
    for (label, combat_first) in [("ref_combat_first", true), ("ref_mission_first", false)] {
        let mut x = fx_in(ParityMode::Reference);
        let director_comp = x.make(DIALOG_COMPONENT_CLASS);
        let other_comp = x.make(DIALOG_COMPONENT_CLASS);
        let sentinel = x.make("GearboxFramework.GearboxDialogEventData");
        let tag = x.make("GearboxFramework.GearboxDialogEventTag");
        let unrelated = x.make("Core.Object");
        let calls = Rc::new(Cell::new(0usize));
        let (pred, body) = make_mission_route(director_comp, sentinel, calls.clone());
        if combat_first {
            register(&mut x.vm).unwrap();
            route_component_trigger_event(&mut x.vm, pred, body).unwrap();
        } else {
            route_component_trigger_event(&mut x.vm, pred, body).unwrap();
            register(&mut x.vm).unwrap();
        }
        assert_eq!(
            x.vm
                .call(x.trigger_event_fn, Some(director_comp), vec![Value::Object(Some(tag)), Value::Object(Some(unrelated))])
                .unwrap()
                .ret,
            Value::Object(Some(sentinel)),
            "{label}: Reference dispatch unchanged"
        );
        assert_eq!(
            x.vm.call(x.trigger_event_fn, Some(other_comp), vec![Value::Object(Some(tag))]).unwrap().ret,
            Value::Object(Some(sentinel)),
            "{label}: non-director stays on mission handler in Reference"
        );
        assert_eq!(calls.get(), 2);
    }

    // Another third owner pre-bound TriggerEvent: route_component_trigger_event refuses with distinct Registration reason.
    let mut foreign = fx_in(ParityMode::Off);
    let sentinel = foreign.make("GearboxFramework.GearboxDialogEventData");
    let comp = foreign.make(DIALOG_COMPONENT_CLASS);
    bind_fn(&mut foreign.vm, COMPONENT_TRIGGER_EVENT, move |_| Ok(Value::Object(Some(sentinel)))).unwrap();
    let (pred, body) = make_mission_route(comp, sentinel, Rc::new(Cell::new(0)));
    match route_component_trigger_event(&mut foreign.vm, pred, body) {
        Err(VmError::Registration { reason, .. }) => assert_eq!(reason, "already bound by another owner"),
        other => panic!("expected foreign-owner Registration error, got {other:?}"),
    }
}

/// PR #862 r2 finding 2: real `find_function` lookup/load errors are preserved verbatim (never collapsed into
/// "not declared, or bound by another owner" or silently swallowed by combat `register`), while confirmed absence
/// skips cleanly in `register` and preserves the original `find_function` error in `route_component_trigger_event`.
#[test]
fn registration_preserves_real_find_function_lookup_failures() {
    let dummy_pred: Rc<dyn Fn(ObjRef) -> bool> = Rc::new(|_| false);
    let dummy_body: NativeFn = Rc::new(|_| Ok(Value::Object(None)));

    // 1. Confirmed absence (empty store, TriggerEvent not declared): combat register skips cleanly;
    //    mission route preserves original LayerAbsent from Vm::find_function in both Off and Reference.
    for mode in [ParityMode::Off, ParityMode::Reference] {
        let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), mode);
        register(&mut vm).unwrap();
        match route_component_trigger_event(&mut vm, dummy_pred.clone(), dummy_body.clone()) {
            Err(VmError::NotYet(n)) => assert!(matches!(n.missing, Missing::LayerAbsent(_)), "got {n}"),
            other => panic!("{mode:?}: expected original LayerAbsent from find_function, got {other:?}"),
        }
    }

    // 2. Real lookup failure: GearboxFramework.upk defines GearboxDialogComponent with a non-Function export
    //    named TriggerEvent (an IntProperty). Both combat register() and route_component_trigger_event() must
    //    propagate the exact original VmError::Script("not a function: ...").
    let mut t = ScriptToy::with_imports(&["Class", "IntProperty"]);
    let obj = t.class("Object", 0);
    let comp = t.class("GearboxDialogComponent", obj);
    t.prop("Int", comp, "TriggerEvent", 0, 0);
    let bad_upk = t.build();
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-dialog-trigger-bad-fn-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("GearboxFramework.upk", &bad_upk)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm_off = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    match register(&mut vm_off) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not a function"), "{message}"),
        other => panic!("expected preserved not-a-function error from register(), got {other:?}"),
    }
    match route_component_trigger_event(&mut vm_off, dummy_pred.clone(), dummy_body.clone()) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not a function"), "{message}"),
        other => panic!("expected preserved not-a-function error from route_component_trigger_event(), got {other:?}"),
    }
    let defs_ref = DefStore::from_synthetic(&dir, &[("GearboxFramework.upk", &bad_upk)], IdentityPolicy::FirstInScanOrder, ParityMode::Reference).unwrap();
    let mut vm_ref = Vm::new(ObjectSpace::new(), defs_ref, Rc::new(AttributeSystem::new_empty()), ParityMode::Reference);
    match route_component_trigger_event(&mut vm_ref, dummy_pred.clone(), dummy_body.clone()) {
        Err(VmError::Script { message, .. }) => assert!(message.contains("not a function"), "{message}"),
        other => panic!("Reference: expected preserved not-a-function error, got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir);

    // 3. Corrupt GearboxFramework.upk on disk: real package load failure is propagated by BOTH register() and
    //    route_component_trigger_event(), never silently skipped or collapsed.
    let dir2 = std::env::temp_dir().join(format!(
        "ow-combat-dialog-trigger-corrupt-upk-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir2);
    let defs_corrupt = DefStore::from_synthetic(
        &dir2,
        &[("GearboxFramework.upk", b"NOT_A_VALID_UPK")],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm_corrupt = Vm::new(ObjectSpace::new(), defs_corrupt, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    match register(&mut vm_corrupt) {
        Err(VmError::Script { .. }) => {}
        other => panic!("expected corrupt-package error from register(), got {other:?}"),
    }
    match route_component_trigger_event(&mut vm_corrupt, dummy_pred, dummy_body) {
        Err(VmError::Script { .. }) => {}
        other => panic!("expected corrupt-package error from route_component_trigger_event(), got {other:?}"),
    }
    let _ = std::fs::remove_dir_all(&dir2);
}

/// PR #862 r2 finding 3: reflected parameter declarations (`array_dim == 1`, `PropKind::Object`) are validated for
/// every supplied argument even when the argument value is `None` / `Value::Object(None)`.
#[test]
fn malformed_reflected_param_declarations_fail_even_for_none() {
    let build_with = |make_params: fn(&mut Vm, ow_object::ids::ClassId) -> Vec<PropertyDecl>| -> (Vm, ObjRef, FuncId) {
        let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let dlg_comp = vm.space.classes.define(DIALOG_COMPONENT_CLASS, Some(object), vec![]).unwrap();
        let params = make_params(&mut vm, object);
        let ret = param_decl(&mut vm, "ReturnValue", PropKind::Object { class: object }, PropertyDecl::OUT | PropertyDecl::RETURN);
        let f_decl = FunctionDecl::native(
            ObjectPath::parse(COMPONENT_TRIGGER_EVENT).unwrap(),
            "GearboxDialogComponent.TriggerEvent(object,object,object,object)",
        )
        .with_owner(dlg_comp)
        .with_params(params)
        .with_result(ret);
        let f = vm.declare_function(f_decl).unwrap();
        register(&mut vm).unwrap();
        let comp = vm.space.alloc(dlg_comp, "Comp", None, Origin::Runtime).unwrap();
        (vm, comp, f)
    };

    // Case A: EventTag declared as fixed-size array (array_dim = 2) -> fails even for Value::Object(None).
    let (mut vm, comp, f) = build_with(|vm, obj| {
        vec![param_decl(vm, "EventTag", PropKind::Object { class: obj }, 0).with_array_dim(2)]
    });
    script(vm.call(f, Some(comp), vec![Value::Object(None)]));

    // Case B: optional Other declared as Int instead of Object -> fails even when supplied as Value::Object(None).
    let (mut vm, comp, f) = build_with(|vm, obj| {
        vec![
            param_decl(vm, "EventTag", PropKind::Object { class: obj }, 0),
            opt_decl(vm, "Other", PropKind::Int),
        ]
    });
    script(vm.call(f, Some(comp), vec![Value::Object(None), Value::Object(None)]));

    // Case C: optional TemplateEventData declared with array_dim = 2 -> fails even for Value::Object(None).
    let (mut vm, comp, f) = build_with(|vm, obj| {
        let o = PropKind::Object { class: obj };
        vec![
            param_decl(vm, "EventTag", o.clone(), 0),
            opt_decl(vm, "Other", o.clone()),
            opt_decl(vm, "ObjectParameter", o.clone()),
            opt_decl(vm, "TemplateEventData", o).with_array_dim(2),
        ]
    });
    script(vm.call(f, Some(comp), vec![Value::Object(None), Value::None, Value::None, Value::Object(None)]));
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

    assert!(matches!(
        enable_headless_template_dialog_chatter(&mut x.vm),
        Err(VmError::Registration { .. })
    ));
}

#[test]
fn headless_template_chatter_opt_in_logs_and_skips_live_manager_while_default_stays_not_read() {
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

    // 1. Default OFF: live WillowDialogManager refuses NotRead (zero writes/loads/draws/names).
    let names_before = x.vm.space.names.len();
    let before = x.marks();
    assert_eq!(not_read(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))])), LIVE_DIALOG_MANAGER);
    assert_eq!(not_read(x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))])), LIVE_DIALOG_MANAGER);
    assert_eq!(x.marks(), before);
    assert_eq!(x.vm.space.names.len(), names_before);

    // 2. Enable explicit Off chatter stand-in (hub ruling 2026-12-04-23); double-enable refuses.
    enable_headless_template_dialog_chatter(&mut x.vm).unwrap();
    assert!(x.vm.log.iter().any(|l| l == HEADLESS_TEMPLATE_CHATTER_INPUT));
    assert!(matches!(
        enable_headless_template_dialog_chatter(&mut x.vm),
        Err(VmError::Registration { .. })
    ));

    // Both TriggerTemplateEvent and StaticTriggerTemplateEvent succeed, log harness input, and mutate nothing.
    x.vm.log.clear();
    let before = x.marks();
    let names_before = x.vm.space.names.len();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(tag))]).unwrap();
    assert_eq!(x.marks(), before);
    assert_eq!(x.vm.space.names.len(), names_before);
    assert_eq!(
        x.vm.log.iter().filter(|l| l.as_str() == TRIGGER_TEMPLATE_HEADLESS_LINE).count(),
        2
    );

    // Cold DefaultTemplateGroup and cold EventTag are NOT dereferenced on the chatter skip path, so both succeed
    // cleanly without triggering NotRead or loading.
    let cold_group = x.lazy(DIALOG_MANAGER_CLASS);
    let cold_tag = x.lazy(DIALOG_MANAGER_CLASS);
    x.set(dlg, "DefaultTemplateGroup", Value::Object(Some(cold_group)));
    x.vm.log.clear();
    let before = x.marks();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(cold_tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(cold_tag))]).unwrap();
    assert_eq!(x.marks(), before);
    assert_eq!(
        x.vm.log.iter().filter(|l| l.as_str() == TRIGGER_TEMPLATE_HEADLESS_LINE).count(),
        2
    );

    // Cold receiver / cold TheDialogManager STILL refuse NotRead even with chatter opt-in enabled.
    let cold_mgr = x.lazy(DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(cold_mgr)));
    let before = x.marks();
    let msg = not_read(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(tag))]));
    assert!(msg.contains("an object the store has not loaded"), "{msg}");
    assert_eq!(x.marks(), before);

    // 3. `bleed_natives::enable_headless_presentation` (2026-12-04-05) also enables the stand-in.
    let mut x2 = fx();
    let q2 = ow_world::query::install(&mut x2.vm).unwrap();
    let tag2 = x2.make("Core.Object");
    let group2 = x2.make("Core.Object");
    let globals2 = x2.make("WillowGame.WillowGlobals");
    let gdef2 = x2.make("WillowGame.GlobalsDefinition");
    let dlg2 = x2.make(DIALOG_GLOBALS_CLASS);
    let mgr2 = x2.make(DIALOG_MANAGER_CLASS);
    x2.set(dlg2, "DefaultTemplateGroup", Value::Object(Some(group2)));
    x2.set(gdef2, "Dialog", Value::Object(Some(dlg2)));
    x2.set(globals2, "TheGlobalsDefinition", Value::Object(Some(gdef2)));
    x2.set(globals2, "TheDialogManager", Value::Object(Some(mgr2)));
    q2.borrow_mut().set_globals(globals2);
    crate::bleed_natives::enable_headless_presentation(&mut x2.vm).unwrap();
    x2.vm.log.clear();
    let before = x2.marks();
    x2.vm.call(x2.static_fn, None, vec![Value::Object(Some(tag2))]).unwrap();
    assert_eq!(x2.marks(), before);
    assert_eq!(x2.vm.log, vec![TRIGGER_TEMPLATE_HEADLESS_LINE.to_string()]);
}

/// Skipped-on-decode properties (direct `DefaultTemplateGroup` and inherited archetype `bEnabled`) refuse write-free
/// with `NotYet { NotRead }` instead of silently returning no-op.
#[test]
fn skipped_properties_refuse_write_free_with_not_read() {
    use ow_package::testkit::{Export, ints};

    const IMP: [&str; 6] = ["Class", "ObjectProperty", "BoolProperty", "IntProperty", "FloatProperty", "Function"];
    let mut gb = ScriptToy::with_imports(&IMP);
    let obj = gb.class("Object", 0);
    let comp = gb.class("GearboxDialogComponent", obj);
    let mgr_base = gb.class("GearboxDialogManager", obj);
    gb.prop("Bool", mgr_base, "bEnabled", 0, 0);
    let _ = comp;
    let gb_bytes = gb.build();

    let mut wg = ScriptToy::with_imports(&IMP);
    let gb_pkg = wg.p.add_import("Core", "Package", 0, "GearboxFramework");
    let obj_imp = wg.p.add_import("Core", "Class", gb_pkg, "Object");
    let mgr_imp = wg.p.add_import("Core", "Class", gb_pkg, "GearboxDialogManager");
    let dlg_c = wg.class("WillowDialogGlobalsDefinition", obj_imp);
    wg.prop("Object", dlg_c, "DefaultTemplateGroup", 0, obj_imp);
    let wmgr_c = wg.class("WillowDialogManager", mgr_imp);
    let globals_c = wg.class("WillowGlobals", obj_imp);
    wg.prop("Object", globals_c, "TheDialogManager", 0, mgr_imp);

    // 1. Direct skip on DefaultTemplateGroup (IntProperty for ObjectProperty).
    let mut d_body = ints(&[0]);
    d_body.extend(wg.p.tag("DefaultTemplateGroup", "IntProperty", &5i32.to_le_bytes()));
    d_body.extend_from_slice(&wg.none);
    wg.p.add_export(dlg_c, "DlgSkippedGroup", d_body);

    // 2. Inherited archetype skip on bEnabled (FloatProperty for BoolProperty).
    let mut m_arch = ints(&[0]);
    m_arch.extend(wg.p.tag("bEnabled", "FloatProperty", &1.0f32.to_le_bytes()));
    m_arch.extend_from_slice(&wg.none);
    let arch = wg.p.add_export(wmgr_c, "MgrArchSkippedEnabled", m_arch);
    let mut m_child = ints(&[0]);
    m_child.extend_from_slice(&wg.none);
    let mut m_child_exp = Export::new(wmgr_c, "MgrChildInheritEnabled", m_child);
    m_child_exp.archetype = arch;
    wg.p.add_export_with(m_child_exp);

    let wg_bytes = wg.build();
    let dir = std::env::temp_dir().join(format!(
        "ow-combat-dialog-templates-skip-{}-{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(
        &dir,
        &[("GearboxFramework.upk", gb_bytes.as_slice()), ("WillowGame.upk", wg_bytes.as_slice())],
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    for c in [
        "GearboxFramework.GearboxDialogComponent",
        "WillowGame.WillowDialogGlobalsDefinition",
        "WillowGame.WillowDialogManager",
        "WillowGame.WillowGlobals",
    ] {
        vm.find_class(c).unwrap();
    }
    let obj_c = vm.find_class("GearboxFramework.Object").unwrap();
    let comp_c = vm.find_class("GearboxFramework.GearboxDialogComponent").unwrap();
    let glb_c = vm.find_class("WillowGame.WillowGlobals").unwrap();
    let tag = vm.space.alloc(obj_c, "Tag", None, Origin::Runtime).unwrap();
    let comp_obj = vm.space.alloc(comp_c, "Comp", None, Origin::Runtime).unwrap();
    let globals = vm.space.alloc(glb_c, "Globals", None, Origin::Runtime).unwrap();
    let q = ow_world::query::install(&mut vm).unwrap();
    q.borrow_mut().set_globals(globals);

    // Case 1: direct skip on DefaultTemplateGroup -> trigger_template_event refuses NotRead.
    let dlg_skip = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.DlgSkippedGroup").unwrap()).unwrap().unwrap();
    let w0 = vm.space.heap.committed_writes();
    let err = trigger_template_event(&mut vm, dlg_skip, Some(tag)).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "DefaultTemplateGroup skip: {err:?}");
    assert_eq!(vm.space.heap.committed_writes(), w0);

    // Case 2: inherited archetype skip on TheDialogManager.bEnabled -> component_trigger_event refuses NotRead.
    let mgr_skip = vm.defs.find(&mut vm.space, &ObjectPath::parse("WillowGame.MgrChildInheritEnabled").unwrap()).unwrap().unwrap();
    let p_mgr = vm.space.prop(glb_c, "TheDialogManager").unwrap();
    vm.space.write(globals, PropAddr::scalar(p_mgr), Value::Object(Some(mgr_skip))).unwrap();
    let w0 = vm.space.heap.committed_writes();
    let err = component_trigger_event(&vm, comp_obj, Some(tag)).unwrap_err();
    assert!(matches!(err, VmError::NotYet(ref n) if n.missing == Missing::NotRead), "bEnabled skip: {err:?}");
    assert_eq!(vm.space.heap.committed_writes(), w0);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression for Runner R JOB 165 (`L13 go_down` / `L14 bleed_out_respawn`): a non-None unloaded `Origin::Resource`
/// `EventTag` (and cold `DefaultTemplateGroup`) must NOT abort `TriggerTemplateEvent` / `StaticTriggerTemplateEvent`
/// with `NotRead` when no live `WillowDialogManager` is installed or when headless template chatter opt-in
/// (`HeadlessTemplateDialogChatter` or `HeadlessPresentation`) is active.
#[test]
fn cold_resource_event_tag_succeeds_without_manager_and_under_headless_opt_in() {
    let alloc_cold_resource = |x: &mut Fx, name: &str| {
        let cls = x.vm.space.classes.by_path("Core.Object").unwrap();
        x.vm.space
            .alloc_stand_in(cls, name, Origin::Resource { package: 0, index: 42 })
            .unwrap()
    };

    // 1. No manager (TheDialogManager == None): cold Origin::Resource EventTag + cold DefaultTemplateGroup -> Ok(())
    //    with zero writes and zero loads.
    let mut x = fx();
    let q = ow_world::query::install(&mut x.vm).unwrap();
    let cold_tag = alloc_cold_resource(&mut x, "ToyEventTag_Cold");
    let cold_group = alloc_cold_resource(&mut x, "ToyTemplateGroup_Cold");
    let globals = x.make("WillowGame.WillowGlobals");
    let gdef = x.make("WillowGame.GlobalsDefinition");
    let dlg = x.make(DIALOG_GLOBALS_CLASS);
    x.set(dlg, "DefaultTemplateGroup", Value::Object(Some(cold_group)));
    x.set(gdef, "Dialog", Value::Object(Some(dlg)));
    x.set(globals, "TheGlobalsDefinition", Value::Object(Some(gdef)));
    x.set(globals, "TheDialogManager", Value::Object(None));
    q.borrow_mut().set_globals(globals);

    let before = x.marks();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(cold_tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(cold_tag))]).unwrap();
    assert_eq!(x.marks(), before);
    assert!(x.vm.log.is_empty());

    // 2. Live WillowDialogManager with default opt-in OFF: refuses LIVE_DIALOG_MANAGER (not cold EventTag!).
    let mgr = x.make(DIALOG_MANAGER_CLASS);
    x.set(globals, "TheDialogManager", Value::Object(Some(mgr)));
    let before = x.marks();
    assert_eq!(
        not_read(x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(cold_tag))])),
        LIVE_DIALOG_MANAGER
    );
    assert_eq!(
        not_read(x.vm.call(x.static_fn, None, vec![Value::Object(Some(cold_tag))])),
        LIVE_DIALOG_MANAGER
    );
    assert_eq!(x.marks(), before);

    // 3. Live WillowDialogManager with HeadlessTemplateDialogChatter opt-in: succeeds cleanly and logs chatter line.
    enable_headless_template_dialog_chatter(&mut x.vm).unwrap();
    x.vm.log.clear();
    let before = x.marks();
    x.vm.call(x.instance_fn, Some(dlg), vec![Value::Object(Some(cold_tag))]).unwrap();
    x.vm.call(x.static_fn, None, vec![Value::Object(Some(cold_tag))]).unwrap();
    assert_eq!(x.marks(), before);
    assert_eq!(
        x.vm.log,
        vec![
            TRIGGER_TEMPLATE_HEADLESS_LINE.to_string(),
            TRIGGER_TEMPLATE_HEADLESS_LINE.to_string(),
        ]
    );

    // 4. Live WillowDialogManager with HeadlessPresentation opt-in: cold Origin::Resource EventTag also succeeds.
    let mut x2 = fx();
    let q2 = ow_world::query::install(&mut x2.vm).unwrap();
    let cold_tag2 = alloc_cold_resource(&mut x2, "ToyEventTag_ColdPres");
    let cold_group2 = alloc_cold_resource(&mut x2, "ToyTemplateGroup_ColdPres");
    let globals2 = x2.make("WillowGame.WillowGlobals");
    let gdef2 = x2.make("WillowGame.GlobalsDefinition");
    let dlg2 = x2.make(DIALOG_GLOBALS_CLASS);
    let mgr2 = x2.make(DIALOG_MANAGER_CLASS);
    x2.set(dlg2, "DefaultTemplateGroup", Value::Object(Some(cold_group2)));
    x2.set(gdef2, "Dialog", Value::Object(Some(dlg2)));
    x2.set(globals2, "TheGlobalsDefinition", Value::Object(Some(gdef2)));
    x2.set(globals2, "TheDialogManager", Value::Object(Some(mgr2)));
    q2.borrow_mut().set_globals(globals2);
    crate::bleed_natives::enable_headless_presentation(&mut x2.vm).unwrap();
    x2.vm.log.clear();
    let before = x2.marks();
    x2.vm.call(x2.instance_fn, Some(dlg2), vec![Value::Object(Some(cold_tag2))]).unwrap();
    x2.vm.call(x2.static_fn, None, vec![Value::Object(Some(cold_tag2))]).unwrap();
    assert_eq!(x2.marks(), before);
    assert_eq!(
        x2.vm.log,
        vec![
            TRIGGER_TEMPLATE_HEADLESS_LINE.to_string(),
            TRIGGER_TEMPLATE_HEADLESS_LINE.to_string(),
        ]
    );
}
