//! Tests of running behavior lists outside the kernel (decision 2026-11-19-54) on invented classes, structs and
//! natives (AGENTS.md rule 9). The toy `ApplyBehavior` is a native that logs what it got; the game's is script, which
//! these rules only call. AI-assisted (Claude Code).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, CPF_OPT, CPF_OUT, CPF_PARM, FunctionSpec, Param, ScriptToy};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{FunctionDecl, NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::kernel::natives::{OUTPUT_LINK, Pack, collect};

const NATIVE: u32 = 0x400 | 0x20000;

thread_local! {
    /// The inner behaviour the toy `Nester` walks (review r2 of #808, item 3).
    static NESTED: Cell<Option<ObjRef>> = const { Cell::new(None) };
}

static NEXT: AtomicU32 = AtomicU32::new(0);

struct Toy {
    vm: Vm,
    dir: PathBuf,
    behavior: ClassId,
    info: StructId,
    params: StructId,
    context: StructId,
    sm_entry: StructId,
    log: Rc<RefCell<Vec<String>>>,
    local: Rc<Cell<bool>>,
}

fn param(vm: &mut Vm, name: &str, kind: PropKind, flags: u64) -> PropertyDecl {
    PropertyDecl::new(vm.space.names.intern(name), kind).with_flags(PropertyDecl::PARAM | flags)
}

fn declare(vm: &mut Vm, path: &str, owner: ClassId, params: Vec<PropertyDecl>, result: Option<PropKind>) -> FuncId {
    let key = format!("{path}()");
    let mut d = FunctionDecl::native(ObjectPath::parse(path).unwrap(), key)
        .with_owner(owner)
        .with_params(params);
    if let Some(k) = result {
        d = d.with_result(
            PropertyDecl::new(vm.space.names.intern("ReturnValue"), k)
                .with_flags(PropertyDecl::PARAM | PropertyDecl::OUT | PropertyDecl::RETURN),
        );
    }
    vm.declare_function(d).unwrap()
}

fn name_of(vm: &Vm, o: Option<ObjRef>) -> String {
    match o {
        Some(o) => vm.space.names.text(vm.space.heap.get(o).unwrap().name).into_owned(),
        None => "-".to_string(),
    }
}

fn read(vm: &Vm, v: &Value, field: &str) -> Value {
    struct_field(vm, v, field).cloned().unwrap()
}

fn with(vm: &Vm, v: &Value, field: &str, x: Value) -> Value {
    let s = v.as_struct().unwrap();
    let layout = vm.space.classes.struct_layout(s.ty).unwrap();
    let (entry, _) = layout.field(vm.space.names.find(field).unwrap()).unwrap();
    let mut out = StructValue::clone(s);
    out.fields[entry as usize] = x;
    Value::Struct(Rc::new(out))
}

/// The invented package: the classes a script dispatch reaches (`find_method` reads package code only) and the structs
/// their parameters name. `ToyBehavior.ApplyBehavior` and `ToyController.IsLocalController` are natives here, given
/// bodies by the test.
fn package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "IntProperty",
        "FloatProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
        "Enum",
    ]);
    let object = t.class("Object", 0);
    let info = toy_struct(&mut t, object, "BehaviorKernelInfo", None);
    t.prop("Bool", info, "bIsInitialRunOfThisBehavior", 0, 0);
    t.prop("Float", info, "NextExecutionDelayTime", 0, 0);
    t.prop("Int", info, "ToyCounter", 0, 0);
    let params = toy_struct(&mut t, object, "BehaviorParameters", None);
    t.prop("Int", params, "ToyTag", 0, 0);
    let context = toy_struct(&mut t, object, "BehaviorContextData", None);
    t.prop("Byte", context, "BehaviorContext", 0, 0);
    t.prop("Name", context, "InstancedDataContextName", 0, 0);
    t.prop("Object", context, "ContextObject", 0, object);
    let entry = toy_struct(&mut t, object, "SMBehavior", None);
    toy_array_of(&mut t, entry, "Behaviors", "Object", object);
    for f in ["PlayServer", "PlayClient", "PlayLocal"] {
        t.prop("Bool", entry, f, 0, 0);
    }
    let base = t.class("BehaviorBase", object);
    let behavior = t.class("ToyBehavior", base);
    // Review of #808: a field the toy Writer behaviour writes (a heap write the write-aware policy counts).
    t.prop("Int", behavior, "ToyWrites", 0, 0);
    // Review r2 of #808: a behaviour subclass a test leaves cold (its layout only, no class code).
    t.class("ToyColdBehavior", behavior);
    let with_ref = |kind: &str, name: &str, flags: u64, type_ref: i32| Param { flags, type_ref, ..Param::new(kind, name) };
    let apply = [
        with_ref("Object", "SelfObject", 0, object),
        with_ref("Struct", "KernelInfo", CPF_OUT, info),
        with_ref("Object", "MyInstigatorObject", 0, object),
        with_ref("Object", "OtherEventParticipantObject", 0, object),
        with_ref("Struct", "EventData", 0, params),
    ];
    let spec = FunctionSpec::new(NATIVE, "ApplyBehavior");
    t.function(behavior, "ApplyBehavior", &apply, None, &[], &spec, |_| None);
    let world = t.class("ToyWorldInfo", object);
    // The net-mode enum in an order unlike the game's, so a rule that used a constant would fail: NM_Client is 2 here.
    let mut payload = ow_package::testkit::ints(&[0]);
    payload.extend_from_slice(&t.none);
    let modes = ["NM_Standalone", "NM_ListenServer", "NM_Client"];
    payload.extend(ow_package::testkit::ints(&[0, modes.len() as i32]));
    for m in modes {
        let bytes = t.p.fname(m, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = ow_package::testkit::Export::new(t.import("Enum"), "ENetMode", payload);
    e.outer = world;
    let net_mode = t.p.add_export_with(e);
    t.prop("Byte", world, "NetMode", 0, net_mode);
    // Named Controller, so its native query's key is the allow-listed `Controller.IsLocalController()`.
    let controller = t.class("Controller", object);
    let spec = FunctionSpec::new(NATIVE, "IsLocalController");
    t.function(controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| None);
    // A behavior whose script ApplyBehavior takes its instigator as a static array of 2 (the call-entry check, review r2
    // of #439, item 3), and a controller whose IsLocalController is script (item 2).
    let array_behavior = t.class("ToyArrayBehavior", base);
    let script_spec = FunctionSpec::new(0x1 | 0x2 | 0x20000, "ApplyBehavior");
    let ids = t.function(array_behavior, "ApplyBehavior", &apply, None, &[], &script_spec, |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    let instigator = ids.get("MyInstigatorObject");
    let mut payload = ow_package::testkit::ints(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend_from_slice(&ow_package::testkit::ints(&[0, 2]));
    payload.extend_from_slice(&0x80u64.to_le_bytes());
    payload.extend_from_slice(&t.none);
    payload.extend_from_slice(&ow_package::testkit::ints(&[0, object]));
    t.p.set_payload(instigator, payload);
    // A subclass with its own bound native query (not on the allow-list: review r3 of #439, item 1).
    let sub_controller = t.class("ToySubController", controller);
    let spec = FunctionSpec::new(NATIVE, "IsLocalController");
    t.function(sub_controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| None);
    // A behavior whose ApplyBehavior is a native nothing binds (review r3 of #439, item 2).
    let unbound_behavior = t.class("ToyUnboundBehavior", base);
    let spec = FunctionSpec::new(NATIVE, "ApplyBehavior");
    t.function(unbound_behavior, "ApplyBehavior", &apply, None, &[], &spec, |_| None);
    let script_controller = t.class("ToyScriptController", controller);
    let spec = FunctionSpec::new(0x1 | 0x2 | 0x20000, "IsLocalController");
    t.function(script_controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });
    let pawn_base = t.class("Pawn", object);
    let pawn = t.class("ToyPawn", pawn_base);
    t.prop("Object", pawn, "WorldInfo", 0, world);
    t.prop("Object", pawn, "Controller", 0, controller);
    t.class("InstanceDataHelper", object);
    // The instance-data interface and a class that implements it (by the structural rule synthetic packages use).
    for owner in [t.class("IInstanceData", object), t.class("ToyInstanced", object)] {
        let spec = FunctionSpec::new(NATIVE, "GetToyInstanceData");
        t.function(owner, "GetToyInstanceData", &[], None, &[], &spec, |_| None);
    }
    // Holds the structs no function names, so their layouts load with it.
    let holder = t.class("ToyHolder", object);
    t.prop("Struct", holder, "Context", 0, context);
    t.prop("Struct", holder, "Entry", 0, entry);
    t.build()
}

/// A second invented package with its own `Controller` class, so its native query shares the bare key
/// `Controller.IsLocalController()` with the stock one (review r1 of #519, item 1).
fn other_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "BoolProperty"]);
    // A subclass of the stock controller, so it fits the pawn's Controller field, under the same class name.
    let engine = t.p.add_import("Core", "Package", 0, "Engine");
    let stock = t.p.add_import("Core", "Class", engine, "Controller");
    let controller = t.class("Controller", stock);
    let spec = FunctionSpec::new(NATIVE, "IsLocalController");
    t.function(controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| None);
    t.build()
}

fn toy(mode: ParityMode) -> Toy {
    toy_with(mode, &[])
}

fn toy_with(mode: ParityMode, extra: &[(&str, &[u8])]) -> Toy {
    let dir = std::env::temp_dir().join(format!("ow-behavior-run-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let bytes = package();
    let mut packages: Vec<(&str, &[u8])> = vec![("Engine.upk", &bytes)];
    packages.extend_from_slice(extra);
    let defs = DefStore::from_synthetic(&dir, &packages, IdentityPolicy::FirstInScanOrder, mode).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), mode);
    let object = vm.find_class("Engine.Object").unwrap();
    let base = vm.find_class("Engine.BehaviorBase").unwrap();
    let behavior = vm.find_class("Engine.ToyBehavior").unwrap();
    let controller = vm.find_class("Engine.Controller").unwrap();
    let helper = vm.find_class("Engine.InstanceDataHelper").unwrap();
    let apply = vm.find_method(behavior, "ApplyBehavior", None).unwrap().unwrap();
    let is_local = vm.find_method(controller, "IsLocalController", None).unwrap().unwrap();
    let kind_of = |vm: &Vm, i: usize| vm.function(apply).unwrap().params[i].kind.clone();
    let (info, params) = match (kind_of(&vm, 1), kind_of(&vm, 4)) {
        (PropKind::Struct(a), PropKind::Struct(b)) => (a, b),
        other => panic!("{other:?}"),
    };
    let holder = vm.find_class("Engine.ToyHolder").unwrap();
    let struct_of = |vm: &Vm, name: &str| match vm.space.prop(holder, name).and_then(|p| vm.space.classes.decl(p)).map(|d| d.kind.clone()) {
        Some(PropKind::Struct(s)) => s,
        other => panic!("no struct {name}: {other:?}"),
    };
    let context = struct_of(&vm, "Context");
    let sm_entry = struct_of(&vm, "Entry");
    let sm = vm
        .space
        .classes
        .define(
            "GearboxFramework.SpecialMoveComponent",
            Some(object),
            vec![PropertyDecl::new(vm.space.names.intern("SMI"), PropKind::Object { class: object })],
        )
        .unwrap();
    let kernel = vm.space.classes.define("GearboxFramework.BehaviorKernel", Some(object), vec![]).unwrap();
    let anim = vm.space.classes.define("GearboxFramework.GearboxAnimDefinition", Some(object), vec![]).unwrap();
    for path in &ANIM_EVENTS[..2] {
        declare(&mut vm, path, anim, vec![], None);
    }
    let o = PropKind::Object { class: object };
    let ps = vec![
        param(&mut vm, "Behaviors", PropKind::Array(Box::new(PropKind::Object { class: base })), PropertyDecl::OUT),
        param(&mut vm, "SelfObject", o.clone(), 0),
        param(&mut vm, "MyInstigatorObject", o.clone(), PropertyDecl::OPTIONAL),
        param(&mut vm, "OtherEventParticipantObject", o.clone(), PropertyDecl::OPTIONAL),
        param(&mut vm, "EventData", PropKind::Struct(params), PropertyDecl::OPTIONAL),
    ];
    declare(&mut vm, RUN_BEHAVIORS, base, ps, None);
    let resolver = |vm: &mut Vm, all: bool| {
        let mut ps = vec![param(vm, "DebugCaller", o.clone(), 0)];
        if all {
            ps.push(param(vm, "Contexts", PropKind::Array(Box::new(o.clone())), PropertyDecl::OUT));
        }
        ps.extend([
            param(vm, "ContextData", PropKind::Struct(context), PropertyDecl::OUT),
            param(vm, "SelfObject", o.clone(), 0),
            param(vm, "MyInstigatorObject", o.clone(), PropertyDecl::OPTIONAL),
            param(vm, "OtherEventParticipantObject", o.clone(), PropertyDecl::OPTIONAL),
            param(vm, "EventData", PropKind::Struct(params), PropertyDecl::OPTIONAL | PropertyDecl::OUT),
        ]);
        ps
    };
    let ps = resolver(&mut vm, false);
    declare(&mut vm, GET_CONTEXT, base, ps[1..].to_vec(), Some(o.clone()));
    declare(&mut vm, STATIC_CONTEXT, base, ps, Some(o.clone()));
    let ps = resolver(&mut vm, true);
    declare(&mut vm, STATIC_ALL_CONTEXTS, base, ps, Some(PropKind::Bool));
    let ps = vec![
        param(&mut vm, "ContextObj", o.clone(), 0),
        param(&mut vm, "DataName", PropKind::Name, 0),
        param(&mut vm, "DefaultValue", o.clone(), 0),
    ];
    declare(&mut vm, FIRST_INSTANCE_DATA[0], helper, ps, Some(o.clone()));
    let ps = vec![param(&mut vm, "SMBehaviors", PropKind::Array(Box::new(PropKind::Struct(sm_entry))), 0)];
    declare(&mut vm, SM_RUN_BEHAVIORS, sm, ps, None);
    let ps = vec![param(&mut vm, "Data", PropKind::Struct(sm_entry), 0)];
    declare(&mut vm, SM_CAN_PLAY, sm, ps, Some(PropKind::Bool));
    let ps = vec![
        param(&mut vm, "KernelInfo", PropKind::Struct(info), PropertyDecl::OUT),
        param(&mut vm, "OutputLinkId", PropKind::Int, 0),
    ];
    declare(&mut vm, OUTPUT_LINK, kernel, ps, None);
    // The toy behavior's ApplyBehavior: logs what it got and counts in the record; Linker selects output link 7,
    // Waiter asks to wait.
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let key = vm.function(apply).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(move |c: &mut NativeCall<'_>| -> Result<Value, VmError> {
            let me = name_of(c.vm, c.this);
            let record = c.arg(1)?.clone();
            let line = format!(
                "{me} self={} inst={} other={} init={:?} counter={:?} tag={:?}",
                name_of(c.vm, object_of(c.arg(0)?)),
                name_of(c.vm, object_of(c.arg(2)?)),
                name_of(c.vm, object_of(c.arg(3)?)),
                read(c.vm, &record, "bIsInitialRunOfThisBehavior"),
                read(c.vm, &record, "ToyCounter"),
                read(c.vm, c.arg(4)?, "ToyTag"),
            );
            sink.borrow_mut().push(line);
            let Value::Int(k) = read(c.vm, &record, "ToyCounter") else { unreachable!() };
            let mut next = with(c.vm, &record, "ToyCounter", Value::Int(k + 1));
            if me == "Linker" {
                let f = c.vm.find_function(OUTPUT_LINK)?;
                c.vm.call(f, None, vec![next.clone(), Value::Int(7)])?;
            }
            if me == "Waiter" {
                next = with(c.vm, &next, "NextExecutionDelayTime", Value::Float(1.0));
            }
            if me == "Nester" {
                // A nested walk whose first inner behaviour refuses (review r2 of #808, item 3); the inner behaviour
                // made by the test beforehand, so the nesting itself writes nothing.
                let inner = NESTED.with(|n| n.get()).expect("the test's inner behaviour");
                let f = c.vm.find_function(RUN_BEHAVIORS)?;
                c.vm.call(f, None, vec![Value::Array(Rc::new(vec![Value::Object(Some(inner))])), Value::Object(None)])?;
            }
            if me == "Writer" {
                let this = c.this.unwrap();
                let class = c.vm.space.heap.get(this)?.class;
                let p = c.vm.space.prop(class, "ToyWrites").unwrap();
                c.vm.space.write(this, ow_object::ids::PropAddr::scalar(p), Value::Int(1))?;
            }
            c.set_out(1, next)?;
            Ok(Value::None)
        }),
    )
    .unwrap();
    let local = Rc::new(Cell::new(false));
    let answer = local.clone();
    vm.register_native_for(
        is_local,
        Rc::new(move |_c: &mut NativeCall<'_>| -> Result<Value, VmError> { Ok(Value::Bool(answer.get())) }),
    )
    .unwrap();
    Pack.register(&mut vm).unwrap();
    Toy { vm, dir, behavior, info, params, context, sm_entry, log, local }
}

impl Drop for Toy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Toy {
    fn make(&mut self, class: &str, name: &str) -> ObjRef {
        let c = self.vm.find_class(class).unwrap();
        self.vm.space.alloc(c, name, None, Origin::Runtime).unwrap()
    }

    fn behaviors(&mut self, names: &[Option<&str>]) -> Value {
        let class = self.behavior;
        let items = names
            .iter()
            .map(|n| Value::Object(n.map(|n| self.vm.space.alloc(class, n, None, Origin::Runtime).unwrap())))
            .collect();
        Value::Array(Rc::new(items))
    }

    fn tag(&self, k: i32) -> Value {
        let zero = self.vm.space.classes.default_value(&PropKind::Struct(self.params)).unwrap();
        with(&self.vm, &zero, "ToyTag", Value::Int(k))
    }

    fn call(&mut self, path: &str, this: Option<ObjRef>, args: Vec<Value>) -> Result<ow_vm::api::CallResult, VmError> {
        let f = self.vm.find_function(path).unwrap();
        self.vm.call(f, this, args)
    }

    fn set(&mut self, o: ObjRef, field: &str, v: Value) {
        let class = self.vm.space.heap.get(o).unwrap().class;
        let p = self.vm.space.prop(class, field).unwrap();
        self.vm.space.write(o, PropAddr::scalar(p), v).unwrap();
    }
}

/// Index order, None entries skipped, one record for the walk (only `bIsInitialRunOfThisBehavior` set; each behavior
/// sees what the previous one wrote), the arguments and a copy of the event data to each, nothing returned.
#[test]
fn run_behaviors_walks_the_list_with_one_shared_record() {
    let mut t = toy(ParityMode::Off);
    let me = t.make("Engine.Object", "Me");
    let inst = t.make("Engine.Object", "Inst");
    let list = t.behaviors(&[Some("A"), None, Some("B")]);
    let tag = t.tag(5);
    let r = t
        .call(RUN_BEHAVIORS, None, vec![list, Value::Object(Some(me)), Value::Object(Some(inst)), Value::Object(None), tag])
        .unwrap();
    assert_eq!(r.ret, Value::None);
    assert_eq!(
        *t.log.borrow(),
        vec![
            "A self=Me inst=Inst other=- init=Bool(true) counter=Int(0) tag=Int(5)".to_string(),
            "B self=Me inst=Inst other=- init=Bool(true) counter=Int(1) tag=Int(5)".to_string(),
        ]
    );
    // A second call starts a new record.
    let list = t.behaviors(&[Some("C")]);
    t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(Some(me))]).unwrap();
    assert!(t.log.borrow()[2].starts_with("C self=Me inst=- other=- init=Bool(true) counter=Int(0)"), "{:?}", t.log.borrow());
    let _ = t.info;
}

/// An empty or None list does nothing.
#[test]
fn an_empty_or_none_list_does_nothing() {
    let mut t = toy(ParityMode::Off);
    for list in [Value::Array(Rc::new(Vec::new())), Value::None, t.behaviors(&[None, None])] {
        t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(None)]).unwrap();
    }
    assert!(t.log.borrow().is_empty());
}

/// An output link a behavior selects leads nowhere: an outer collector frame gets nothing from the walk (the note's
/// section 5 warning), while a link selected directly in that frame is collected.
#[test]
fn output_links_selected_inside_the_walk_are_dropped() {
    let mut t = toy(ParityMode::Off);
    let list = t.behaviors(&[Some("Linker"), Some("B")]);
    let record = t.vm.space.classes.default_value(&PropKind::Struct(t.info)).unwrap();
    let f = t.vm.find_function(RUN_BEHAVIORS).unwrap();
    let link = t.vm.find_function(OUTPUT_LINK).unwrap();
    let (ran, ids) = collect(&mut t.vm, |vm| {
        vm.call(f, None, vec![list, Value::Object(None)])?;
        vm.call(link, None, vec![record, Value::Int(3)])
    })
    .unwrap();
    ran.unwrap();
    assert_eq!(ids, vec![3], "only the link selected outside the walk");
    assert_eq!(t.log.borrow().len(), 2, "the walk went on past the link");
}

/// A wait request outside a thread is open question 1: `NotYet { NotRead }`.
#[test]
fn a_wait_request_outside_a_thread_is_not_yet() {
    let mut t = toy(ParityMode::Off);
    let list = t.behaviors(&[Some("Waiter"), Some("B")]);
    match t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(None)]).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("open question 1"), "{n}");
            assert!(n.what.contains(PARTIAL_WRITES), "a refusal after a dispatch says so: {n}");
        }
        e => panic!("expected NotYet, got {e}"),
    }
    assert_eq!(t.log.borrow().len(), 1, "B did not run");
}

/// Review of #808, item 1: [`run_behaviors_counted`] prefixes a refusal only after a counted write. The first behaviour
/// refusing, or a write-free behaviour before the refusal: no prefix; a writing behaviour before it: the prefix. The
/// native's own policy is unchanged (the test above: a dispatch before a refusal prefixes it).
#[test]
fn the_counted_walk_prefixes_only_after_a_write() {
    let prefixed = |t: &mut Toy, names: &[Option<&str>]| -> bool {
        let list = t.behaviors(names);
        match run_behaviors_counted(&mut t.vm, &list, None, None).unwrap_err() {
            VmError::NotYet(n) => {
                assert!(n.what.contains("open question 1"), "{n}");
                n.what.contains(PARTIAL_WRITES)
            }
            e => panic!("expected NotYet, got {e}"),
        }
    };
    let mut t = toy(ParityMode::Off);
    assert!(!prefixed(&mut t, &[Some("Waiter")]), "the first behaviour refuses: nothing written");
    assert!(!prefixed(&mut t, &[Some("B"), Some("Waiter")]), "a write-free behaviour before the refusal");
    assert!(prefixed(&mut t, &[Some("Writer"), Some("Waiter")]), "a heap write before the refusal");
    // A walk that completes: every behaviour ran.
    t.log.borrow_mut().clear();
    let list = t.behaviors(&[Some("A"), None, Some("B")]);
    run_behaviors_counted(&mut t.vm, &list, None, None).unwrap();
    assert_eq!(t.log.borrow().len(), 2);
}

/// Review r2 of #808, item 3: the counted walk recomputes its prefix from its own counters. A nested native walk that
/// refuses on its first inner behaviour marks its refusal (its own policy), but nothing was written, so the counted
/// walk answers it unmarked.
#[test]
fn the_counted_walk_drops_a_nested_prefix_when_nothing_was_written() {
    let mut t = toy(ParityMode::Off);
    let inner = t.behaviors(&[Some("Waiter")]);
    let Value::Array(items) = &inner else { unreachable!() };
    let Value::Object(waiter) = items[0] else { unreachable!() };
    NESTED.with(|n| n.set(waiter));
    let list = t.behaviors(&[Some("Nester")]);
    match run_behaviors_counted(&mut t.vm, &list, None, None).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(n.what.contains("open question 1"), "the inner refusal: {n}");
            assert!(!n.what.contains(PARTIAL_WRITES), "no write: no prefix: {n}");
        }
        e => panic!("expected NotYet, got {e}"),
    }
}

/// Review r2 of #808, item 2: the counted walk's preflight loads nothing. A behaviour whose class code is not loaded is
/// the NotRead before anything runs, with no class code loaded.
#[test]
fn the_counted_walk_s_preflight_loads_no_class_code() {
    let mut t = toy(ParityMode::Off);
    let cold = {
        let (code, store) = t.vm.defs.code_mut();
        let key = code.find_class(store, "Engine.ToyColdBehavior").unwrap();
        code.define_layout(store, &mut t.vm.space.names, &mut t.vm.space.classes, key).unwrap()
    };
    let b = t.vm.space.alloc(cold, "Cold", None, Origin::Runtime).unwrap();
    let loads = t.vm.class_code_loads();
    match run_behaviors_counted(&mut t.vm, &Value::Array(Rc::new(vec![Value::Object(Some(b))])), None, None).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("is not loaded") && !n.what.contains(PARTIAL_WRITES), "{n}");
        }
        e => panic!("expected NotYet, got {e}"),
    }
    assert_eq!(t.vm.class_code_loads(), loads, "no class code loaded");
    assert!(t.log.borrow().is_empty(), "nothing ran");
}

/// Reference binds none of these (R3): the C++ has no such rule.
#[test]
fn reference_binds_nothing() {
    let off = toy(ParityMode::Off);
    let reference = toy(ParityMode::Reference);
    for path in [
        RUN_BEHAVIORS,
        STATIC_CONTEXT,
        STATIC_ALL_CONTEXTS,
        FIRST_INSTANCE_DATA[0],
        SM_RUN_BEHAVIORS,
        SM_CAN_PLAY,
        ANIM_EVENTS[0],
        ANIM_EVENTS[1],
    ] {
        let key = format!("{path}()");
        assert!(off.vm.has_native(&key), "{path} in Off");
        assert!(!reference.vm.has_native(&key), "{path} in Reference");
    }
}

/// The resolver: the selector picks self, instigator, other or the struct's object; 3 and others give nothing; a name
/// on an object without instance data gives nothing. The "all" form writes its array and refuses a non-empty one.
#[test]
fn the_static_context_resolvers_pick_by_selector() {
    let mut t = toy(ParityMode::Off);
    let [me, inst, other, own] = ["Me", "Inst", "Other", "Own"].map(|n| t.make("Engine.Object", n));
    let zero = t.vm.space.classes.default_value(&PropKind::Struct(t.context)).unwrap();
    let data = |t: &Toy, selector: u8, name: &str| {
        let d = with(&t.vm, &zero, "BehaviorContext", Value::Byte(selector));
        let d = with(&t.vm, &d, "ContextObject", Value::Object(Some(own)));
        let n = t.vm.space.names.find(name).unwrap_or_else(|| t.vm.space.names.find("None").unwrap());
        with(&t.vm, &d, "InstancedDataContextName", Value::Name(n))
    };
    t.vm.space.names.intern("None");
    t.vm.space.names.intern("ToyData");
    let objects = || vec![Value::Object(Some(me)), Value::Object(Some(inst)), Value::Object(Some(other))];
    for (selector, want) in [(0, Some(me)), (1, Some(inst)), (2, Some(other)), (3, None), (4, Some(own)), (9, None)] {
        let mut args = vec![Value::Object(None), data(&t, selector, "None")];
        args.extend(objects());
        assert_eq!(t.call(STATIC_CONTEXT, None, args).unwrap().ret, Value::Object(want), "selector {selector}");
        let empty = t.vm.space.classes.default_value(&PropKind::Struct(t.params)).unwrap();
        let mut all_args = vec![
            Value::Object(None),
            Value::Array(Rc::new(Vec::new())),
            data(&t, selector, "None"),
        ];
        all_args.extend(objects());
        all_args.push(empty);
        let r = t.call(STATIC_ALL_CONTEXTS, None, all_args).unwrap();
        assert_eq!(r.ret, Value::Bool(want.is_some()));
        assert_eq!(r.outs[1], Value::Array(Rc::new(want.into_iter().map(|o| Value::Object(Some(o))).collect())));
    }
    let mut args = vec![Value::Object(None), data(&t, 0, "ToyData")];
    args.extend(objects());
    assert_eq!(t.call(STATIC_CONTEXT, None, args).unwrap().ret, Value::Object(None), "no instance data");
    let mut all_args = vec![
        Value::Object(None),
        Value::Array(Rc::new(vec![Value::Object(Some(own))])),
        data(&t, 0, "None"),
    ];
    all_args.extend(objects());
    all_args.push(t.vm.space.classes.default_value(&PropKind::Struct(t.params)).unwrap());
    assert!(matches!(t.call(STATIC_ALL_CONTEXTS, None, all_args).unwrap_err(), VmError::NotYet(_)));
}

/// `StaticGetAllBehaviorContexts` matches `Engine.upk`'s parameter order (`Contexts` at index 1, `ContextData` at 2,
/// `Self`/`Instigator`/`Other` at 3..=5, optional `EventData` at 6): omitting optional `EventData` works, a non-array
/// in slot 1 is refused cleanly instead of misreading `ContextData`, and a non-`out` `Contexts` fails preflight before
/// touching instance-data resolution.
#[test]
fn static_all_contexts_matches_engine_parameter_order_and_preflights_out() {
    let mut t = toy(ParityMode::Off);
    let [caller, me, inst, other] = ["Caller", "Me", "Inst", "Other"].map(|n| t.make("Engine.Object", n));
    let zero = t.vm.space.classes.default_value(&PropKind::Struct(t.context)).unwrap();
    let none = t.vm.space.names.intern("None");
    let ctx_data = |t: &Toy, selector: u8| {
        let d = with(&t.vm, &zero, "BehaviorContext", Value::Byte(selector));
        with(&t.vm, &d, "InstancedDataContextName", Value::Name(none))
    };

    // Optional EventData omitted (6 arguments): OtherEventParticipantObject at arg 5 resolves cleanly into outs[1].
    let r = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(Some(caller)),
                Value::Array(Rc::new(Vec::new())),
                ctx_data(&t, 2),
                Value::Object(Some(me)),
                Value::Object(Some(inst)),
                Value::Object(Some(other)),
            ],
        )
        .unwrap();
    assert_eq!(r.ret, Value::Bool(true));
    assert_eq!(r.outs[1], Value::Array(Rc::new(vec![Value::Object(Some(other))])));

    // Passing ContextData at index 1 (the old shifted call shape) is rejected cleanly as a non-array Contexts argument.
    let e = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(Some(caller)),
                ctx_data(&t, 0),
                Value::Object(Some(me)),
                Value::Object(Some(inst)),
                Value::Object(Some(other)),
            ],
        )
        .unwrap_err();
    assert!(matches!(e, VmError::Script { .. }) && e.to_string().contains("not an array"), "{e}");

    // Preflight checks `Contexts` is an `out` parameter before `resolve` runs (even when the base object implements
    // `Engine.IInstanceData` with a non-None `InstancedDataContextName`, which `resolve` would otherwise reject as
    // `NotYet`).
    let base = t.vm.find_class("Engine.BehaviorBase").unwrap();
    let object = t.vm.find_class("Engine.Object").unwrap();
    let o = PropKind::Object { class: object };
    let bad_path = "Engine.BehaviorBase.ToyNonOutAllContexts";
    let bad_params = vec![
        param(&mut t.vm, "DebugCaller", o.clone(), 0),
        param(&mut t.vm, "Contexts", PropKind::Array(Box::new(o.clone())), 0),
        param(&mut t.vm, "ContextData", PropKind::Struct(t.context), 0),
        param(&mut t.vm, "SelfObject", o.clone(), 0),
        param(&mut t.vm, "MyInstigatorObject", o.clone(), 0),
        param(&mut t.vm, "OtherEventParticipantObject", o, 0),
    ];
    let bad_f = declare(&mut t.vm, bad_path, base, bad_params, Some(PropKind::Bool));
    t.vm.register_native_for(bad_f, Rc::new(static_all_contexts)).unwrap();
    let instanced = t.make("Engine.ToyInstanced", "Instanced");
    let named_sym = t.vm.space.names.intern("ToyData");
    let named_data = with(&t.vm, &with(&t.vm, &zero, "BehaviorContext", Value::Byte(0)), "InstancedDataContextName", Value::Name(named_sym));
    let e = t
        .vm
        .call(
            bad_f,
            None,
            vec![
                Value::Object(Some(caller)),
                Value::Array(Rc::new(Vec::new())),
                named_data,
                Value::Object(Some(instanced)),
                Value::Object(None),
                Value::Object(None),
            ],
        )
        .unwrap_err();
    assert!(
        matches!(e, VmError::BadArgument { index: 1, .. }) && e.to_string().contains("not an out parameter"),
        "expected out-parameter preflight refusal before resolve, got {e}"
    );
}

/// `GetFirstInstanceDataObject` answers the default without a name, a context, or instance data on the context.
#[test]
fn first_instance_data_answers_the_default() {
    let mut t = toy(ParityMode::Off);
    let ctx = t.make("Engine.Object", "Ctx");
    let fallback = t.make("Engine.Object", "Fallback");
    let none = t.vm.space.names.intern("None");
    let name = t.vm.space.names.intern("ToyData");
    for (c, n) in [(None, name), (Some(ctx), none), (Some(ctx), name)] {
        let r = t
            .call(FIRST_INSTANCE_DATA[0], None, vec![Value::Object(c), Value::Name(n), Value::Object(Some(fallback))])
            .unwrap();
        assert_eq!(r.ret, Value::Object(Some(fallback)));
    }
}

/// `CanPlayBehaviorData` and `SpecialMoveComponent.RunBehaviors`: no owner interface plays nothing; the side test
/// (server when not a client, client when one, local when the owner's controller is local); the entries that pass run
/// with the owner actor as self and the other arguments empty.
#[test]
fn the_special_move_runs_the_entries_its_side_allows() {
    let mut t = toy(ParityMode::Off);
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let pawn = t.make("Engine.ToyPawn", "Maya");
    let world = t.make("Engine.ToyWorldInfo", "World");
    let controller = t.make("Engine.Controller", "PC");
    t.set(pawn, "WorldInfo", Value::Object(Some(world)));
    let zero = t.vm.space.classes.default_value(&PropKind::Struct(t.sm_entry)).unwrap();
    let entry = |t: &mut Toy, names: &[&str], server: bool, client: bool, local: bool| {
        let list = t.behaviors(&names.iter().map(|n| Some(*n)).collect::<Vec<_>>());
        let e = with(&t.vm, &zero, "Behaviors", list);
        let e = with(&t.vm, &e, "PlayServer", Value::Bool(server));
        let e = with(&t.vm, &e, "PlayClient", Value::Bool(client));
        with(&t.vm, &e, "PlayLocal", Value::Bool(local))
    };
    let server = entry(&mut t, &["S"], true, false, false);
    let client = entry(&mut t, &["C"], false, true, false);
    let local = entry(&mut t, &["L"], false, false, true);
    let can = |t: &mut Toy, e: &Value| t.call(SM_CAN_PLAY, Some(component), vec![e.clone()]).unwrap().ret;
    assert_eq!(can(&mut t, &server), Value::Bool(false), "no owner interface");
    let list = Value::Array(Rc::new(vec![server.clone(), client.clone(), local.clone()]));
    t.call(SM_RUN_BEHAVIORS, Some(component), vec![list.clone()]).unwrap();
    assert!(t.log.borrow().is_empty(), "no owner interface: nothing runs");
    t.set(component, "SMI", Value::Object(Some(pawn)));
    assert_eq!(can(&mut t, &server), Value::Bool(true));
    assert_eq!(can(&mut t, &client), Value::Bool(false));
    assert_eq!(can(&mut t, &local), Value::Bool(false), "no controller");
    t.set(pawn, "Controller", Value::Object(Some(controller)));
    assert_eq!(can(&mut t, &local), Value::Bool(false), "not a local controller");
    t.local.set(true);
    assert_eq!(can(&mut t, &local), Value::Bool(true));
    t.set(world, "NetMode", Value::Byte(2));
    assert_eq!(can(&mut t, &server), Value::Bool(false));
    assert_eq!(can(&mut t, &client), Value::Bool(true));
    t.set(world, "NetMode", Value::Byte(0));
    t.local.set(false);
    t.call(SM_RUN_BEHAVIORS, Some(component), vec![list]).unwrap();
    assert_eq!(
        *t.log.borrow(),
        vec!["S self=Maya inst=- other=- init=Bool(true) counter=Int(0) tag=Int(0)".to_string()]
    );
}

/// The preflight (review r1 of #439, item 2a): an entry that cannot be dispatched is refused before any entry runs, and
/// that refusal is not marked as after partial writes.
#[test]
fn an_entry_that_cannot_run_is_refused_before_any_runs() {
    let mut t = toy(ParityMode::Off);
    let not_a_behavior = t.make("Engine.Object", "NotABehavior");
    let mut list = t.behaviors(&[Some("A")]);
    if let Value::Array(items) = &mut list {
        Rc::make_mut(items).push(Value::Object(Some(not_a_behavior)));
    }
    let e = t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(None)]).unwrap_err();
    assert!(e.to_string().contains("has no ApplyBehavior"), "{e}");
    assert!(!e.to_string().contains(PARTIAL_WRITES), "{e}");
    assert!(t.log.borrow().is_empty(), "A did not run");
}

/// The record starts from the plain zero value, not the struct's defaults (review r1 of #439, item 5): the toy
/// struct's ToyCounter default is 5, and the first behavior sees 0.
#[test]
fn the_record_starts_from_zero_not_the_struct_defaults() {
    let mut t = toy(ParityMode::Off);
    let layout = t.vm.space.classes.struct_layout(t.info).unwrap();
    let (entry, _) = layout.field(t.vm.space.names.find("ToyCounter").unwrap()).unwrap();
    t.vm.space.set_struct_default(t.info, entry, Value::Int(5)).unwrap();
    let defaults = t.vm.space.classes.struct_defaults(t.info).unwrap();
    assert_eq!(read(&t.vm, &defaults, "ToyCounter"), Value::Int(5), "the fixture's default");
    let list = t.behaviors(&[Some("A")]);
    t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(None)]).unwrap();
    assert!(t.log.borrow()[0].contains("counter=Int(0)"), "{:?}", t.log.borrow());
}

/// An object that implements the instance-data interface reaches the open question's `NotYet` (review r1 of #439,
/// item 3), in the named context resolver and in `GetFirstInstanceDataObject`; the default is kept for a proven "no".
#[test]
fn an_object_with_instance_data_is_not_yet() {
    let mut t = toy(ParityMode::Off);
    let instanced = t.make("Engine.ToyInstanced", "Instanced");
    let plain = t.make("Engine.Object", "Plain");
    let fallback = t.make("Engine.Object", "Fallback");
    let name = t.vm.space.names.intern("ToyData");
    let first = |t: &mut Toy, c: ObjRef| {
        t.call(FIRST_INSTANCE_DATA[0], None, vec![Value::Object(Some(c)), Value::Name(name), Value::Object(Some(fallback))])
    };
    match first(&mut t, instanced).unwrap_err() {
        VmError::NotYet(n) => assert!(n.what.contains("open question 2"), "{n}"),
        e => panic!("expected NotYet, got {e}"),
    }
    assert_eq!(first(&mut t, plain).unwrap().ret, Value::Object(Some(fallback)));
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.context));
    let data = with(&t.vm, &zero, "InstancedDataContextName", Value::Name(name));
    let args = vec![Value::Object(None), data, Value::Object(Some(instanced)), Value::Object(None), Value::Object(None)];
    assert!(matches!(t.call(STATIC_CONTEXT, None, args).unwrap_err(), VmError::NotYet(_)));
}

/// `PlayLocal` asks the owner's pawn (review r1 of #439, item 4): an owner that is not a pawn is `NotYet`.
#[test]
fn play_local_on_an_owner_that_is_not_a_pawn_is_not_yet() {
    let mut t = toy(ParityMode::Off);
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let owner = t.make("Engine.Controller", "NotAPawn");
    t.set(component, "SMI", Value::Object(Some(owner)));
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.sm_entry));
    let local = with(&t.vm, &zero, "PlayLocal", Value::Bool(true));
    match t.call(SM_CAN_PLAY, Some(component), vec![local]).unwrap_err() {
        VmError::NotYet(n) => assert!(n.what.contains("not a pawn"), "{n}"),
        e => panic!("expected NotYet, got {e}"),
    }
}

/// `OnStart` / `OnServerStart` answer the open question's `NotYet` in Off (review r1 of #439, item 6).
#[test]
fn the_anim_definition_events_are_not_yet() {
    let mut t = toy(ParityMode::Off);
    let me = t.make("Engine.Object", "Me");
    for path in &ANIM_EVENTS[..2] {
        match t.call(path, Some(me), vec![]).unwrap_err() {
            VmError::NotYet(n) => assert!(n.what.contains("open question 3"), "{path}: {n}"),
            e => panic!("{path}: expected NotYet, got {e}"),
        }
    }
}

/// The preflight runs the VM's own call-entry check with the dispatch's arguments (review r2 of #439, item 3): a
/// script `ApplyBehavior` whose static-array parameter would be given a scalar is refused before any behavior ran,
/// unmarked.
#[test]
fn a_call_the_entry_would_refuse_is_refused_before_any_runs() {
    let mut t = toy(ParityMode::Off);
    let class = t.vm.find_class("Engine.ToyArrayBehavior").unwrap();
    let odd = t.vm.space.alloc(class, "OddBehavior", None, Origin::Runtime).unwrap();
    let mut list = t.behaviors(&[Some("A")]);
    if let Value::Array(items) = &mut list {
        Rc::make_mut(items).push(Value::Object(Some(odd)));
    }
    let me = t.make("Engine.Object", "Me");
    let e = t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(Some(me)), Value::Object(Some(me))]).unwrap_err();
    assert!(e.to_string().contains("static-array parameter"), "{e}");
    assert!(!e.to_string().contains(PARTIAL_WRITES), "{e}");
    assert!(t.log.borrow().is_empty(), "A did not run");
}

/// The side tests call only a bound native `IsLocalController` (review r2 of #439, item 2). An early `PlayLocal` entry
/// whose controller's query is that native passes without running anything, and a later entry's refusal still comes
/// before any behavior; a controller whose `IsLocalController` is script is refused before it is invoked.
#[test]
fn the_side_tests_call_only_a_bound_native_query() {
    let mut t = toy(ParityMode::Off);
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let pawn = t.make("Engine.ToyPawn", "Maya");
    let world = t.make("Engine.ToyWorldInfo", "World");
    let controller = t.make("Engine.Controller", "PC");
    t.set(pawn, "WorldInfo", Value::Object(Some(world)));
    t.set(pawn, "Controller", Value::Object(Some(controller)));
    t.set(component, "SMI", Value::Object(Some(pawn)));
    t.local.set(true);
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.sm_entry));
    let local = {
        let list = t.behaviors(&[Some("L")]);
        let e = with(&t.vm, &zero, "Behaviors", list);
        with(&t.vm, &e, "PlayLocal", Value::Bool(true))
    };
    let not_a_behavior = t.make("Engine.Object", "NotABehavior");
    let bad = {
        let e = with(&t.vm, &zero, "Behaviors", Value::Array(Rc::new(vec![Value::Object(Some(not_a_behavior))])));
        with(&t.vm, &e, "PlayServer", Value::Bool(true))
    };
    let e = t.call(SM_RUN_BEHAVIORS, Some(component), vec![Value::Array(Rc::new(vec![local.clone(), bad]))]).unwrap_err();
    assert!(e.to_string().contains("has no ApplyBehavior") && !e.to_string().contains(PARTIAL_WRITES), "{e}");
    assert!(t.log.borrow().is_empty(), "no behavior ran");
    let scripted = t.make("Engine.ToyScriptController", "ScriptPC");
    t.set(pawn, "Controller", Value::Object(Some(scripted)));
    match t.call(SM_RUN_BEHAVIORS, Some(component), vec![Value::Array(Rc::new(vec![local]))]).unwrap_err() {
        VmError::NotYet(n) => assert!(n.what.contains("not a bound native"), "{n}"),
        e => panic!("expected NotYet, got {e}"),
    }
    assert!(t.log.borrow().is_empty(), "no behavior ran");
}

/// The preflight's call-entry check refuses an `ApplyBehavior` that is a native nothing binds, in Off, before any
/// behavior ran (review r3 of #439, item 2).
#[test]
fn an_unbound_native_apply_behavior_is_refused_before_any_runs() {
    let mut t = toy(ParityMode::Off);
    let class = t.vm.find_class("Engine.ToyUnboundBehavior").unwrap();
    let unbound = t.vm.space.alloc(class, "UnboundBehavior", None, Origin::Runtime).unwrap();
    let mut list = t.behaviors(&[Some("A")]);
    if let Value::Array(items) = &mut list {
        Rc::make_mut(items).push(Value::Object(Some(unbound)));
    }
    match t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(None)]).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(n.what.contains("unbound native"), "{n}");
            assert!(!n.what.contains(PARTIAL_WRITES), "{n}");
        }
        e => panic!("expected NotYet, got {e}"),
    }
    assert!(t.log.borrow().is_empty(), "A did not run");
}

/// Only an allow-listed binding is called by a side test (review r3 of #439, item 1): a subclass's own bound native
/// `IsLocalController` is refused before it is invoked, and before any behavior runs.
#[test]
fn a_subclass_s_own_bound_query_is_refused() {
    let mut t = toy(ParityMode::Off);
    let f = t.vm.find_function("Engine.ToySubController.IsLocalController").unwrap();
    let key = t.vm.function(f).unwrap().native_key.clone().unwrap();
    let called = Rc::new(Cell::new(false));
    let seen = called.clone();
    t.vm.register_native(
        &key,
        Rc::new(move |_c: &mut ow_vm::api::NativeCall<'_>| -> Result<Value, VmError> {
            seen.set(true);
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let pawn = t.make("Engine.ToyPawn", "Maya");
    let world = t.make("Engine.ToyWorldInfo", "World");
    let sub = t.make("Engine.ToySubController", "SubPC");
    t.set(pawn, "WorldInfo", Value::Object(Some(world)));
    t.set(pawn, "Controller", Value::Object(Some(sub)));
    t.set(component, "SMI", Value::Object(Some(pawn)));
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.sm_entry));
    let list = t.behaviors(&[Some("L")]);
    let e = with(&t.vm, &zero, "Behaviors", list);
    let local = with(&t.vm, &e, "PlayLocal", Value::Bool(true));
    match t.call(SM_RUN_BEHAVIORS, Some(component), vec![Value::Array(Rc::new(vec![local]))]).unwrap_err() {
        VmError::NotYet(n) => assert!(n.what.contains("allow-list"), "{n}"),
        e => panic!("expected NotYet, got {e}"),
    }
    assert!(!called.get(), "the subclass's query was not invoked");
    assert!(t.log.borrow().is_empty(), "no behavior ran");
}

/// The allow-list matches the resolved stock path, not the bare key (review r1 of #519, item 1): another package's
/// `Controller.IsLocalController` shares the key `Controller.IsLocalController()`, and its own binding (which here
/// writes) is never called by a side test.
#[test]
fn another_package_s_query_with_the_stock_key_is_refused() {
    let other = other_package();
    let mut t = toy_with(ParityMode::Off, &[("OtherGame.upk", &other)]);
    let other_class = t.vm.find_class("OtherGame.Controller").unwrap();
    let f = t.vm.find_method(other_class, "IsLocalController", None).unwrap().unwrap();
    assert_eq!(t.vm.function(f).unwrap().native_key.as_deref(), Some("Controller.IsLocalController()"));
    let called = Rc::new(Cell::new(false));
    let seen = called.clone();
    t.vm.register_native_for(
        f,
        Rc::new(move |_c: &mut ow_vm::api::NativeCall<'_>| -> Result<Value, VmError> {
            seen.set(true);
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let pawn = t.make("Engine.ToyPawn", "Maya");
    let world = t.make("Engine.ToyWorldInfo", "World");
    let foreign = t.vm.space.alloc(other_class, "OtherPC", None, Origin::Runtime).unwrap();
    t.set(pawn, "WorldInfo", Value::Object(Some(world)));
    t.set(pawn, "Controller", Value::Object(Some(foreign)));
    t.set(component, "SMI", Value::Object(Some(pawn)));
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.sm_entry));
    let list = t.behaviors(&[Some("L")]);
    let e = with(&t.vm, &zero, "Behaviors", list);
    let local = with(&t.vm, &e, "PlayLocal", Value::Bool(true));
    match t.call(SM_RUN_BEHAVIORS, Some(component), vec![Value::Array(Rc::new(vec![local]))]).unwrap_err() {
        VmError::NotYet(n) => assert!(n.what.contains("allow-list"), "{n}"),
        e => panic!("expected NotYet, got {e}"),
    }
    assert!(!called.get(), "the other package's query was not invoked");
    assert!(t.log.borrow().is_empty(), "no behavior ran");
}

/// Review r1 of #867 (item 2): a freed/dangling `ObjRef` passed to `StaticGetAllBehaviorContexts` (or
/// `StaticGetBehaviorContext`) via either `SelfObject` or `ContextData.ContextObject` is rejected by `heap.get(base)?`
/// before returning or writing back `Contexts`.
#[test]
fn static_all_contexts_rejects_freed_dangling_object() {
    let mut t = toy(ParityMode::Off);
    let [caller, alive, dangling] = ["Caller", "Alive", "Dangling"].map(|n| t.make("Engine.Object", n));
    t.vm.space.free(dangling).unwrap();
    let zero = t.vm.space.classes.default_value(&PropKind::Struct(t.context)).unwrap();
    let none = t.vm.space.names.intern("None");
    let self_data = with(
        &t.vm,
        &with(&t.vm, &zero, "BehaviorContext", Value::Byte(0)),
        "InstancedDataContextName",
        Value::Name(none),
    );
    // Dangling SelfObject on StaticGetAllBehaviorContexts.
    let err = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(Some(caller)),
                Value::Array(Rc::new(Vec::new())),
                self_data.clone(),
                Value::Object(Some(dangling)),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Heap(_)), "expected Heap error for dangling SelfObject, got {err:?}");
    // Dangling ContextData.ContextObject (selector 4) on StaticGetAllBehaviorContexts.
    let ctx_obj_data = with(
        &t.vm,
        &with(
            &t.vm,
            &with(&t.vm, &zero, "BehaviorContext", Value::Byte(4)),
            "InstancedDataContextName",
            Value::Name(none),
        ),
        "ContextObject",
        Value::Object(Some(dangling)),
    );
    let err = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(Some(caller)),
                Value::Array(Rc::new(Vec::new())),
                ctx_obj_data,
                Value::Object(Some(alive)),
            ],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Heap(_)), "expected Heap error for dangling ContextObject, got {err:?}");
    // Dangling SelfObject on StaticGetBehaviorContext too.
    let err = t
        .call(
            STATIC_CONTEXT,
            None,
            vec![Value::Object(Some(caller)), self_data, Value::Object(Some(dangling))],
        )
        .unwrap_err();
    assert!(matches!(err, VmError::Heap(_)), "expected Heap error on StaticGetBehaviorContext, got {err:?}");
}

/// Review r1 of #867 (item 1): synthetic UnrealScript bytecode caller invoking `BehaviorBase.StaticGetAllBehaviorContexts`
/// declared with the exact cooked `Engine.upk` parameter flags (`Contexts` `out` at index 1, `ContextData` `out`,
/// `MyInstigatorObject`/`OtherEventParticipantObject` `optional`, `EventData` `optional out`), omitting the optional
/// arguments via `EmptyParmValue` (`0x4A`), and verifying writeback into the caller's `LocalContexts` local variable.
#[test]
fn static_all_contexts_bytecode_caller_omits_optional_args_and_writes_back_local() {
    let mut s = ScriptToy::with_imports(&[
        "Class",
        "Function",
        "ScriptStruct",
        "IntProperty",
        "BoolProperty",
        "NameProperty",
        "ByteProperty",
        "ObjectProperty",
        "ArrayProperty",
        "StructProperty",
    ]);
    let object = s.class("Object", 0);
    let params = toy_struct(&mut s, object, "BehaviorParameters", None);
    s.prop("Int", params, "ToyTag", 0, 0);
    let context = toy_struct(&mut s, object, "BehaviorContextData", None);
    s.prop("Byte", context, "BehaviorContext", 0, 0);
    s.prop("Name", context, "InstancedDataContextName", 0, 0);
    s.prop("Object", context, "ContextObject", 0, object);
    let base = s.class("BehaviorBase", object);

    // Patch an ArrayProperty child export to hold an ObjectProperty inner element of `object`.
    let patch_obj_array = |s: &mut ScriptToy, arr_id: i32, flags: u64| {
        let inner = s.prop("Object", arr_id, "Inner", 0, object);
        let mut payload = ow_package::testkit::ints(&[0]);
        payload.extend_from_slice(&s.none);
        payload.extend_from_slice(&ow_package::testkit::ints(&[0, 1]));
        payload.extend_from_slice(&flags.to_le_bytes());
        payload.extend_from_slice(&s.none);
        payload.extend_from_slice(&ow_package::testkit::ints(&[0, inner]));
        s.p.set_payload(arr_id, payload);
    };

    let with_ref = |kind: &str, name: &str, flags: u64, type_ref: i32| Param { flags, type_ref, ..Param::new(kind, name) };
    let all_params = [
        with_ref("Object", "DebugCaller", 0, object),
        with_ref("Array", "Contexts", CPF_OUT, 0),
        with_ref("Struct", "ContextData", CPF_OUT, context),
        with_ref("Object", "SelfObject", 0, object),
        with_ref("Object", "MyInstigatorObject", CPF_OPT, object),
        with_ref("Object", "OtherEventParticipantObject", CPF_OPT, object),
        with_ref("Struct", "EventData", CPF_OPT | CPF_OUT, params),
    ];
    let static_spec = FunctionSpec::new(NATIVE | 0x2000 /* FUNC_Static */, "StaticGetAllBehaviorContexts");
    let all_ids = s.function(base, "StaticGetAllBehaviorContexts", &all_params, Some(("Bool", 0)), &[], &static_spec, |_| None);
    patch_obj_array(&mut s, all_ids.get("Contexts"), CPF_PARM | CPF_OUT);

    // Script caller: passes LocalContexts as the out array, omits optional args 4..=6 with EmptyParmValue (0x4A),
    // copies LocalContexts into OutResult, and returns the bool result.
    let caller_params = [
        with_ref("Struct", "Data", CPF_OUT, context),
        with_ref("Object", "Target", 0, object),
        with_ref("Array", "OutResult", CPF_OUT, 0),
    ];
    let caller_spec = FunctionSpec::new(0x1 | 0x2 | 0x20000, "ToyCallAll");
    let caller_ids = s.function(
        base,
        "ToyCallAll",
        &caller_params,
        Some(("Bool", 0)),
        &[("Array", "LocalContexts"), ("Bool", "Ok")],
        &caller_spec,
        |ids| {
            let mut a = Asm::new();
            // Ok = StaticGetAllBehaviorContexts(Self, LocalContexts, Data, Target, <omitted>, <omitted>, <omitted>);
            a.stmt()
                .raw(&[0x14]) // EX_LetBool
                .local(ids.get("Ok"))
                .final_function(all_ids.function, |a| {
                    a.self_()
                        .local(ids.get("LocalContexts"))
                        .local(ids.get("Data"))
                        .local(ids.get("Target"))
                        .raw(&[0x4A, 0x4A, 0x4A]); // omitted optional args 4, 5, 6
                });
            // OutResult = LocalContexts;
            a.stmt()
                .raw(&[0x0F]) // EX_Let
                .local(ids.get("OutResult"))
                .local(ids.get("LocalContexts"));
            // return Ok;
            a.stmt().raw(&[0x04]).local(ids.get("Ok"));
            a.end();
            Some(a)
        },
    );
    patch_obj_array(&mut s, caller_ids.get("OutResult"), CPF_PARM | CPF_OUT);
    patch_obj_array(&mut s, caller_ids.get("LocalContexts"), 0);

    let bytes = s.build();
    let dir = std::env::temp_dir().join(format!(
        "ow-behavior-run-bytecode-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let defs = DefStore::from_synthetic(&dir, &[("Engine.upk", &bytes)], IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);
    let base_class = vm.find_class("Engine.BehaviorBase").unwrap();
    let obj_class = vm.find_class("Engine.Object").unwrap();
    // Ensure class code is loaded so Pack registers our native against the package's StaticGetAllBehaviorContexts.
    let call_all = vm.find_method(base_class, "ToyCallAll", None).unwrap().unwrap();
    Pack.register(&mut vm).unwrap();

    let caller_obj = vm.space.alloc(base_class, "CallerBehavior", None, Origin::Runtime).unwrap();
    let target_obj = vm.space.alloc(obj_class, "TargetActor", None, Origin::Runtime).unwrap();
    let data_kind = vm.function(call_all).unwrap().params[0].kind.clone();
    let zero_data = vm.space.classes.default_value(&data_kind).unwrap();
    let none = vm.space.names.intern("None");
    let data = with(
        &vm,
        &with(&vm, &zero_data, "BehaviorContext", Value::Byte(0)),
        "InstancedDataContextName",
        Value::Name(none),
    );
    let r = vm
        .call(
            call_all,
            Some(caller_obj),
            vec![data, Value::Object(Some(target_obj)), Value::Array(Rc::new(Vec::new()))],
        )
        .unwrap();
    assert_eq!(r.ret, Value::Bool(true));
    assert_eq!(
        r.outs[2],
        Value::Array(Rc::new(vec![Value::Object(Some(target_obj))])),
        "StaticGetAllBehaviorContexts wrote resolved object back into caller's LocalContexts local"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `BehaviorBase.GetBehaviorContext` (`register_get_behavior_context`): resolves selectors 0/1/2/4 (and 3 -> None),
/// is idempotent in Off with zero native shadows, and stays unbound in `ParityMode::Reference`.
#[test]
fn get_behavior_context_resolves_selectors_is_idempotent_and_off_only() {
    let mut t = toy(ParityMode::Off);
    t.vm.audit_native_shadows();
    register_get_behavior_context(&mut t.vm).unwrap();
    register_get_behavior_context(&mut t.vm).unwrap();
    assert!(t.vm.native_shadows().is_empty(), "expected zero shadows, got {:?}", t.vm.native_shadows());

    let self_obj = t.make("Engine.Object", "SelfObj");
    let inst_obj = t.make("Engine.Object", "InstObj");
    let other_obj = t.make("Engine.Object", "OtherObj");
    let ctx_obj = t.make("Engine.Object", "CtxObj");
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.context));

    let call = |t: &mut Toy, sel: u8, explicit: Option<ObjRef>| {
        let d = with(&t.vm, &zero, "BehaviorContext", Value::Byte(sel));
        let d = with(&t.vm, &d, "ContextObject", Value::Object(explicit));
        t.call(
            GET_CONTEXT,
            None,
            vec![
                d,
                Value::Object(Some(self_obj)),
                Value::Object(Some(inst_obj)),
                Value::Object(Some(other_obj)),
            ],
        )
        .unwrap()
        .ret
    };

    assert_eq!(call(&mut t, 0, None), Value::Object(Some(self_obj)));
    assert_eq!(call(&mut t, 1, None), Value::Object(Some(inst_obj)));
    assert_eq!(call(&mut t, 2, None), Value::Object(Some(other_obj)));
    assert_eq!(call(&mut t, 3, Some(ctx_obj)), Value::Object(None));
    assert_eq!(call(&mut t, 4, Some(ctx_obj)), Value::Object(Some(ctx_obj)));

    // Reference mode: register_get_behavior_context binds nothing.
    let mut r = toy(ParityMode::Reference);
    register_get_behavior_context(&mut r.vm).unwrap();
    let rf = r.vm.find_function(GET_CONTEXT).unwrap();
    assert!(!r.vm.is_bound(rf), "Reference must leave GetBehaviorContext unbound");
}

#[test]
fn register_get_behavior_context_skips_missing_package_and_propagates_corrupt_package() {
    let base = std::env::temp_dir().join(format!(
        "ow-behavior-get-context-pkg-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
    ));
    let dir_missing = base.join("missing");
    let dir_corrupt = base.join("corrupt");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&dir_missing).unwrap();
    std::fs::create_dir_all(&dir_corrupt).unwrap();

    // Minimal valid non-Engine package only (Engine.upk absent).
    let toy_bytes = {
        let mut s = ScriptToy::new(&["Object"]);
        let _ = s.class("Object", 0);
        s.build()
    };
    std::fs::write(dir_missing.join("ToyPkg.upk"), &toy_bytes).unwrap();
    std::fs::write(dir_corrupt.join("ToyPkg.upk"), &toy_bytes).unwrap();
    // Corrupt Engine.upk in dir_corrupt (invalid header bytes).
    std::fs::write(dir_corrupt.join("Engine.upk"), b"NOT_A_VALID_UPK").unwrap();

    // 1. Missing Engine.upk: register_get_behavior_context skips cleanly without failing.
    {
        let defs = DefStore::open(dir_missing.clone(), IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        register_get_behavior_context(&mut vm).unwrap();
    }

    // 2. Missing Engine.upk + manually declared in-memory GetBehaviorContext: still binds it!
    {
        let defs = DefStore::open(dir_missing, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let f_id = vm
            .declare_function(FunctionDecl::native(
                ObjectPath::parse(GET_CONTEXT).unwrap(),
                "BehaviorBase.GetBehaviorContext(struct,object,object,object)",
            ))
            .unwrap();
        register_get_behavior_context(&mut vm).unwrap();
        assert!(vm.is_bound(f_id), "manually declared GetBehaviorContext must still bind");
    }

    // 3. Corrupt Engine.upk: register_get_behavior_context propagates the package error!
    {
        let defs = DefStore::open(dir_corrupt, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
        let mut vm = Vm::new(
            ObjectSpace::new(),
            defs,
            Rc::new(AttributeSystem::standard().unwrap()),
            ParityMode::Off,
        );
        let err = register_get_behavior_context(&mut vm).unwrap_err();
        assert!(
            matches!(err, VmError::Script { .. }),
            "corrupt Engine.upk must propagate error, got {err:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

/// PR #887 Sol r2 finding 2: `register_get_behavior_context` is idempotent in Off with zero native shadows, keeps
/// `IInstanceData`-aware resolution (returning `None`, not `NotPorted`, for a named lookup on an object lacking
/// `Engine.IInstanceData`), and is a no-op in `ParityMode::Reference`.
#[test]
fn register_get_behavior_context_is_idempotent_and_returns_none_without_instance_data() {
    let mut t = toy(ParityMode::Off);
    t.vm.audit_native_shadows();
    register_get_behavior_context(&mut t.vm).unwrap();
    register_get_behavior_context(&mut t.vm).unwrap();
    assert!(
        t.vm.native_shadows().is_empty(),
        "repeated register_get_behavior_context must record zero native shadows: {:?}",
        t.vm.native_shadows()
    );

    let obj = t.make("Engine.Object", "PlainObj");
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.context));
    let named = t.vm.space.names.intern("SomeInstanceData");
    let data = with(&t.vm, &zero, "BehaviorContext", Value::Byte(0));
    let data = with(&t.vm, &data, "InstancedDataContextName", Value::Name(named));
    let got = t
        .call(
            GET_CONTEXT,
            None,
            vec![data, Value::Object(Some(obj)), Value::Object(None), Value::Object(None)],
        )
        .unwrap()
        .ret;
    assert_eq!(got, Value::Object(None), "object lacking Engine.IInstanceData must return None");

    // Sol r3 finding 2: if a foreign host prebinds GetBehaviorContext, optional `register_get_behavior_context` keeps
    // the foreign binding WITHOUT setting `GetContextBound`, so `require_get_behavior_context` fails with Registration.
    let mut f = toy(ParityMode::Off);
    let fid = f.vm.find_function(GET_CONTEXT).unwrap();
    f.vm.register_native_for(fid, Rc::new(|_c| Ok(Value::Object(None)))).unwrap();
    register_get_behavior_context(&mut f.vm).unwrap();
    let err = require_get_behavior_context(&mut f.vm).unwrap_err();
    assert!(
        matches!(err, VmError::Registration { .. }),
        "require_get_behavior_context must reject foreign prebinding, got {err:?}"
    );
}
