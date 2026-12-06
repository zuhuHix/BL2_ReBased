//! `GetParticleEffect` on an invented `GearboxFramework.upk` in a synthetic store (AGENTS.md rule 9; this lane's decision
//! 2026-11-19-188). Loading `ToyHolder` makes its references (the collection, four evaluators and three particle
//! systems) store handles that are not loaded; a test loads the ones it needs as its own set-up step. The evaluators'
//! `Evaluate` is a test native whose answer comes from the evaluator's `Mode` and `Answer`. Expected values are
//! written by hand from NATIVE_GET_PARTICLE_EFFECT.md sections 2 and 4. AI-assisted (Claude Code).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::AttributeSystem;
use ow_core::{Missing, NotYet, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, DEFAULT_FLAGS, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use super::*;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The handles the holder names, in this order.
const HANDLES: [&str; 16] = [
    "Coll", "E1", "E2", "E3", "E4", "FxA", "FxB", "FxD", "Bad", "Aee", "Attr", "Res", "Comp", "Cold", "Flag", "FlagDef",
];

/// `Mode` of a test evaluator: answer `Answer`; write `Hits` then refuse; refuse without a write; answer an int.
const ANSWER: i32 = 0;
const WRITE_THEN_REFUSE: i32 = 1;
const REFUSE: i32 = 2;
const NOT_A_BOOL: i32 = 3;
const LOAD_COLD_CODE: i32 = 4;
const MUTATE_FLAG_TO_COLD: i32 = 5;

const REFUSAL: &str = "the test evaluator's rule";
const TEST_RECORD: &str = "a test record";

fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "BoolProperty",
        "IntProperty",
        "ObjectProperty",
        "StructProperty",
        "ArrayProperty",
    ]);
    let object = t.class("Object", 0);
    let system = t.class("ParticleSystem", object);
    let evaluator = t.class("ExpressionEvaluator", object);
    t.prop("Int", evaluator, "Mode", 0, 0);
    t.prop("Bool", evaluator, "Answer", 0, 0);
    t.prop("Int", evaluator, "Hits", 0, 0);
    let context = |object| [Param { type_ref: object, ..Param::new("Object", "ContextObject") }];
    native(&mut t, evaluator, "Evaluate", &context(object), Some(("Bool", 0)));
    let unbound = t.class("UnboundEvaluator", evaluator);
    native(&mut t, unbound, "Evaluate", &context(object), Some(("Bool", 0)));
    // A script evaluator: `Items.AddItem(1)`, then `return Refuse()`, a native the test binds to a NotYet. Its only
    // write is the script's array change (#573 r1, item 1).
    let scripted = t.class("ScriptEvaluator", evaluator);
    let items = toy_array_of(&mut t, scripted, "Items", "Int", 0);
    let refuse = t.function(scripted, "Refuse", &[], Some(("Bool", 0)), &[], &FunctionSpec::new(NATIVE, "Refuse"), |_| None);
    t.function(scripted, "Evaluate", &context(object), Some(("Bool", 0)), &[], &FunctionSpec::new(DEFAULT_FLAGS, "Evaluate"), |_| {
        let mut a = Asm::new();
        a.stmt();
        a.raw(&[0x55]).instance(items).w(0).int_const(1).raw(&[0x16]);
        a.stmt().raw(&[0x04]).final_function(refuse.function, |_| {});
        a.end();
        Some(a)
    });
    // An attribute evaluator (its Evaluate is the inherited test native), an attribute definition with its two chains,
    // and a value resolver class nothing implements (#573 r1, item 2).
    let aee = t.class("AttributeExpressionEvaluator", evaluator);
    let attribute = t.class("AttributeDefinition", object);
    let data = toy_struct(&mut t, aee, "AttributeExpressionData", None);
    t.prop("Object", data, "AttributeOperand1", 0, attribute);
    t.prop("Object", data, "AttributeOperand2", 0, attribute);
    t.prop("Struct", aee, "Expression", 0, data);
    toy_array_of(&mut t, attribute, "ContextResolverChain", "Object", object);
    toy_array_of(&mut t, attribute, "ValueResolverChain", "Object", object);
    let unknown = t.class("UnknownValueResolver", object);
    // Review r1 of #686: a compound evaluator (its Evaluate, bound by the test, evaluates its children through
    // `find_method`, as `ow-combat`'s binding does) and an evaluator class nothing warms.
    let compound = t.class("CompoundExpressionEvaluator", evaluator);
    t.prop("Object", compound, "Expression1", 0, evaluator);
    t.prop("Object", compound, "Expression2", 0, evaluator);
    native(&mut t, compound, "Evaluate", &context(object), Some(("Bool", 0)));
    let cold = t.class("ToyColdEvaluator", evaluator);
    // Review r2 of #686: a flag evaluator whose one conditional's definition computes its flag through an
    // `EvaluationExpression` (the route `ow-skills` follows, loading what it reaches).
    let flag_definition = t.class("FlagDefinition", object);
    t.prop("Object", flag_definition, "EvaluationExpression", 0, evaluator);
    let flag = t.class("FlagExpressionEvaluator", evaluator);
    let conditional = toy_struct(&mut t, flag, "ToyFlagConditional", None);
    t.prop("Object", conditional, "FlagDefinition", 0, flag_definition);
    toy_array_of(&mut t, flag, "FlagChain", "Struct", conditional);
    let collection = t.class("EffectCollectionDefinition", object);
    let entry = toy_struct(&mut t, collection, "ConditionalParticleEffectData", None);
    // Typed as a plain object, not an evaluator, so a test can put a class with no `Evaluate` there (review r1 of
    // #686, item 2: every evaluator subclass inherits one, so only such data reaches the walk's "no Evaluate" error).
    t.prop("Object", entry, "Expression", 0, object);
    t.prop("Object", entry, "ParticleEffect", 0, system);
    let inner = t.p.next_export();
    t.prop("Array", collection, "ParticleEffects", 0, inner + 1);
    t.prop("Struct", inner, "ParticleEffects", 0, entry);
    native(&mut t, collection, "GetParticleEffect", &context(object), Some(("Object", system)));
    // A malformed collection: ParticleEffects is an int.
    let bad = t.class("BadCollection", object);
    t.prop("Int", bad, "ParticleEffects", 0, 0);
    let holder = t.class("Holder", object);
    for n in HANDLES {
        t.prop("Object", holder, n, 0, object);
    }
    let mut empty = 0i32.to_le_bytes().to_vec();
    empty.extend_from_slice(&t.none);
    let classes =
        [collection, evaluator, evaluator, evaluator, evaluator, system, system, system, bad, aee, attribute, unknown, compound, cold,
            flag, flag_definition];
    let names = [
        "ToyColl", "ToyE1", "ToyE2", "ToyE3", "ToyE4", "ToyFxA", "ToyFxB", "ToyFxD", "ToyBad", "ToyAee", "ToyAttr", "ToyRes",
        "ToyComp", "ToyCold", "ToyFlag", "ToyFlagDef",
    ];
    let exports: Vec<i32> = classes.iter().zip(names).map(|(&c, n)| t.p.add_export(c, n, empty.clone())).collect();
    let mut h = 0i32.to_le_bytes().to_vec();
    for (n, e) in HANDLES.iter().zip(&exports) {
        h.extend(t.p.object_tag(n, *e));
    }
    h.extend_from_slice(&t.none);
    t.p.add_export(holder, "ToyHolder", h);
    t.p.build()
}

/// Each `Evaluate` call: the evaluator and its context.
type Calls = Rc<RefCell<Vec<(ObjRef, Option<ObjRef>)>>>;

struct Fx {
    vm: Vm,
    dir: PathBuf,
    /// The holder's handles, in [`HANDLES`] order.
    h: Vec<ObjRef>,
    calls: Calls,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn read(vm: &Vm, o: ObjRef, name: &str) -> Value {
    crate::equip::read_prop(vm, o, name).unwrap()
}

/// `FUNC_Native | FUNC_Public`.
const NATIVE: u32 = 0x400 | 0x20000;

fn native(t: &mut ScriptToy, owner: i32, name: &str, params: &[Param], result: Option<(&str, i32)>) {
    t.function(owner, name, params, result, &[], &FunctionSpec::new(NATIVE, name), |_| None);
}

fn fx_mode(mode: ParityMode) -> Fx {
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-particle-effect-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package();
    let defs = DefStore::from_synthetic(&dir, &[("GearboxFramework.upk", &bytes)], IdentityPolicy::FirstInScanOrder, mode)
        .unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let path = ObjectPath::parse("GearboxFramework.ToyHolder").unwrap();
    let holder = vm.defs.find(&mut vm.space, &path).unwrap().unwrap();
    let h: Vec<ObjRef> = HANDLES
        .iter()
        .map(|n| match read(&vm, holder, n) {
            Value::Object(Some(o)) => o,
            other => panic!("{n}: {other:?}"),
        })
        .collect();
    assert!(h.iter().all(|&o| vm.defs.is_unloaded(&vm.space, o)), "every handle starts unloaded");
    let calls: Calls = Rc::default();
    let seen = calls.clone();
    let cold_def_handle = h[HANDLES.iter().position(|n| *n == "FlagDef").unwrap()];
    let evaluate: NativeFn = Rc::new(move |c: &mut NativeCall<'_>| {
        let me = c.this.unwrap();
        let context = match c.arg(0)? {
            Value::Object(o) => *o,
            other => panic!("{other:?}"),
        };
        seen.borrow_mut().push((me, context));
        let mode = match read(c.vm, me, "Mode") {
            Value::Int(m) => m,
            other => panic!("{other:?}"),
        };
        match mode {
            ANSWER => Ok(read(c.vm, me, "Answer")),
            WRITE_THEN_REFUSE => {
                let class = c.vm.space.heap.get(me)?.class;
                let p = c.vm.space.prop(class, "Hits").unwrap();
                c.vm.space.write(me, PropAddr::scalar(p), Value::Int(1))?;
                Err(NotYet::not_read(REFUSAL, TEST_RECORD).into())
            }
            REFUSE => Err(NotYet::not_read(REFUSAL, TEST_RECORD).into()),
            NOT_A_BOOL => Ok(Value::Int(1)),
            LOAD_COLD_CODE => {
                let _ = c.vm.find_class("GearboxFramework.ToyColdEvaluator")?;
                Ok(Value::Bool(false))
            }
            MUTATE_FLAG_TO_COLD => {
                let flag = context.expect("MUTATE_FLAG_TO_COLD passes target flag as context");
                let cls = c.vm.space.heap.get(flag)?.class;
                let p = c.vm.space.prop(cls, "FlagChain").unwrap();
                let PropKind::Array(inner) = c.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
                let PropKind::Struct(ty) = *inner else { panic!() };
                let mut entry = c.vm.space.classes.struct_defaults(ty).unwrap();
                let at = c
                    .vm
                    .space
                    .classes
                    .struct_layout(ty)
                    .unwrap()
                    .field(c.vm.space.names.find("FlagDefinition").unwrap())
                    .unwrap()
                    .0;
                entry.struct_mut().unwrap().fields[at as usize] = Value::Object(Some(cold_def_handle));
                c.vm.space.write(flag, PropAddr::scalar(p), Value::array(vec![entry]))?;
                Ok(Value::Bool(false))
            }
            other => panic!("mode {other}"),
        }
    });
    vm.register_native("ExpressionEvaluator.Evaluate(object)", evaluate).unwrap();
    let compound_seen = calls.clone();
    let compound: NativeFn = Rc::new(move |c: &mut NativeCall<'_>| {
        let me = c.this.unwrap();
        let context = c.arg(0)?.clone();
        compound_seen.borrow_mut().push((me, None));
        let mut all = true;
        for side in ["Expression1", "Expression2"] {
            if let Value::Object(Some(child)) = read(c.vm, me, side) {
                let (class, state) = (c.vm.space.heap.get(child)?.class, c.vm.space.heap.get(child)?.state);
                let f = c.vm.find_method(class, "Evaluate", state)?.expect("a child's Evaluate");
                all &= c.vm.call(f, Some(child), vec![context.clone()])?.ret == Value::Bool(true);
            }
        }
        Ok(Value::Bool(all))
    });
    vm.register_native("CompoundExpressionEvaluator.Evaluate(object)", compound).unwrap();
    let refuse: NativeFn = Rc::new(|_c: &mut NativeCall<'_>| Err(NotYet::not_read(REFUSAL, TEST_RECORD).into()));
    vm.register_native("ScriptEvaluator.Refuse()", refuse).unwrap();
    register(&mut vm).unwrap();
    Fx { vm, dir, h, calls }
}

/// The evaluator classes' code loaded, as the game has it (lane PARTICLE-EFFECT-CODE-LOAD: the native refuses cold
/// evaluator code rather than load it).
fn fx() -> Fx {
    let mut f = fx_mode(ParityMode::Off);
    for class in ["GearboxFramework.ExpressionEvaluator", "GearboxFramework.AttributeExpressionEvaluator"] {
        f.vm.find_class(class).unwrap();
    }
    f
}

/// [`fx`] with no class code warmed: the evaluators' classes have layouts (their objects load) but no code.
fn fx_cold() -> Fx {
    fx_mode(ParityMode::Off)
}

impl Fx {
    fn handle(&self, name: &str) -> ObjRef {
        self.h[HANDLES.iter().position(|n| *n == name).unwrap()]
    }

    /// The handle `name` loaded (the test's own set-up step).
    fn load(&mut self, name: &str) -> ObjRef {
        let o = self.handle(name);
        self.vm.defs.load(&mut self.vm.space, o).unwrap()
    }

    fn set(&mut self, o: ObjRef, name: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, name).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }

    /// An evaluator, loaded, with its mode and answer.
    fn evaluator(&mut self, name: &str, mode: i32, answer: bool) -> ObjRef {
        let e = self.load(name);
        self.set(e, "Mode", Value::Int(mode));
        self.set(e, "Answer", Value::Bool(answer));
        e
    }

    fn entry_type(&self, collection: ObjRef) -> StructId {
        let class = self.vm.space.heap.get(collection).unwrap().class;
        let p = self.vm.space.prop(class, "ParticleEffects").unwrap();
        match &self.vm.space.classes.decl(p).unwrap().kind {
            PropKind::Array(inner) => match **inner {
                PropKind::Struct(t) => t,
                _ => panic!(),
            },
            _ => panic!(),
        }
    }

    /// The collection loaded, holding `entries` (Expression, ParticleEffect) in order.
    fn collection(&mut self, entries: &[(Option<ObjRef>, Option<ObjRef>)]) -> ObjRef {
        let c = self.load("Coll");
        let ty = self.entry_type(c);
        let (e, p) = (self.vm.space.names.intern("Expression"), self.vm.space.names.intern("ParticleEffect"));
        let layout = self.vm.space.classes.struct_layout(ty).unwrap();
        let (ei, pi) = (layout.field(e).unwrap().0 as usize, layout.field(p).unwrap().0 as usize);
        let values = entries
            .iter()
            .map(|&(x, fx)| {
                let mut v = self.vm.space.classes.struct_defaults(ty).unwrap();
                let s = v.struct_mut().unwrap();
                s.fields[ei] = Value::Object(x);
                s.fields[pi] = Value::Object(fx);
                v
            })
            .collect();
        self.set(c, "ParticleEffects", Value::array(values));
        c
    }

    fn counters(&self) -> (u64, u64, u64) {
        (self.vm.space.heap.committed_writes(), self.vm.rng.draws(), (self.vm.defs.load_transitions() + self.vm.class_code_loads()))
    }

    fn run(&mut self, collection: ObjRef, context: Option<ObjRef>) -> Result<Option<ObjRef>, VmError> {
        get_particle_effect(&mut self.vm, collection, context)
    }

    fn called(&self) -> Vec<ObjRef> {
        self.calls.borrow().iter().map(|c| c.0).collect()
    }
}

fn not_yet(e: VmError) -> NotYet {
    match e {
        VmError::NotYet(n) => n,
        other => panic!("expected a NotYet, found {other:?}"),
    }
}

fn script_message(e: VmError) -> String {
    match e {
        VmError::Script { function, message } => {
            assert_eq!(function, GET_PARTICLE_EFFECT);
            message
        }
        other => panic!("expected a script error, found {other:?}"),
    }
}

/// Section 2: the first entry that passes, in array order; later entries are not asked.
#[test]
fn the_first_passing_entry_gives_its_effect_in_array_order() {
    let mut f = fx();
    let (a, b, d) = (f.handle("FxA"), f.handle("FxB"), f.handle("FxD"));
    let e1 = f.evaluator("E1", ANSWER, false);
    let e2 = f.evaluator("E2", ANSWER, true);
    let e3 = f.evaluator("E3", ANSWER, true);
    let c = f.collection(&[(Some(e1), Some(a)), (Some(e2), Some(b)), (Some(e3), Some(d)), (None, Some(d))]);
    let weapon = f.handle("Bad");
    assert_eq!(f.run(c, Some(weapon)).unwrap(), Some(b));
    assert_eq!(*f.calls.borrow(), vec![(e1, Some(weapon)), (e2, Some(weapon))], "the context is the argument");
}

/// Section 4, "not a stand-in": the default entry comes only after every earlier entry answered false.
#[test]
fn the_default_entry_comes_only_after_every_earlier_entry_is_evaluated() {
    let mut f = fx();
    let (a, d) = (f.handle("FxA"), f.handle("FxD"));
    let es: Vec<ObjRef> = ["E1", "E2", "E3"].iter().map(|n| f.evaluator(n, ANSWER, false)).collect();
    let mut entries: Vec<(Option<ObjRef>, Option<ObjRef>)> = es.iter().map(|&e| (Some(e), Some(a))).collect();
    entries.push((None, Some(d)));
    let c = f.collection(&entries);
    assert_eq!(f.run(c, None).unwrap(), Some(d));
    assert_eq!(f.called(), es);
    assert_eq!(f.calls.borrow()[0].1, None, "a None argument is passed as it is");
}

/// Section 2: no entry passing, or an empty array, gives None; a passing entry may hold no effect.
#[test]
fn no_passing_entry_or_an_empty_array_gives_none() {
    let mut f = fx();
    let a = f.handle("FxA");
    let e1 = f.evaluator("E1", ANSWER, false);
    let c = f.collection(&[(Some(e1), Some(a))]);
    assert_eq!(f.run(c, None).unwrap(), None);
    let c = f.collection(&[]);
    assert_eq!(f.run(c, None).unwrap(), None);
    let c = f.collection(&[(None, None), (None, Some(a))]);
    assert_eq!(f.run(c, None).unwrap(), None, "the first entry passes, with no effect");
}

/// Section 2: the effect handle is returned as stored, and the native loads and writes nothing of its own.
#[test]
fn the_effect_handle_is_returned_unloaded_and_nothing_is_written_or_loaded() {
    let mut f = fx();
    let b = f.handle("FxB");
    let e1 = f.evaluator("E1", ANSWER, true);
    let c = f.collection(&[(Some(e1), Some(b))]);
    let before = f.counters();
    assert_eq!(f.run(c, None).unwrap(), Some(b));
    assert!(f.vm.defs.is_unloaded(&f.vm.space, b), "the effect is not loaded");
    assert_eq!(f.counters(), before, "the counters, code loads included");
}

/// Lane PARTICLE-EFFECT-CODE-LOAD (#685's finding): with the evaluator's class code cold, the lookup refuses
/// `NotYet { NotRead }` before any evaluator runs, and loads no class code (and writes, draws and loads nothing).
#[test]
fn the_effect_lookup_loads_no_class_code() {
    let mut f = fx_cold();
    let b = f.handle("FxB");
    let e1 = f.evaluator("E1", ANSWER, true);
    let c = f.collection(&[(Some(e1), Some(b))]);
    let class = f.vm.space.heap.get(e1).unwrap().class;
    assert!(!f.vm.class_code_loaded(class), "the evaluator's class code is cold");
    let (before, calls) = (f.counters(), f.calls.borrow().len());
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing, n.record), (EVALUATOR_CODE_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER), RECORD));
    assert_eq!(f.counters(), before, "no write, draw, load or code load");
    assert!(!f.vm.class_code_loaded(class), "still cold");
    assert_eq!(f.calls.borrow().len(), calls, "no evaluator ran");
}

/// The same run with the code loaded (the game's case) needs no code load: the answer as before.
#[test]
fn with_the_code_loaded_the_lookup_needs_no_code_load() {
    let mut f = fx();
    let b = f.handle("FxB");
    let e1 = f.evaluator("E1", ANSWER, true);
    let c = f.collection(&[(Some(e1), Some(b))]);
    let before = f.vm.class_code_loads();
    assert_eq!(f.run(c, None).unwrap(), Some(b));
    assert_eq!(f.vm.class_code_loads(), before);
}

/// Preflight 1: an unloaded collection refuses without loading it.
#[test]
fn an_unloaded_collection_refuses_without_a_load() {
    let mut f = fx();
    let c = f.handle("Coll");
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing, n.record), (COLLECTION_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER), RECORD));
    assert!(f.vm.defs.is_unloaded(&f.vm.space, c));
    assert_eq!(f.counters(), before);
}

/// Preflight 3: an unloaded evaluator up to the first entry with no Expression refuses before any evaluator runs.
#[test]
fn an_unloaded_reachable_evaluator_refuses_before_any_evaluation() {
    let mut f = fx();
    let (a, d) = (f.handle("FxA"), f.handle("FxD"));
    let e1 = f.evaluator("E1", ANSWER, true);
    let e2 = f.handle("E2");
    let c = f.collection(&[(Some(e1), Some(a)), (Some(e2), Some(a)), (None, Some(d))]);
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing, n.record), (EVALUATOR_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER), RECORD));
    assert!(f.called().is_empty(), "E1 would pass, but the preflight comes first");
    assert!(f.vm.defs.is_unloaded(&f.vm.space, e2));
    assert_eq!(f.counters(), before);
}

/// Preflight 3: entries after the first with no Expression can never be reached, so they are not checked.
#[test]
fn an_unloaded_evaluator_after_the_default_entry_is_not_checked() {
    let mut f = fx();
    let (a, d) = (f.handle("FxA"), f.handle("FxD"));
    let e1 = f.evaluator("E1", ANSWER, false);
    let e4 = f.handle("E4");
    let c = f.collection(&[(Some(e1), Some(a)), (None, Some(d)), (Some(e4), Some(a))]);
    assert_eq!(f.run(c, None).unwrap(), Some(d));
    assert!(f.vm.defs.is_unloaded(&f.vm.space, e4));
}

/// Preflight 2: ParticleEffects declared as something else is a script error naming the field.
#[test]
fn a_malformed_declaration_is_a_script_error() {
    let mut f = fx();
    let bad = f.load("Bad");
    let m = script_message(f.run(bad, None).unwrap_err());
    assert!(m.contains("ParticleEffects"), "{m}");
}

/// The error rule: an evaluator's NotYet after a counter moved takes the mark once, kind and record kept.
#[test]
fn an_evaluator_refusal_after_a_write_is_marked_once() {
    let mut f = fx();
    let a = f.handle("FxA");
    let e1 = f.evaluator("E1", WRITE_THEN_REFUSE, false);
    let c = f.collection(&[(Some(e1), Some(a))]);
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!(n.what, format!("{}{REFUSAL}", ow_core::notyet::PARTIAL_WRITES_PREFIX));
    assert_eq!((n.missing, n.record), (Missing::NotRead, TEST_RECORD));
}

/// The error rule (#573 r1, item 1): a script evaluator that changes an array and then refuses. The array change
/// moves #518's write counter only with #518's VM instrumentation (copied here from #518), so the refusal is marked.
#[test]
fn a_script_evaluator_that_changes_an_array_then_refuses_is_marked() {
    let mut f = fx();
    let a = f.handle("FxA");
    let class = f.vm.find_class("GearboxFramework.ScriptEvaluator").unwrap();
    let e = f.vm.instantiate(class, "Scripted").unwrap();
    let c = f.collection(&[(Some(e), Some(a))]);
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!(n.what, format!("{}{REFUSAL}", ow_core::notyet::PARTIAL_WRITES_PREFIX));
    assert_eq!((n.missing, n.record), (Missing::NotRead, TEST_RECORD));
    assert_eq!(read(&f.vm, e, "Items"), Value::array(vec![Value::Int(1)]), "the script's array change happened");
}

/// The error rule: with no counter moved, the evaluator's NotYet passes through unchanged.
#[test]
fn an_evaluator_refusal_with_no_write_passes_through_unchanged() {
    let mut f = fx();
    let a = f.handle("FxA");
    let e1 = f.evaluator("E1", ANSWER, false);
    let e2 = f.evaluator("E2", REFUSE, false);
    let c = f.collection(&[(Some(e1), Some(a)), (Some(e2), Some(a))]);
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing, n.record), (REFUSAL, Missing::NotRead, TEST_RECORD));
}

/// The walk: an Evaluate that answers something other than a bool is a script error.
#[test]
fn a_non_bool_answer_is_a_script_error() {
    let mut f = fx();
    let a = f.handle("FxA");
    let e1 = f.evaluator("E1", NOT_A_BOOL, false);
    let c = f.collection(&[(Some(e1), Some(a))]);
    let m = script_message(f.run(c, None).unwrap_err());
    assert!(m.contains("returned Int"), "{m}");
}

/// The error rule: an unbound evaluator passes through unchanged.
#[test]
fn an_unbound_evaluator_passes_through_unchanged() {
    let mut f = fx();
    let a = f.handle("FxA");
    let e1 = f.load("E1");
    let unbound = f.vm.find_class("GearboxFramework.UnboundEvaluator").unwrap();
    let u = f.vm.instantiate(unbound, "Unbound").unwrap();
    let c = f.collection(&[(Some(u), Some(a)), (Some(e1), Some(a))]);
    match f.run(c, None).unwrap_err() {
        VmError::UnboundNative(key) => assert_eq!(key, "UnboundEvaluator.Evaluate(object)"),
        other => panic!("{other:?}"),
    }
}

/// The binding: called through the VM as the script calls it.
#[test]
fn the_bound_native_answers_through_the_vm() {
    let mut f = fx();
    let b = f.handle("FxB");
    let e1 = f.evaluator("E1", ANSWER, true);
    let c = f.collection(&[(Some(e1), Some(b))]);
    let class = f.vm.space.heap.get(c).unwrap().class;
    let func = f.vm.find_method(class, "GetParticleEffect", None).unwrap().unwrap();
    let weapon = f.handle("Bad");
    let r = f.vm.call(func, Some(c), vec![Value::Object(Some(weapon))]).unwrap().ret;
    assert_eq!(r, Value::Object(Some(b)));
    assert_eq!(*f.calls.borrow(), vec![(e1, Some(weapon))]);
}

/// Reference keeps the stub policy: nothing is bound.
#[test]
fn reference_binds_nothing() {
    let f = fx_mode(ParityMode::Reference);
    assert!(!f.vm.has_native(GET_PARTICLE_EFFECT));
}

impl Fx {
    /// The attribute evaluator loaded, answering `answer`, its first operand `operand`.
    fn attribute_evaluator(&mut self, operand: ObjRef, answer: bool) -> ObjRef {
        let e = self.evaluator("Aee", ANSWER, answer);
        let mut expression = read(&self.vm, e, "Expression");
        let ty = expression.as_struct().unwrap().ty;
        let id = self.vm.space.names.intern("AttributeOperand1");
        let at = self.vm.space.classes.struct_layout(ty).unwrap().field(id).unwrap().0 as usize;
        expression.struct_mut().unwrap().fields[at] = Value::Object(Some(operand));
        self.set(e, "Expression", expression);
        e
    }
}

/// Preflight rule 4 (#573 r1, item 2): an attribute evaluator's cold operand refuses before any load or evaluation.
#[test]
fn a_cold_operand_refuses_before_any_load() {
    let mut f = fx();
    let (attr, a) = (f.handle("Attr"), f.handle("FxA"));
    let e = f.attribute_evaluator(attr, true);
    let c = f.collection(&[(Some(e), Some(a))]);
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!(n.missing, Missing::NotPorted);
    assert!(n.what.starts_with("the attribute definition (") && n.what.ends_with("is not loaded (a load is a write)"), "{}", n.what);
    assert!(!ow_core::notyet::is_partial_writes(&n.what));
    assert!(f.called().is_empty(), "no evaluator ran");
    assert!(f.vm.defs.is_unloaded(&f.vm.space, attr));
    assert_eq!(f.counters(), before);
}

/// Preflight rule 4: with the operand and its resolver resident (a harness preload), a value resolver class nothing
/// implements is refused by its name before any evaluation, with no partial-writes mark.
#[test]
fn an_unimplemented_resolver_of_a_resident_operand_refuses_before_any_evaluation() {
    let mut f = fx();
    let a = f.handle("FxA");
    let attr = f.load("Attr");
    let res = f.load("Res");
    f.set(attr, "ValueResolverChain", Value::array(vec![Value::Object(Some(res))]));
    let e = f.attribute_evaluator(attr, true);
    let c = f.collection(&[(Some(e), Some(a))]);
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!(n.what, "value resolver class GearboxFramework.UnknownValueResolver");
    assert_eq!(n.missing, Missing::NotRead);
    assert!(f.called().is_empty(), "no evaluator ran");
    assert_eq!(f.counters(), before);
}

/// Review r1 of #686, item 1: a warm compound evaluator whose child's class code is cold. Rule 5 walks into the child
/// and refuses before any evaluator runs, so the compound's own dispatch (`find_method`) never loads the child's code.
#[test]
fn a_warm_compound_with_a_cold_child_refuses_before_any_evaluation() {
    let mut f = fx();
    f.vm.find_class("GearboxFramework.CompoundExpressionEvaluator").unwrap();
    let a = f.handle("FxA");
    let comp = f.load("Comp");
    let cold = f.load("Cold");
    f.set(comp, "Expression1", Value::Object(Some(cold)));
    let cold_class = f.vm.space.heap.get(cold).unwrap().class;
    assert!(!f.vm.class_code_loaded(cold_class), "the child's class code is cold");
    let c = f.collection(&[(Some(comp), Some(a))]);
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing, n.record), (EVALUATOR_CODE_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER), RECORD));
    assert_eq!(f.counters(), before, "no write, draw, load or code load");
    assert!(f.calls.borrow().is_empty(), "no evaluator ran");
    assert!(!f.vm.class_code_loaded(cold_class), "still cold");
}

/// Review r1 of #686, item 1, the warm case: with the child's code loaded the compound answers through its children,
/// and nothing loads code.
#[test]
fn a_warm_compound_with_a_warm_child_answers_and_loads_no_code() {
    let mut f = fx();
    f.vm.find_class("GearboxFramework.CompoundExpressionEvaluator").unwrap();
    let a = f.handle("FxA");
    let comp = f.load("Comp");
    let e1 = f.evaluator("E1", ANSWER, true);
    f.set(comp, "Expression1", Value::Object(Some(e1)));
    let c = f.collection(&[(Some(comp), Some(a))]);
    let before = f.counters();
    assert_eq!(f.run(c, None).unwrap(), Some(a));
    assert_eq!(f.counters(), before);
    assert_eq!(f.calls.borrow().len(), 2, "the compound, then its child");
}

/// Review r1 of #686: a warm first entry followed by a cold second entry: refused in the preflight, before the walk,
/// so zero evaluator calls.
#[test]
fn a_cold_later_entry_refuses_before_the_first_is_evaluated() {
    let mut f = fx();
    let a = f.handle("FxA");
    let e1 = f.evaluator("E1", ANSWER, false);
    let cold = f.load("Cold");
    let c = f.collection(&[(Some(e1), Some(a)), (Some(cold), Some(a))]);
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!(n.what.as_ref(), EVALUATOR_CODE_NOT_LOADED);
    assert!(f.calls.borrow().is_empty(), "zero evaluator calls");
}

/// Review r1 of #686, item 2: an entry that passes answers even when a later, warm entry's class has no `Evaluate`:
/// that script error belongs to the walk, which never reaches it.
#[test]
fn a_later_warm_entry_without_evaluate_does_not_stop_an_earlier_pass() {
    let mut f = fx();
    f.vm.find_class("GearboxFramework.ParticleSystem").unwrap();
    let (a, d) = (f.handle("FxA"), f.load("FxD"));
    let e1 = f.evaluator("E1", ANSWER, true);
    let c = f.collection(&[(Some(e1), Some(a)), (Some(d), Some(a))]);
    assert_eq!(f.run(c, None).unwrap(), Some(a));
    // Reached, the same entry is the walk's script error.
    let e2 = f.evaluator("E2", ANSWER, false);
    let c = f.collection(&[(Some(e2), Some(a)), (Some(d), Some(a))]);
    let m = script_message(f.run(c, None).unwrap_err());
    assert!(m.contains("has no Evaluate"), "{m}");
}

/// Review r2 of #686: a warm flag evaluator whose definition's `EvaluationExpression` is a cold evaluator. The flag
/// evaluator's own route loads what it reaches and dispatches the child through a lookup that can load code, so rule 5
/// refuses the flag node itself: zero evaluator calls, every counter (code loads included) unchanged, the child cold.
#[test]
fn a_warm_flag_evaluator_with_a_cold_child_refuses_before_any_evaluation() {
    let mut f = fx();
    f.vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
    let a = f.handle("FxA");
    let (flag, definition, cold) = (f.load("Flag"), f.load("FlagDef"), f.load("Cold"));
    f.set(definition, "EvaluationExpression", Value::Object(Some(cold)));
    let class = f.vm.space.heap.get(flag).unwrap().class;
    let p = f.vm.space.prop(class, "FlagChain").unwrap();
    let PropKind::Array(inner) = f.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
    let PropKind::Struct(ty) = *inner else { panic!() };
    let mut entry = f.vm.space.classes.struct_defaults(ty).unwrap();
    let at = f.vm.space.classes.struct_layout(ty).unwrap().field(f.vm.space.names.find("FlagDefinition").unwrap()).unwrap().0;
    entry.struct_mut().unwrap().fields[at as usize] = Value::Object(Some(definition));
    f.set(flag, "FlagChain", Value::array(vec![entry]));
    let cold_class = f.vm.space.heap.get(cold).unwrap().class;
    let c = f.collection(&[(Some(flag), Some(a))]);
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing, n.record), (EVALUATOR_CODE_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER), RECORD));
    assert_eq!(f.counters(), before, "no write, draw, load or code load");
    assert!(f.calls.borrow().is_empty(), "zero evaluator calls");
    assert!(!f.vm.class_code_loaded(cold_class), "the child is still cold");
}

/// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §6 transitive preflight for `FlagExpressionEvaluator`:
/// - Unloaded `FlagDefinition` refuses `EVALUATOR_NOT_LOADED` write-free before any evaluation.
/// - Non-empty `ContextResolverChain` retains write-free `EVALUATOR_CHILDREN_NOT_PROVEN` refusal because the resolver's
///   runtime output object cannot be proven resident statically.
/// - `ObjectFunctionFlagValueResolver` with cold `FunctionCall` class code on `context` refuses
///   `EVALUATOR_CODE_NOT_LOADED` write-free.
/// - Direct and archetype-inherited decode skips on `ParticleEffects` / `FlagChain` refuse typed `NotRead`.
#[test]
fn flag_evaluator_transitive_preflight_and_decode_skip_guards() {
    use ow_package::testkit::{Export, ints};

    // 1. Unloaded FlagDefinition -> EVALUATOR_NOT_LOADED (LayerAbsent(DEFS_LAYER)), zero loads.
    let mut f = fx();
    f.vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
    let a = f.handle("FxA");
    let flag = f.load("Flag");
    let cold_def = f.handle("FlagDef");
    assert!(f.vm.defs.is_unloaded(&f.vm.space, cold_def));
    let class = f.vm.space.heap.get(flag).unwrap().class;
    let p = f.vm.space.prop(class, "FlagChain").unwrap();
    let PropKind::Array(inner) = f.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
    let PropKind::Struct(ty) = *inner else { panic!() };
    let mut entry = f.vm.space.classes.struct_defaults(ty).unwrap();
    let at = f.vm.space.classes.struct_layout(ty).unwrap().field(f.vm.space.names.find("FlagDefinition").unwrap()).unwrap().0;
    entry.struct_mut().unwrap().fields[at as usize] = Value::Object(Some(cold_def));
    f.set(flag, "FlagChain", Value::array(vec![entry]));
    let c = f.collection(&[(Some(flag), Some(a))]);
    let before = f.counters();
    let n = not_yet(f.run(c, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing), (EVALUATOR_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER)));
    assert_eq!(f.counters(), before);
    assert!(f.vm.defs.is_unloaded(&f.vm.space, cold_def));

    // 2. Standalone package testing ContextResolverChain refusal, ObjectFunctionFlagValueResolver cold FunctionCall
    //    class code, TimeSeconds cold operand, and direct + inherited decode skips on ParticleEffects & FlagChain.
    let dir = std::env::temp_dir().join(format!(
        "ow-inventory-flag-preflight-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "ScriptStruct",
            "BoolProperty",
            "IntProperty",
            "FloatProperty",
            "StrProperty",
            "ObjectProperty",
            "StructProperty",
            "ArrayProperty",
        ]);
        let obj = t.class("Object", 0);
        let sys = t.class("ParticleSystem", obj);
        let eval = t.class("ExpressionEvaluator", obj);
        native(&mut t, eval, "Evaluate", &[Param { type_ref: obj, ..Param::new("Object", "ContextObject") }], Some(("Bool", 0)));
        let init_s = toy_struct(&mut t, obj, "AttributeInitializationData", None);
        t.prop("Float", init_s, "BaseValueConstant", 0, 0);
        t.prop("Object", init_s, "BaseValueAttribute", 0, obj);
        t.prop("Object", init_s, "InitializationDefinition", 0, obj);
        t.prop("Float", init_s, "BaseValueScaleConstant", 0, 0);
        let obj_fn_vr = t.class("ObjectFunctionFlagValueResolver", obj);
        t.prop("Str", obj_fn_vr, "FunctionCall", 0, 0);
        let fdef = t.class("FlagDefinition", obj);
        t.prop("Object", fdef, "EvaluationExpression", 0, eval);
        toy_array_of(&mut t, fdef, "ContextResolverChain", "Object", obj);
        t.prop("Object", fdef, "ValueResolver", 0, obj);
        let flag_cls = t.class("FlagExpressionEvaluator", eval);
        let cond_s = toy_struct(&mut t, flag_cls, "FlagEvalConditional", None);
        t.prop("Object", cond_s, "FlagDefinition", 0, fdef);
        t.prop("Struct", cond_s, "TimeSeconds", 0, init_s);
        toy_array_of(&mut t, flag_cls, "FlagChain", "Struct", cond_s);
        let coll = t.class("EffectCollectionDefinition", obj);
        let entry_s = toy_struct(&mut t, coll, "ConditionalParticleEffectData", None);
        t.prop("Object", entry_s, "Expression", 0, obj);
        t.prop("Object", entry_s, "ParticleEffect", 0, sys);
        toy_array_of(&mut t, coll, "ParticleEffects", "Struct", entry_s);
        let cold_ctx = t.class("ColdCtx", obj);
        native(&mut t, cold_ctx, "IsToyReady", &[], Some(("Bool", 0)));

        let mut empty = ints(&[0]);
        empty.extend_from_slice(&t.none);
        let cold_attr_e = t.p.add_export(obj, "ColdAttr", empty.clone());
        t.p.add_export(cold_ctx, "ToyColdCtx", empty.clone());
        let holder_cls = t.class("Holder", obj);
        t.prop("Object", holder_cls, "Target", 0, obj);
        let mut h_body = ints(&[0]);
        h_body.extend(t.p.object_tag("Target", cold_attr_e));
        h_body.extend_from_slice(&t.none);
        t.p.add_export(holder_cls, "ToyHolder", h_body);

        let mut skip_coll = ints(&[0]);
        skip_coll.extend(t.p.tag("ParticleEffects", "IntProperty", &ints(&[1, 2])));
        skip_coll.extend_from_slice(&t.none);
        let arch_coll = t.p.add_export(coll, "Coll_SkipDirect", skip_coll);
        let mut inh_coll = Export::new(coll, "Coll_SkipInherited", empty.clone());
        inh_coll.archetype = arch_coll;
        t.p.add_export_with(inh_coll);

        let mut skip_flag = ints(&[0]);
        skip_flag.extend(t.p.tag("FlagChain", "IntProperty", &ints(&[1, 2])));
        skip_flag.extend_from_slice(&t.none);
        let arch_flag = t.p.add_export(flag_cls, "Flag_SkipDirect", skip_flag);
        let mut inh_flag = Export::new(flag_cls, "Flag_SkipInherited", empty.clone());
        inh_flag.archetype = arch_flag;
        t.p.add_export_with(inh_flag);

        t.build()
    };
    let defs = DefStore::from_synthetic(&dir, &[("GearboxFramework.upk", pkg.as_slice())], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let flag_cls = vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
    let fdef_cls = vm.find_class("GearboxFramework.FlagDefinition").unwrap();
    let vr_cls = vm.find_class("GearboxFramework.ObjectFunctionFlagValueResolver").unwrap();
    let coll_cls = vm.find_class("GearboxFramework.EffectCollectionDefinition").unwrap();
    let obj_cls = vm.find_class("GearboxFramework.Object").unwrap();
    let set_f = |vm: &mut Vm, o: ObjRef, name: &str, v: Value| {
        let cls = vm.space.heap.get(o).unwrap().class;
        let p = vm.space.prop(cls, name).unwrap();
        vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    };
    let make_coll_for = |vm: &mut Vm, expr: ObjRef| -> ObjRef {
        let c = vm.space.alloc(coll_cls, "C", None, ow_object::heap::Origin::Runtime).unwrap();
        let p = vm.space.prop(coll_cls, "ParticleEffects").unwrap();
        let PropKind::Array(inner) = vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
        let PropKind::Struct(ty) = *inner else { panic!() };
        let mut entry = vm.space.classes.struct_defaults(ty).unwrap();
        let ei = vm.space.classes.struct_layout(ty).unwrap().field(vm.space.names.find("Expression").unwrap()).unwrap().0 as usize;
        entry.struct_mut().unwrap().fields[ei] = Value::Object(Some(expr));
        set_f(vm, c, "ParticleEffects", Value::array(vec![entry]));
        c
    };
    let make_flag_with = |vm: &mut Vm, def: Option<ObjRef>, ts_attr: Option<ObjRef>| -> ObjRef {
        let fl = vm.space.alloc(flag_cls, "Fl", None, ow_object::heap::Origin::Runtime).unwrap();
        let p = vm.space.prop(flag_cls, "FlagChain").unwrap();
        let PropKind::Array(inner) = vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
        let PropKind::Struct(ty) = *inner else { panic!() };
        let mut cond = vm.space.classes.struct_defaults(ty).unwrap();
        let layout = vm.space.classes.struct_layout(ty).unwrap();
        let di = layout.field(vm.space.names.find("FlagDefinition").unwrap()).unwrap().0 as usize;
        let ti = layout.field(vm.space.names.find("TimeSeconds").unwrap()).unwrap().0 as usize;
        cond.struct_mut().unwrap().fields[di] = Value::Object(def);
        if let Some(attr) = ts_attr {
            let ts_ty = cond.struct_mut().unwrap().fields[ti].as_struct().unwrap().ty;
            let ai = vm
                .space
                .classes
                .struct_layout(ts_ty)
                .unwrap()
                .field(vm.space.names.find("BaseValueAttribute").unwrap())
                .unwrap()
                .0 as usize;
            cond.struct_mut().unwrap().fields[ti].struct_mut().unwrap().fields[ai] = Value::Object(Some(attr));
        }
        set_f(vm, fl, "FlagChain", Value::array(vec![cond]));
        fl
    };

    // 2a. Non-empty ContextResolverChain -> EVALUATOR_CHILDREN_NOT_PROVEN (LayerAbsent(DEFS_LAYER)).
    let res = vm.space.alloc(obj_cls, "Res", None, ow_object::heap::Origin::Runtime).unwrap();
    let fdef_ctx = vm.space.alloc(fdef_cls, "DefCtx", None, ow_object::heap::Origin::Runtime).unwrap();
    set_f(&mut vm, fdef_ctx, "ContextResolverChain", Value::array(vec![Value::Object(Some(res))]));
    let fl_ctx = make_flag_with(&mut vm, Some(fdef_ctx), None);
    let c_ctx = make_coll_for(&mut vm, fl_ctx);
    let n = not_yet(get_particle_effect(&mut vm, c_ctx, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing), (EVALUATOR_CHILDREN_NOT_PROVEN, Missing::LayerAbsent(DEFS_LAYER)));

    // 2b. ObjectFunctionFlagValueResolver with cold FunctionCall class code on context -> EVALUATOR_CODE_NOT_LOADED!
    let cold_ctx_obj = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.ToyColdCtx").unwrap()).unwrap().unwrap();
    vm.defs.ensure_loaded(&mut vm.space, cold_ctx_obj).unwrap();
    let vr = vm.space.alloc(vr_cls, "VR", None, ow_object::heap::Origin::Runtime).unwrap();
    set_f(&mut vm, vr, "FunctionCall", Value::Str("IsToyReady".into()));
    let fdef_vr = vm.space.alloc(fdef_cls, "DefVR", None, ow_object::heap::Origin::Runtime).unwrap();
    set_f(&mut vm, fdef_vr, "ValueResolver", Value::Object(Some(vr)));
    let fl_vr = make_flag_with(&mut vm, Some(fdef_vr), None);
    let c_vr = make_coll_for(&mut vm, fl_vr);
    let code_before = vm.class_code_loads();
    let n = not_yet(get_particle_effect(&mut vm, c_vr, Some(cold_ctx_obj)).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing), (EVALUATOR_CODE_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER)));
    assert_eq!(vm.class_code_loads(), code_before, "cold FunctionCall class code was not loaded");

    // 2c. TimeSeconds holding an unloaded BaseValueAttribute -> EVALUATOR_NOT_LOADED (LayerAbsent(DEFS_LAYER))!
    let holder = vm.defs.find(&mut vm.space, &ObjectPath::parse("GearboxFramework.ToyHolder").unwrap()).unwrap().unwrap();
    let Value::Object(Some(cold_attr)) = read(&vm, holder, "Target") else { panic!() };
    assert!(vm.defs.is_unloaded(&vm.space, cold_attr));
    let fl_ts = make_flag_with(&mut vm, None, Some(cold_attr));
    let c_ts = make_coll_for(&mut vm, fl_ts);
    let n = not_yet(get_particle_effect(&mut vm, c_ts, None).unwrap_err());
    assert_eq!((n.what.as_ref(), n.missing), (EVALUATOR_NOT_LOADED, Missing::LayerAbsent(DEFS_LAYER)));
    assert!(vm.defs.is_unloaded(&vm.space, cold_attr), "TimeSeconds operand stayed unloaded");

    // 2d. Direct & archetype-inherited decode skips on ParticleEffects and FlagChain -> NotRead!
    for path in ["GearboxFramework.Coll_SkipDirect", "GearboxFramework.Coll_SkipInherited"] {
        let skipped = vm.defs.find(&mut vm.space, &ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        let n = not_yet(get_particle_effect(&mut vm, skipped, None).unwrap_err());
        assert_eq!(n.missing, Missing::NotRead, "{path}: {n}");
        assert!(n.what.contains("ParticleEffects"), "{path}: {n}");
    }
    for path in ["GearboxFramework.Flag_SkipDirect", "GearboxFramework.Flag_SkipInherited"] {
        let skipped_fl = vm.defs.find(&mut vm.space, &ObjectPath::parse(path).unwrap()).unwrap().unwrap();
        let c_skip = make_coll_for(&mut vm, skipped_fl);
        let n = not_yet(get_particle_effect(&mut vm, c_skip, None).unwrap_err());
        assert_eq!(n.missing, Missing::NotRead, "{path}: {n}");
        assert!(n.what.contains("FlagChain"), "{path}: {n}");
    }

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Sol r1 Findings 1 & 2:
/// 1. Cyclic `FlagExpressionEvaluator` graphs (both self-cycle `FlagA -> DefA -> FlagA` and two-node cycle
///    `FlagA -> DefA -> FlagB -> DefB -> FlagA`) are rejected write-free in `check_dispatch` via 3-color DFS
///    instead of looping/overflowing the Rust stack.
/// 2. A warm nested `AttributeExpressionEvaluator` inside a `FlagExpressionEvaluator` with a cold operand is refused
///    load-free in preflight (zero loads, zero writes).
/// 3. An earlier evaluator callback that mutates a later entry's flag definition to a cold handle is caught before
///    dispatching the later entry (zero loads, `.after_partial_writes()` reported).
/// 4. An earlier evaluator callback that loads class code (`vm.class_code_loads()`) causes a subsequent `NotYet`
///    refusal to carry the partial-writes prefix.
#[test]
fn sol_r1_flag_cycles_nested_attr_operands_callback_mutation_and_code_load_counter() {
    // Helper to set FlagChain[0].FlagDefinition on a FlagExpressionEvaluator.
    let set_flag_def = |f: &mut Fx, flag: ObjRef, def: ObjRef| {
        let class = f.vm.space.heap.get(flag).unwrap().class;
        let p = f.vm.space.prop(class, "FlagChain").unwrap();
        let PropKind::Array(inner) = f.vm.space.classes.decl(p).unwrap().kind.clone() else { panic!() };
        let PropKind::Struct(ty) = *inner else { panic!() };
        let mut entry = f.vm.space.classes.struct_defaults(ty).unwrap();
        let at = f.vm.space.classes.struct_layout(ty).unwrap().field(f.vm.space.names.find("FlagDefinition").unwrap()).unwrap().0;
        entry.struct_mut().unwrap().fields[at as usize] = Value::Object(Some(def));
        f.set(flag, "FlagChain", Value::array(vec![entry]));
    };

    // 1a. Self-cycle (`Flag -> FlagDef -> Flag`): rejected write-free as VmError::Script.
    {
        let mut f = fx();
        f.vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
        let a = f.handle("FxA");
        let flag = f.load("Flag");
        let def = f.load("FlagDef");
        f.set(def, "EvaluationExpression", Value::Object(Some(flag)));
        set_flag_def(&mut f, flag, def);
        let c = f.collection(&[(Some(flag), Some(a))]);
        let before = f.counters();
        let m = script_message(f.run(c, None).unwrap_err());
        assert!(m.contains("loops back"), "expected cycle refusal, got {m}");
        assert_eq!(f.counters(), before);
        assert!(f.calls.borrow().is_empty());
    }

    // 1b. Two-node cycle (`FlagA -> DefA -> FlagB -> DefB -> FlagA`): rejected write-free as VmError::Script.
    {
        let mut f = fx();
        let flag_cls = f.vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
        let def_cls = f.vm.find_class("GearboxFramework.FlagDefinition").unwrap();
        let a = f.handle("FxA");
        let flag_a = f.vm.space.alloc(flag_cls, "FlagA", None, ow_object::heap::Origin::Runtime).unwrap();
        let flag_b = f.vm.space.alloc(flag_cls, "FlagB", None, ow_object::heap::Origin::Runtime).unwrap();
        let def_a = f.vm.space.alloc(def_cls, "DefA", None, ow_object::heap::Origin::Runtime).unwrap();
        let def_b = f.vm.space.alloc(def_cls, "DefB", None, ow_object::heap::Origin::Runtime).unwrap();
        f.set(def_a, "EvaluationExpression", Value::Object(Some(flag_b)));
        f.set(def_b, "EvaluationExpression", Value::Object(Some(flag_a)));
        set_flag_def(&mut f, flag_a, def_a);
        set_flag_def(&mut f, flag_b, def_b);
        let c = f.collection(&[(Some(flag_a), Some(a))]);
        let before = f.counters();
        let m = script_message(f.run(c, None).unwrap_err());
        assert!(m.contains("loops back"), "expected two-node cycle refusal, got {m}");
        assert_eq!(f.counters(), before);
        assert!(f.calls.borrow().is_empty());
    }

    // 2. Warm nested `AttributeExpressionEvaluator` inside `FlagExpressionEvaluator` with a cold operand ->
    //    refused in preflight with zero loads, zero writes, zero calls!
    {
        let mut f = fx();
        f.vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
        f.vm.find_class(ATTRIBUTE_EVALUATOR).unwrap();
        let a = f.handle("FxA");
        let flag = f.load("Flag");
        let def = f.load("FlagDef");
        let attr_eval = f.load("Aee");
        let cold_op = f.handle("Attr");
        assert!(f.vm.defs.is_unloaded(&f.vm.space, cold_op));
        let attr_cls = f.vm.space.heap.get(attr_eval).unwrap().class;
        let ep = f.vm.space.prop(attr_cls, "Expression").unwrap();
        let PropKind::Struct(expr_ty) = f.vm.space.classes.decl(ep).unwrap().kind else { panic!() };
        let mut expr_val = f.vm.space.classes.struct_defaults(expr_ty).unwrap();
        let op1_idx = f
            .vm
            .space
            .classes
            .struct_layout(expr_ty)
            .unwrap()
            .field(f.vm.space.names.find("AttributeOperand1").unwrap())
            .unwrap()
            .0 as usize;
        expr_val.struct_mut().unwrap().fields[op1_idx] = Value::Object(Some(cold_op));
        f.set(attr_eval, "Expression", expr_val);
        f.set(def, "EvaluationExpression", Value::Object(Some(attr_eval)));
        set_flag_def(&mut f, flag, def);
        let c = f.collection(&[(Some(flag), Some(a))]);
        let before = f.counters();
        let err = f.run(c, None).unwrap_err();
        assert!(matches!(err, VmError::NotYet(_)), "expected NotYet for cold nested operand, got {err:?}");
        assert_eq!(f.counters(), before, "zero writes, draws, loads, or code loads");
        assert!(f.vm.defs.is_unloaded(&f.vm.space, cold_op), "nested operand stayed unloaded");
        assert!(f.calls.borrow().is_empty());
    }

    // 3. Earlier evaluator callback mutating a later entry's `FlagDefinition` to a cold handle -> re-checked before
    //    dispatching the later entry, refuses load-free and marks `.after_partial_writes()`!
    {
        let mut f = fx();
        let flag_cls = f.vm.find_class("GearboxFramework.FlagExpressionEvaluator").unwrap();
        let def_cls = f.vm.find_class("GearboxFramework.FlagDefinition").unwrap();
        let a = f.handle("FxA");
        let flag = f.vm.space.alloc(flag_cls, "FlagRuntime", None, ow_object::heap::Origin::Runtime).unwrap();
        let warm_def = f.vm.space.alloc(def_cls, "WarmDef", None, ow_object::heap::Origin::Runtime).unwrap();
        let cold_def = f.handle("FlagDef");
        assert!(f.vm.defs.is_unloaded(&f.vm.space, cold_def));
        set_flag_def(&mut f, flag, warm_def);

        let mutator = f.evaluator("E1", MUTATE_FLAG_TO_COLD, false);
        let c = f.collection(&[(Some(mutator), Some(a)), (Some(flag), Some(a))]);
        let loads_before = f.vm.defs.load_transitions();
        let n = not_yet(f.run(c, Some(flag)).unwrap_err());
        assert!(n.what.starts_with("stopped after partial writes: "), "got {}", n.what);
        assert!(n.what.contains(EVALUATOR_NOT_LOADED), "got {}", n.what);
        assert_eq!(f.vm.defs.load_transitions(), loads_before, "cold handle must not be loaded");
        assert!(f.vm.defs.is_unloaded(&f.vm.space, cold_def));
    }

    // 4. `counters(vm)` includes `vm.class_code_loads()`: an earlier evaluator that loads class code (with zero heap
    //    writes / RNG draws / def loads) causes a subsequent `NotYet` refusal to carry the partial-writes prefix!
    {
        let mut f = fx();
        let a = f.handle("FxA");
        let code_loader = f.evaluator("E1", LOAD_COLD_CODE, false);
        let failer = f.evaluator("E2", REFUSE, false);
        let c = f.collection(&[(Some(code_loader), Some(a)), (Some(failer), Some(a))]);
        let w0 = f.vm.space.heap.committed_writes();
        let l0 = f.vm.defs.load_transitions();
        let code0 = f.vm.class_code_loads();
        let n = not_yet(f.run(c, None).unwrap_err());
        assert_eq!(f.vm.space.heap.committed_writes(), w0, "zero heap writes");
        assert_eq!(f.vm.defs.load_transitions(), l0, "zero def loads");
        assert!(f.vm.class_code_loads() > code0, "class code was loaded");
        assert!(
            n.what.starts_with("stopped after partial writes: "),
            "class_code_loads() must mark subsequent NotYet as partial writes, got {}",
            n.what
        );
    }
}
