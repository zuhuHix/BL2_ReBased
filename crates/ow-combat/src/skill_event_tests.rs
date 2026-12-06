//! NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md section 7 (`NotifySkillEvent` tests 1 to 6) on invented classes
//! (AGENTS.md rule 9). AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_core::notyet::PARTIAL_WRITES_PREFIX;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{FunctionDecl, Vm};

use super::*;

struct Fx {
    vm: Vm,
    deferred_struct: StructId,
    other_struct: StructId,
    notify_fn: FuncId,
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
    let deferred_props = vec![
        decl(&mut vm, "Instigator", o.clone()),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "Grade", PropKind::Int),
    ];
    let deferred_struct = vm
        .space
        .classes
        .define_struct("WillowGame.SkillEffectManager.DeferredSkillActivationData", None, deferred_props)
        .unwrap();
    let other_props = vec![decl(&mut vm, "X", PropKind::Int)];
    let other_struct = vm.space.classes.define_struct("Test.OtherStruct", None, other_props).unwrap();
    let foreign_same_name_props = vec![
        decl(&mut vm, "Instigator", o.clone()),
        decl(&mut vm, "Definition", o.clone()),
        decl(&mut vm, "Grade", PropKind::Int),
    ];
    let foreign_same_name_struct = vm
        .space
        .classes
        .define_struct("Test.DeferredSkillActivationData", None, foreign_same_name_props)
        .unwrap();
    let mgr_props = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Struct(deferred_struct)))),
    ];
    let mgr = vm.space.classes.define("WillowGame.SkillEffectManager", Some(object), mgr_props).unwrap();
    // Malformed manager variants for test 5.
    let bad_skills = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Int),
        decl(&mut vm, "DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Struct(deferred_struct)))),
    ];
    vm.space.classes.define("Test.BadActiveSkillsManager", Some(object), bad_skills).unwrap();
    let bad_deferred = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Int))),
    ];
    vm.space.classes.define("Test.BadDeferredManager", Some(object), bad_deferred).unwrap();
    let wrong_struct_deferred = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Struct(other_struct)))),
    ];
    vm.space
        .classes
        .define("Test.WrongStructDeferredManager", Some(object), wrong_struct_deferred)
        .unwrap();
    let foreign_same_name_deferred = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(
            &mut vm,
            "DeferredSkillActivationList",
            PropKind::Array(Box::new(PropKind::Struct(foreign_same_name_struct))),
        ),
    ];
    vm.space
        .classes
        .define("Test.ForeignSameNameDeferredManager", Some(object), foreign_same_name_deferred)
        .unwrap();
    let bad_allow = vec![
        decl(&mut vm, "bAllowSkillActivation", PropKind::Bool).with_array_dim(2),
        decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o.clone()))),
        decl(&mut vm, "DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Struct(deferred_struct)))),
    ];
    vm.space.classes.define("Test.ArrayAllowManager", Some(object), bad_allow).unwrap();
    // Toy skill and malformed skill variants.
    let skill_props = vec![decl(&mut vm, "SkillInstigator", o.clone()), decl(&mut vm, "Definition", o.clone())];
    vm.space.classes.define("WillowGame.Skill", Some(object), skill_props).unwrap();
    let bad_skill_props = vec![decl(&mut vm, "SkillInstigator", PropKind::Int), decl(&mut vm, "Definition", o.clone())];
    vm.space.classes.define("Test.BadSkill", Some(object), bad_skill_props).unwrap();
    // Native function declaration matching WillowGame.upk's 6 parameters.
    let f = FunctionDecl::native(
        ObjectPath::parse(NOTIFY_SKILL_EVENT).unwrap(),
        "SkillEffectManager.NotifySkillEvent(byte,object,object,class,object,object)",
    )
    .with_owner(mgr)
    .with_params(vec![
        decl(&mut vm, "EventType", PropKind::Byte { enum_: None }),
        decl(&mut vm, "EventInstigator", o.clone()),
        opt_decl(&mut vm, "EventRecipient", o.clone()),
        opt_decl(&mut vm, "DamageSource", PropKind::Class { meta: object }),
        opt_decl(&mut vm, "Pipeline", o.clone()),
        opt_decl(&mut vm, "ContextObject", o),
    ]);
    let notify_fn = vm.declare_function(f).unwrap();
    vm.declare_method(mgr, "NotifySkillEvent", None, notify_fn).unwrap();
    Fx { vm, deferred_struct, other_struct, notify_fn }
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
    fn get(&self, o: ObjRef, name: &str) -> Value {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.read(o, PropAddr::scalar(p)).unwrap().clone()
    }
    fn marks(&self) -> (u64, u64, u64, u64) {
        let vm = &self.vm;
        (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
    }
    fn skill(&mut self, instigator: Option<ObjRef>, definition: Option<ObjRef>) -> ObjRef {
        let s = self.make("WillowGame.Skill");
        self.set(s, "SkillInstigator", Value::Object(instigator));
        self.set(s, "Definition", Value::Object(definition));
        s
    }
    fn call_notify(&mut self, manager: Option<ObjRef>, args: Vec<Value>) -> Result<Value, VmError> {
        self.vm.call(self.notify_fn, manager, args).map(|r| r.ret)
    }
}

fn assert_not_yet<T: std::fmt::Debug>(r: Result<T, VmError>, want_missing: Missing) -> String {
    match r {
        Err(VmError::NotYet(n)) => {
            assert_eq!(n.missing, want_missing, "{n}");
            assert_eq!(n.record, RECORD, "{n}");
            assert!(!n.what.starts_with(PARTIAL_WRITES_PREFIX), "unexpected partial-writes prefix: {n}");
            n.what.to_string()
        }
        other => panic!("expected NotYet({want_missing:?}), got {other:?}"),
    }
}

fn script<T: std::fmt::Debug>(r: Result<T, VmError>) {
    assert!(matches!(r, Err(VmError::Script { .. })), "expected VmError::Script, got {r:?}");
}

// --- Tests 1 and 2: empty / non-matching skills set bAllowSkillActivation = true ------------------------------------

#[test]
fn empty_or_non_matching_skills_and_empty_queue_sets_allow_flag() {
    let mut x = fx();
    let mgr = x.make("WillowGame.SkillEffectManager");
    let inst = x.make("Core.Object");
    let other = x.make("Core.Object");
    let def = x.make("Core.Object");
    // Test 1: no skills, empty queue, flag false -> afterwards true, nothing else changed.
    x.set(mgr, "bAllowSkillActivation", Value::Bool(false));
    let res = x.call_notify(Some(mgr), vec![Value::Byte(37), Value::Object(Some(inst))]).unwrap();
    assert_eq!(res, Value::None);
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(true));

    // Test 2: a skill of another instigator and one of this instigator with no definition -> same.
    let s_other = x.skill(Some(other), Some(def));
    let s_no_def = x.skill(Some(inst), None);
    x.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(s_other)), Value::Object(Some(s_no_def))]));
    x.set(mgr, "bAllowSkillActivation", Value::Bool(false));
    x.call_notify(
        Some(mgr),
        vec![Value::Byte(37), Value::Object(Some(inst)), Value::Object(None), Value::Class(None), Value::None],
    )
    .unwrap();
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(true));
}

// --- Test 3: matching skill refusals (event 37 / unread / Pipeline / None instigator) -------------------------------

#[test]
fn matching_skill_refuses_typed_not_ported_or_not_read_without_writing() {
    let mut x = fx();
    let mgr = x.make("WillowGame.SkillEffectManager");
    let inst = x.make("Core.Object");
    let def = x.make("Core.Object");
    let pipe = x.make("Core.Object");
    let s = x.skill(Some(inst), Some(def));
    x.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(s))]));
    x.set(mgr, "bAllowSkillActivation", Value::Bool(false));

    // Event 37 with omitted arg 4 (< 5 args), Value::None, and Value::Object(None) -> NotPorted, flag unchanged.
    for args in [
        vec![Value::Byte(37), Value::Object(Some(inst))],
        vec![Value::Byte(37), Value::Object(Some(inst)), Value::Object(None), Value::Class(None), Value::None],
        vec![Value::Byte(37), Value::Object(Some(inst)), Value::Object(None), Value::Class(None), Value::Object(None)],
    ] {
        let before = x.marks();
        let what = assert_not_yet(x.call_notify(Some(mgr), args), Missing::NotPorted);
        assert_eq!(what, SKILL_HANDLER);
        assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(false));
        assert_eq!(x.marks(), before);
    }

    // No-handler event (e.g. 4, 25, 43) with no Pipeline -> NotPorted.
    for ev in [0u8, 4, 23, 25, 43] {
        let before = x.marks();
        assert_eq!(assert_not_yet(x.call_notify(Some(mgr), vec![Value::Byte(ev), Value::Object(Some(inst))]), Missing::NotPorted), SKILL_HANDLER);
        assert_eq!(x.marks(), before);
    }

    // Non-None Pipeline object at arg 4 -> NotRead, flag unchanged.
    let before = x.marks();
    let what = assert_not_yet(
        x.call_notify(
            Some(mgr),
            vec![Value::Byte(37), Value::Object(Some(inst)), Value::Object(None), Value::Class(None), Value::Object(Some(pipe))],
        ),
        Missing::NotRead,
    );
    assert_eq!(what, DAMAGE_DATA_WRITE);
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(false));
    assert_eq!(x.marks(), before);

    // Events 10, 31, 32 (`NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` section 3.3, #840) and 30, 34, 38, 39
    // (`NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` section 5.2, review r1 of #828) -> NotPorted.
    for ev in [10u8, 30, 31, 32, 34, 38, 39] {
        let before_ev = x.marks();
        let what = assert_not_yet(x.call_notify(Some(mgr), vec![Value::Byte(ev), Value::Object(Some(inst))]), Missing::NotPorted);
        assert_eq!(what, SKILL_HANDLER, "event {ev}");
        assert_eq!(x.marks(), before_ev);
    }

    // Unread event numbers (11, 14, 17, 27, 42) -> NotRead naming the event, flag unchanged.
    for ev in [11u8, 14, 17, 27, 42] {
        let before_ev = x.marks();
        let what = assert_not_yet(x.call_notify(Some(mgr), vec![Value::Byte(ev), Value::Object(Some(inst))]), Missing::NotRead);
        assert!(what.contains(&ev.to_string()), "{what}");
        assert_eq!(x.marks(), before_ev);
    }

    // None instigator argument matches a None-instigator skill with a Definition -> refusal, flag unchanged.
    let s_none = x.skill(None, Some(def));
    x.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(s_none))]));
    let before_none = x.marks();
    assert_eq!(
        assert_not_yet(x.call_notify(Some(mgr), vec![Value::Byte(37), Value::Object(None)]), Missing::NotPorted),
        SKILL_HANDLER
    );
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(false));
    assert_eq!(x.marks(), before_none);
}

// --- Test 4: non-empty DeferredSkillActivationList ------------------------------------------------------------------

#[test]
fn non_empty_deferred_list_refuses_not_ported_without_writing() {
    let mut x = fx();
    let mgr = x.make("WillowGame.SkillEffectManager");
    let inst = x.make("Core.Object");
    let def = x.make("Core.Object");
    let entry = Value::structure(x.deferred_struct, vec![Value::Object(Some(inst)), Value::Object(Some(def)), Value::Int(1)]);
    x.set(mgr, "DeferredSkillActivationList", Value::array(vec![entry.clone()]));
    x.set(mgr, "bAllowSkillActivation", Value::Bool(false));

    let before = x.marks();
    let what = assert_not_yet(x.call_notify(Some(mgr), vec![Value::Byte(37), Value::Object(Some(inst))]), Missing::NotPorted);
    assert_eq!(what, DEFERRED_ACTIVATIONS);
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(false));
    assert_eq!(x.get(mgr, "DeferredSkillActivationList"), Value::array(vec![entry]));
    assert_eq!(x.marks(), before);
}

// --- Test 5: malformed declarations, stored slots, arg 4, and unloaded objects --------------------------------------

#[test]
fn malformed_data_and_unloaded_objects_refuse_without_writing() {
    let mut x = fx();
    let mgr = x.make("WillowGame.SkillEffectManager");
    let inst = x.make("Core.Object");
    x.set(mgr, "bAllowSkillActivation", Value::Bool(false));

    // None entry in ActiveSkills -> VmError::Script, nothing written.
    x.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(None)]));
    let before = x.marks();
    script(x.call_notify(Some(mgr), vec![Value::Byte(37), Value::Object(Some(inst))]));
    assert_eq!(x.marks(), before);
    x.set(mgr, "ActiveSkills", Value::array(vec![]));

    // Mistyped ActiveSkills, DeferredSkillActivationList (not array of structs, unrelated struct type, OR same-name
    // foreign `Test.DeferredSkillActivationData` on an empty array; reviews r1 and r2 of #828), and non-scalar
    // bAllowSkillActivation.
    for bad_path in [
        "Test.BadActiveSkillsManager",
        "Test.BadDeferredManager",
        "Test.WrongStructDeferredManager",
        "Test.ForeignSameNameDeferredManager",
        "Test.ArrayAllowManager",
    ] {
        let bad = x.make(bad_path);
        let before_bad = x.marks();
        script(notify_skill_event(&mut x.vm, bad, 37, Some(inst), false));
        assert_eq!(x.marks(), before_bad);
        assert_eq!(x.get(bad, "bAllowSkillActivation"), Value::Bool(false));
    }

    // Review r2 of #828 (finding 1): canonical struct path with `:` separator and differing case is accepted via
    // `ClassTable::struct_by_path`.
    {
        let mut vm = Vm::new(ObjectSpace::new(), DefStore::new_empty(), Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
        let object = vm.space.classes.define("Core.Object", None, vec![]).unwrap();
        let o = PropKind::Object { class: object };
        let ds_props = vec![
            decl(&mut vm, "Instigator", o.clone()),
            decl(&mut vm, "Definition", o.clone()),
            decl(&mut vm, "Grade", PropKind::Int),
        ];
        let ds = vm
            .space
            .classes
            .define_struct("willowgame.skilleffectmanager:DeferredSkillActivationData", None, ds_props)
            .unwrap();
        let m_props = vec![
            decl(&mut vm, "bAllowSkillActivation", PropKind::Bool),
            decl(&mut vm, "ActiveSkills", PropKind::Array(Box::new(o))),
            decl(&mut vm, "DeferredSkillActivationList", PropKind::Array(Box::new(PropKind::Struct(ds)))),
        ];
        let m_cls = vm.space.classes.define("WillowGame.SkillEffectManager", Some(object), m_props).unwrap();
        let m_obj = vm.space.alloc(m_cls, "Mgr", None, Origin::Runtime).unwrap();
        notify_skill_event(&mut vm, m_obj, 37, None, false).unwrap();
        let allow_p = vm.space.prop(m_cls, "bAllowSkillActivation").unwrap();
        assert_eq!(vm.space.read(m_obj, PropAddr::scalar(allow_p)).unwrap(), &Value::Bool(true));
    }

    // Stored non-struct value inside DeferredSkillActivationList (corrupted heap slot) -> VmError::Script.
    let mgr_class = x.vm.space.heap.get(mgr).unwrap().class;
    let deferred_name = x.vm.space.names.find("DeferredSkillActivationList").unwrap();
    let slot_idx = x
        .vm
        .space
        .classes
        .layout(mgr_class)
        .own_decls()
        .find_map(|(slot, d)| (d.name == deferred_name).then_some(slot as usize))
        .unwrap();
    x.vm.space.heap.get_mut(mgr).unwrap().slots[slot_idx] = Value::array(vec![Value::Int(99)]);
    let before_corrupt = x.marks();
    script(notify_skill_event(&mut x.vm, mgr, 37, Some(inst), false));
    assert_eq!(x.marks(), before_corrupt);
    // Stored struct of wrong struct type inside DeferredSkillActivationList -> VmError::Script.
    let wrong_s = Value::structure(x.other_struct, vec![Value::Int(1)]);
    x.vm.space.heap.get_mut(mgr).unwrap().slots[slot_idx] = Value::array(vec![wrong_s]);
    script(notify_skill_event(&mut x.vm, mgr, 37, Some(inst), false));
    x.vm.space.heap.get_mut(mgr).unwrap().slots[slot_idx] = Value::array(vec![]);

    // Wrong value kind at argument 4 (Pipeline), arg 0 (EventType), arg 1 (EventInstigator), omitted required arg 1
    // (review r1 of #828: distinct from explicit None), or missing receiver.
    let before_arg4 = x.marks();
    script(x.call_notify(
        Some(mgr),
        vec![Value::Byte(37), Value::Object(Some(inst)), Value::Object(None), Value::Class(None), Value::Int(5)],
    ));
    script(x.call_notify(Some(mgr), vec![Value::Int(37), Value::Object(Some(inst))]));
    script(x.call_notify(Some(mgr), vec![Value::Byte(37), Value::Int(5)]));
    script(x.call_notify(Some(mgr), vec![Value::Byte(37)]));
    script(x.call_notify(None, vec![Value::Byte(37), Value::Object(Some(inst))]));
    assert_eq!(x.marks(), before_arg4);
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(false));
    // Explicit None for argument 1 succeeds (distinct from omitting argument 1).
    x.call_notify(Some(mgr), vec![Value::Byte(37), Value::Object(None)]).unwrap();
    assert_eq!(x.get(mgr, "bAllowSkillActivation"), Value::Bool(true));
    x.set(mgr, "bAllowSkillActivation", Value::Bool(false));

    // Mistyped SkillInstigator on an ActiveSkills entry -> VmError::Script.
    let bad_skill = x.make("Test.BadSkill");
    x.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(bad_skill))]));
    let before_bs = x.marks();
    script(notify_skill_event(&mut x.vm, mgr, 37, Some(inst), false));
    assert_eq!(x.marks(), before_bs);

    // Unloaded active skill -> NotRead (SKILL_NOT_LOADED), nothing written.
    let cold_skill = x.lazy("WillowGame.Skill");
    x.set(mgr, "ActiveSkills", Value::array(vec![Value::Object(Some(cold_skill))]));
    let before_cs = x.marks();
    assert_eq!(assert_not_yet(notify_skill_event(&mut x.vm, mgr, 37, Some(inst), false), Missing::NotRead), SKILL_NOT_LOADED);
    assert_eq!(x.marks(), before_cs);

    // Unloaded manager -> NotRead, nothing written.
    let cold_mgr = x.lazy("WillowGame.SkillEffectManager");
    let before_cm = x.marks();
    assert_eq!(
        assert_not_yet(x.call_notify(Some(cold_mgr), vec![Value::Byte(37), Value::Object(Some(inst))]), Missing::NotRead),
        MANAGER_NOT_LOADED
    );
    assert_eq!(x.marks(), before_cm);
}

// --- Test 6: Reference unchanged ------------------------------------------------------------------------------------

#[test]
fn reference_binds_nothing() {
    let mut x = fx_in(ParityMode::Reference);
    register(&mut x.vm).unwrap();
    assert!(!x.vm.is_bound(x.notify_fn));
}
