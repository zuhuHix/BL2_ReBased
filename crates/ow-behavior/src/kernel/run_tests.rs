//! Tests of running behavior lists outside the kernel (decisions 2026-11-19-54 and 2026-12-04-48) on invented classes,
//! structs, providers, and natives (AGENTS.md rule 9). The toy `ApplyBehavior` and `GetInstanceData` are test hooks;
//! the game's are script, which these rules only call. AI-assisted.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, ObjectPath, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, StructId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::prefix::PropertyPrefix;
use ow_object::value::{StructValue, Value};
use ow_package::testkit::reflect::{toy_array_of, toy_struct};
use ow_package::testkit::script::{Asm, CPF_OPT, CPF_OUT, CPF_PARM, FunctionSpec, Param, ScriptToy};
use ow_vm::api::{FunctionDecl, NativeCall, NativePack, Vm};
use ow_vm::error::VmError;

use super::*;
use crate::kernel::fixtures::{Seq, Spec, beh, ev, install, provider_package};
use crate::kernel::natives::{
    FORCE_UNREGISTER, INITIALIZE_PROVIDER, OUTPUT_LINK, Pack, REGISTER_CONSUMER, allocate, collect,
};
use crate::registry::{self, Handler};

const NATIVE: u32 = 0x400 | 0x20000;

/// Intentionally reordered `EInstanceDataType` values (unlike `Engine.upk`) so any hardcoded enum byte fails.
const TOY_IDT_ENUM: [&str; 5] = [
    "IDT_Int",
    "IDT_ActorComponent",
    "IDT_Bool",
    "IDT_Actor",
    "IDT_Object",
];

thread_local! {
    /// The inner behaviour the toy `Nester` walks (review r2 of #808, item 3).
    static NESTED: Cell<Option<ObjRef>> = const { Cell::new(None) };
}

static NEXT: AtomicU32 = AtomicU32::new(0);

/// Scripted response for `ToyInstanced.GetInstanceData`.
#[derive(Clone, Default)]
struct InstanceDataReply {
    ok: bool,
    entries: Vec<Value>,
    write_before_reply: bool,
    fail_with_not_yet: bool,
    calls: usize,
}

struct Toy {
    vm: Vm,
    dir: PathBuf,
    behavior: ClassId,
    info: StructId,
    params: StructId,
    context: StructId,
    sm_entry: StructId,
    inst_union: StructId,
    inst_comp: StructId,
    inst_set: StructId,
    log: Rc<RefCell<Vec<String>>>,
    instance_reply: Rc<RefCell<InstanceDataReply>>,
    is_local_called: Rc<Cell<bool>>,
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

fn add_enum(t: &mut ScriptToy, outer: i32, name: &str, variants: &[&str]) -> i32 {
    let mut payload = ow_package::testkit::ints(&[0]);
    payload.extend_from_slice(&t.none);
    payload.extend(ow_package::testkit::ints(&[0, variants.len() as i32]));
    for v in variants {
        let bytes = t.p.fname(v, 0);
        payload.extend_from_slice(&bytes);
    }
    let mut e = ow_package::testkit::Export::new(t.import("Enum"), name, payload);
    e.outer = outer;
    t.p.add_export_with(e)
}

/// The invented `Engine.upk`: classes, structs, enums, and functions on which `run.rs` operates.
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
    t.prop("Int", behavior, "ToyWrites", 0, 0);
    t.class("ToyColdBehavior", behavior);
    let with_ref = |kind: &str, name: &str, flags: u64, type_ref: i32| Param {
        flags,
        type_ref,
        ..Param::new(kind, name)
    };
    let apply = [
        with_ref("Object", "SelfObject", 0, object),
        with_ref("Struct", "KernelInfo", CPF_OUT, info),
        with_ref("Object", "MyInstigatorObject", 0, object),
        with_ref("Object", "OtherEventParticipantObject", 0, object),
        with_ref("Struct", "EventData", 0, params),
    ];
    let spec = FunctionSpec::new(NATIVE, "ApplyBehavior");
    t.function(behavior, "ApplyBehavior", &apply, None, &[], &spec, |_| None);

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

    let unbound_behavior = t.class("ToyUnboundBehavior", base);
    let spec = FunctionSpec::new(NATIVE, "ApplyBehavior");
    t.function(unbound_behavior, "ApplyBehavior", &apply, None, &[], &spec, |_| None);

    let world = t.class("ToyWorldInfo", object);
    // Reordered ENetMode: NM_Client is 2 here (not 3).
    let net_mode = add_enum(&mut t, world, "ENetMode", &["NM_Standalone", "NM_ListenServer", "NM_Client"]);
    t.prop("Byte", world, "NetMode", 0, net_mode);

    let seq_event = t.class("SequenceEvent", object);
    let actor = t.class("Actor", object);
    t.prop("Object", actor, "WorldInfo", 0, world);
    toy_array_of(&mut t, actor, "GeneratedEvents", "Object", seq_event);

    let local_player = t.class("LocalPlayer", object);
    t.class("NetConnection", object);

    let controller = t.class("Controller", actor);
    let spec = FunctionSpec::new(NATIVE, "IsLocalController");
    t.function(controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| None);

    let player_controller = t.class("PlayerController", controller);
    t.prop("Object", player_controller, "Player", 0, object);
    let _ = local_player;

    let ai_controller = t.class("ToyMind", controller);
    let spec = FunctionSpec::new(NATIVE, "IsLocalController");
    t.function(ai_controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| None);

    let script_controller = t.class("ToyScriptController", controller);
    let spec = FunctionSpec::new(0x1 | 0x2 | 0x20000, "IsLocalController");
    t.function(script_controller, "IsLocalController", &[], Some(("Bool", 0)), &[], &spec, |_| {
        let mut a = Asm::new();
        a.stmt().return_nothing();
        a.end();
        Some(a)
    });

    let pawn_base = t.class("Pawn", actor);
    t.prop("Object", pawn_base, "Controller", 0, controller);
    t.class("ToyPawn", pawn_base);
    t.class("ToyVehicle", pawn_base);
    t.class("ToyInteractiveObject", actor);

    t.class("InstanceDataHelper", object);

    // Engine.IInstanceData, its structs, and a ToyInstanced implementer.
    let i_inst = t.class("IInstanceData", object);
    let idt_enum = add_enum(&mut t, i_inst, "EInstanceDataType", &TOY_IDT_ENUM);
    let comp_data = toy_struct(&mut t, i_inst, "ComponentData", None);
    t.prop("Object", comp_data, "Component", 0, object);
    let inst_union = toy_struct(&mut t, i_inst, "InstanceDataUnion", None);
    t.prop("Name", inst_union, "Name", 0, 0);
    t.prop("Byte", inst_union, "Type", 0, idt_enum);
    t.prop("Object", inst_union, "Object", 0, object);
    t.prop("Struct", inst_union, "ComponentData", 0, comp_data);
    let inst_set = toy_struct(&mut t, i_inst, "InstanceDataSet", None);
    toy_array_of(&mut t, inst_set, "Data", "Struct", inst_union);

    let elem_prop = t.prop("Struct", i_inst, "InstanceData_Inner", 0, inst_union);
    let get_inst_params = [
        with_ref("Name", "DataName", 0, 0),
        with_ref("Array", "InstanceData", CPF_OUT, elem_prop),
    ];
    let get_inst_spec = FunctionSpec::new(NATIVE, "GetInstanceData");
    t.function(i_inst, "GetInstanceData", &get_inst_params, Some(("Bool", 0)), &[], &get_inst_spec, |_| None);

    let toy_instanced = t.class("ToyInstanced", object);
    t.prop("Int", toy_instanced, "ToyWrites", 0, 0);
    let elem_prop2 = t.prop("Struct", toy_instanced, "InstanceData_Inner", 0, inst_union);
    let get_inst_params2 = [
        with_ref("Name", "DataName", 0, 0),
        with_ref("Array", "InstanceData", CPF_OUT, elem_prop2),
    ];
    t.function(
        toy_instanced,
        "GetInstanceData",
        &get_inst_params2,
        Some(("Bool", 0)),
        &[],
        &get_inst_spec,
        |_| None,
    );

    // Cold unloaded instance of ToyInstanced stored in package exports (for load-free residency test).
    let mut cold_inst = ow_package::testkit::Export::new(toy_instanced, "ColdInstanced", Vec::new());
    cold_inst.outer = 0;
    t.p.add_export_with(cold_inst);

    // Holds structs so their layouts load with ToyHolder.
    let holder = t.class("ToyHolder", object);
    t.prop("Struct", holder, "Context", 0, context);
    t.prop("Struct", holder, "Entry", 0, entry);
    t.prop("Struct", holder, "InstUnion", 0, inst_union);
    t.prop("Struct", holder, "InstComp", 0, comp_data);
    t.prop("Struct", holder, "InstSet", 0, inst_set);
    t.build()
}

/// A second invented package with its own `Controller` class sharing bare native key `Controller.IsLocalController()`.
fn other_package() -> Vec<u8> {
    let mut t = ScriptToy::with_imports(&["Class", "Function", "BoolProperty"]);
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
    let dir = std::env::temp_dir().join(format!(
        "ow-behavior-run-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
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
    let toy_instanced = vm.find_class("Engine.ToyInstanced").unwrap();
    let apply = vm.find_method(behavior, "ApplyBehavior", None).unwrap().unwrap();
    let is_local = vm.find_method(controller, "IsLocalController", None).unwrap().unwrap();
    let get_inst = vm.find_method(toy_instanced, "GetInstanceData", None).unwrap().unwrap();
    let kind_of = |vm: &Vm, i: usize| vm.function(apply).unwrap().params[i].kind.clone();
    let (info, params) = match (kind_of(&vm, 1), kind_of(&vm, 4)) {
        (PropKind::Struct(a), PropKind::Struct(b)) => (a, b),
        other => panic!("{other:?}"),
    };
    let holder = vm.find_class("Engine.ToyHolder").unwrap();
    let struct_of = |vm: &Vm, name: &str| {
        match vm.space.prop(holder, name).and_then(|p| vm.space.classes.decl(p)).map(|d| d.kind.clone()) {
            Some(PropKind::Struct(s)) => s,
            other => panic!("no struct {name}: {other:?}"),
        }
    };
    let context = struct_of(&vm, "Context");
    let sm_entry = struct_of(&vm, "Entry");
    let inst_union = struct_of(&vm, "InstUnion");
    let inst_comp = struct_of(&vm, "InstComp");
    let inst_set = struct_of(&vm, "InstSet");
    let handle = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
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
    let anim = vm
        .space
        .classes
        .define(
            "GearboxFramework.GearboxAnimDefinition",
            Some(object),
            vec![PropertyDecl::new(
                vm.space.names.intern("BehaviorProviderDefinition"),
                PropKind::Object { class: object },
            )],
        )
        .unwrap();
    let o = PropKind::Object { class: object };
    for path in ANIM_EVENTS {
        let p = param(&mut vm, "ConsumerHandle", PropKind::Struct(handle), 0);
        declare(&mut vm, path, anim, vec![p], None);
    }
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
        param(&mut vm, "DefaultValue", o.clone(), PropertyDecl::OPTIONAL),
    ];
    declare(&mut vm, FIRST_INSTANCE_DATA[0], helper, ps, Some(o.clone()));
    let ps = vec![
        param(&mut vm, "ContextObj", o.clone(), 0),
        param(&mut vm, "DataName", PropKind::Name, 0),
        param(&mut vm, "InstanceDataObjects", PropKind::Array(Box::new(o.clone())), PropertyDecl::OUT),
    ];
    declare(&mut vm, ALL_INSTANCE_DATA, helper, ps, Some(PropKind::Bool));
    let ps = vec![
        param(&mut vm, "InstanceDataState", PropKind::Struct(inst_set), 0),
        param(&mut vm, "DataName", PropKind::Name, 0),
        param(
            &mut vm,
            "InstanceData",
            PropKind::Array(Box::new(PropKind::Struct(inst_union))),
            PropertyDecl::OUT,
        ),
    ];
    declare(&mut vm, INSTANCE_DATA_STATE, helper, ps, Some(PropKind::Bool));
    let ps = vec![param(&mut vm, "SMBehaviors", PropKind::Array(Box::new(PropKind::Struct(sm_entry))), 0)];
    declare(&mut vm, SM_RUN_BEHAVIORS, sm, ps, None);
    let ps = vec![param(&mut vm, "Data", PropKind::Struct(sm_entry), 0)];
    declare(&mut vm, SM_CAN_PLAY, sm, ps, Some(PropKind::Bool));
    let ps = vec![
        param(&mut vm, "KernelInfo", PropKind::Struct(info), PropertyDecl::OUT),
        param(&mut vm, "OutputLinkId", PropKind::Int, 0),
    ];
    declare(&mut vm, OUTPUT_LINK, kernel, ps, None);

    // ToyBehavior.ApplyBehavior hook.
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    let key = vm.function(apply).unwrap().native_key.clone().unwrap();
    vm.register_native(
        &key,
        Rc::new(move |c: &mut NativeCall<'_>| -> Result<Value, VmError> {
            let me = name_of(c.vm, c.this);
            let record = c.arg(1)?.clone();
            let line = format!(
                "{me} self={} inst={} other={} init={:?} counter={:?} delay={:?} tag={:?}",
                name_of(c.vm, object_of(c.arg(0)?)),
                name_of(c.vm, object_of(c.arg(2)?)),
                name_of(c.vm, object_of(c.arg(3)?)),
                read(c.vm, &record, "bIsInitialRunOfThisBehavior"),
                read(c.vm, &record, "ToyCounter"),
                read(c.vm, &record, "NextExecutionDelayTime"),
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
                next = with(c.vm, &next, "NextExecutionDelayTime", Value::Float(2.5));
            }
            if me == "Refuser" {
                return Err(NotYet::not_read("toy refuser", RECORD).into());
            }
            if me == "Nester" {
                let inner = NESTED.with(|n| n.get()).expect("the test's inner behaviour");
                let f = c.vm.find_function(RUN_BEHAVIORS)?;
                c.vm.call(f, None, vec![Value::Array(Rc::new(vec![Value::Object(Some(inner))])), Value::Object(None)])?;
            }
            if me == "Writer" {
                let this = c.this.unwrap();
                let class = c.vm.space.heap.get(this)?.class;
                let p = c.vm.space.prop(class, "ToyWrites").unwrap();
                c.vm.space.write(this, PropAddr::scalar(p), Value::Int(1))?;
            }
            c.set_out(1, next)?;
            Ok(Value::None)
        }),
    )
    .unwrap();

    // ToyInstanced.GetInstanceData hook.
    let instance_reply = Rc::new(RefCell::new(InstanceDataReply::default()));
    let reply_ref = instance_reply.clone();
    vm.register_native_for(
        get_inst,
        Rc::new(move |c: &mut NativeCall<'_>| -> Result<Value, VmError> {
            let cfg = {
                let mut r = reply_ref.borrow_mut();
                r.calls += 1;
                r.clone()
            };
            if cfg.write_before_reply {
                let this = c.this.unwrap();
                let class = c.vm.space.heap.get(this)?.class;
                let p = c.vm.space.prop(class, "ToyWrites").unwrap();
                c.vm.space.write(this, PropAddr::scalar(p), Value::Int(1))?;
            }
            if cfg.fail_with_not_yet {
                return Err(NotYet::not_read("toy GetInstanceData refusal", RECORD_PASS2).into());
            }
            c.set_out(1, Value::Array(Rc::new(cfg.entries)))?;
            Ok(Value::Bool(cfg.ok))
        }),
    )
    .unwrap();

    // Spy on Controller.IsLocalController to prove CanPlayBehaviorData never calls it.
    let is_local_called = Rc::new(Cell::new(false));
    let spy = is_local_called.clone();
    vm.register_native_for(
        is_local,
        Rc::new(move |_c: &mut NativeCall<'_>| -> Result<Value, VmError> {
            spy.set(true);
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();

    Pack.register(&mut vm).unwrap();
    Toy {
        vm,
        dir,
        behavior,
        info,
        params,
        context,
        sm_entry,
        inst_union,
        inst_comp,
        inst_set,
        log,
        instance_reply,
        is_local_called,
    }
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

    fn idt_byte(&self, variant: &str) -> u8 {
        TOY_IDT_ENUM.iter().position(|v| *v == variant).unwrap() as u8
    }

    fn union_entry(&mut self, name: &str, variant: &str, obj: Option<ObjRef>, comp: Option<ObjRef>) -> Value {
        let n = self.vm.space.names.intern(name);
        let zero_u = self.vm.space.classes.zero_value(&PropKind::Struct(self.inst_union));
        let zero_c = self.vm.space.classes.zero_value(&PropKind::Struct(self.inst_comp));
        let c = with(&self.vm, &zero_c, "Component", Value::Object(comp));
        let u = with(&self.vm, &zero_u, "Name", Value::Name(n));
        let u = with(&self.vm, &u, "Type", Value::Byte(self.idt_byte(variant)));
        let u = with(&self.vm, &u, "Object", Value::Object(obj));
        with(&self.vm, &u, "ComponentData", c)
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
            "A self=Me inst=Inst other=- init=Bool(true) counter=Int(0) delay=Float(0.0) tag=Int(5)".to_string(),
            "B self=Me inst=Inst other=- init=Bool(true) counter=Int(1) delay=Float(0.0) tag=Int(5)".to_string(),
        ]
    );
    // A second call starts a new record.
    let list = t.behaviors(&[Some("C")]);
    t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(Some(me))]).unwrap();
    assert!(
        t.log.borrow()[2].starts_with("C self=Me inst=- other=- init=Bool(true) counter=Int(0) delay=Float(0.0)"),
        "{:?}",
        t.log.borrow()
    );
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

/// An output link a behavior selects leads nowhere: an outer collector frame gets nothing from the walk, while a link
/// selected directly in that frame is collected.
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

/// `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.1: `Waiter` writes `NextExecutionDelayTime = 2.5`; the next
/// behavior in the same list observes `2.5` in `KernelInfo`, `RunBehaviors` completes with `Ok`, and no wait is
/// scheduled (the next call starts fresh at `0.0`).
#[test]
fn run_behaviors_propagates_and_discards_next_execution_delay_time() {
    let mut t = toy(ParityMode::Off);
    let list = t.behaviors(&[Some("Waiter"), Some("B")]);
    let r = t.call(RUN_BEHAVIORS, None, vec![list, Value::Object(None)]).unwrap();
    assert_eq!(r.ret, Value::None);
    let lines = t.log.borrow().clone();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains("delay=Float(0.0)"), "{}", lines[0]);
    assert!(lines[1].contains("delay=Float(2.5)"), "B must see Waiter's NextExecutionDelayTime: {}", lines[1]);
    // Next call starts with a fresh zeroed KernelInfo.
    let list2 = t.behaviors(&[Some("C")]);
    t.call(RUN_BEHAVIORS, None, vec![list2, Value::Object(None)]).unwrap();
    assert!(t.log.borrow()[2].contains("delay=Float(0.0)"), "{}", t.log.borrow()[2]);
}

/// Review of #808, item 1: [`run_behaviors_counted`] prefixes a refusal only after a counted write.
#[test]
fn the_counted_walk_prefixes_only_after_a_write() {
    let prefixed = |t: &mut Toy, names: &[Option<&str>]| -> bool {
        let list = t.behaviors(names);
        match run_behaviors_counted(&mut t.vm, &list, None, None).unwrap_err() {
            VmError::NotYet(n) => {
                assert!(n.what.contains("toy refuser"), "{n}");
                n.what.contains(PARTIAL_WRITES)
            }
            e => panic!("expected NotYet, got {e}"),
        }
    };
    let mut t = toy(ParityMode::Off);
    assert!(!prefixed(&mut t, &[Some("Refuser")]), "the first behaviour refuses: nothing written");
    assert!(!prefixed(&mut t, &[Some("B"), Some("Refuser")]), "a write-free behaviour before the refusal");
    assert!(prefixed(&mut t, &[Some("Writer"), Some("Refuser")]), "a heap write before the refusal");
    // A walk that completes: every behaviour ran.
    t.log.borrow_mut().clear();
    let list = t.behaviors(&[Some("A"), None, Some("B")]);
    run_behaviors_counted(&mut t.vm, &list, None, None).unwrap();
    assert_eq!(t.log.borrow().len(), 2);
}

/// Review r2 of #808, item 3: the counted walk recomputes its prefix from its own counters.
#[test]
fn the_counted_walk_drops_a_nested_prefix_when_nothing_was_written() {
    let mut t = toy(ParityMode::Off);
    let inner = t.behaviors(&[Some("Refuser")]);
    let Value::Array(items) = &inner else { unreachable!() };
    let Value::Object(refuser) = items[0] else { unreachable!() };
    NESTED.with(|n| n.set(refuser));
    let list = t.behaviors(&[Some("Nester")]);
    match run_behaviors_counted(&mut t.vm, &list, None, None).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(n.what.contains("toy refuser"), "the inner refusal: {n}");
            assert!(!n.what.contains(PARTIAL_WRITES), "no write: no prefix: {n}");
        }
        e => panic!("expected NotYet, got {e}"),
    }
}

/// Review r2 of #808, item 2: the counted walk's preflight loads nothing.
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

/// Reference binds none of these (R3); Off binds all 10 exact paths and none of the dropped non-existent aliases.
#[test]
fn reference_binds_nothing() {
    let off = toy(ParityMode::Off);
    let reference = toy(ParityMode::Reference);
    for path in [
        RUN_BEHAVIORS,
        STATIC_CONTEXT,
        STATIC_ALL_CONTEXTS,
        FIRST_INSTANCE_DATA[0],
        ALL_INSTANCE_DATA,
        INSTANCE_DATA_STATE,
        SM_RUN_BEHAVIORS,
        SM_CAN_PLAY,
        ANIM_EVENTS[0],
        ANIM_EVENTS[1],
    ] {
        let key = format!("{path}()");
        assert!(off.vm.has_native(&key), "{path} in Off");
        assert!(!reference.vm.has_native(&key), "{path} in Reference");
    }
    for dropped in [
        "GearboxFramework.InstanceDataHelper.GetFirstInstanceDataObject",
        "Engine.GearboxAnimDefinition.OnStart",
        "Engine.GearboxAnimDefinition.OnServerStart",
    ] {
        let key = format!("{dropped}()");
        assert!(!off.vm.has_native(&key), "{dropped} must not be bound");
    }
}

/// Selector resolution and append semantics: non-empty `Contexts` is preserved and new contexts are appended.
#[test]
fn the_static_context_resolvers_pick_by_selector_and_append() {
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

    // Non-empty Contexts: appends resolved context without clearing (§3.3).
    let mut all_args = vec![
        Value::Object(None),
        Value::Array(Rc::new(vec![Value::Object(Some(own))])),
        data(&t, 0, "None"),
    ];
    all_args.extend(objects());
    all_args.push(t.vm.space.classes.default_value(&PropKind::Struct(t.params)).unwrap());
    let r = t.call(STATIC_ALL_CONTEXTS, None, all_args).unwrap();
    assert_eq!(r.ret, Value::Bool(true));
    assert_eq!(
        r.outs[1],
        Value::Array(Rc::new(vec![Value::Object(Some(own)), Value::Object(Some(me))]))
    );

    // Non-empty Contexts when selector resolves nothing (3): preserves existing and returns false.
    let mut all_args = vec![
        Value::Object(None),
        Value::Array(Rc::new(vec![Value::Object(Some(own))])),
        data(&t, 3, "None"),
    ];
    all_args.extend(objects());
    let r = t.call(STATIC_ALL_CONTEXTS, None, all_args).unwrap();
    assert_eq!(r.ret, Value::Bool(false));
    assert_eq!(r.outs[1], Value::Array(Rc::new(vec![Value::Object(Some(own))])));
}

/// `StaticGetAllBehaviorContexts` matches `Engine.upk`'s parameter order and preflights out-parameter writability
/// before touching `Engine.IInstanceData`.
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

    // Shifted call shape rejected cleanly.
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

    // Non-out Contexts fails preflight before GetInstanceData is ever called.
    let base = t.vm.find_class("Engine.BehaviorBase").unwrap();
    let object = t.vm.find_class("Engine.Object").unwrap();
    let o = PropKind::Object { class: object };
    let bad_params = vec![
        param(&mut t.vm, "DebugCaller", o.clone(), 0),
        param(&mut t.vm, "Contexts", PropKind::Array(Box::new(o.clone())), 0),
        param(&mut t.vm, "ContextData", PropKind::Struct(t.context), 0),
        param(&mut t.vm, "SelfObject", o.clone(), 0),
        param(&mut t.vm, "MyInstigatorObject", o.clone(), 0),
        param(&mut t.vm, "OtherEventParticipantObject", o, 0),
    ];
    let bad_f = declare(&mut t.vm, "Engine.BehaviorBase.ToyNonOutAllContexts", base, bad_params, Some(PropKind::Bool));
    t.vm.register_native_for(bad_f, Rc::new(static_all_contexts)).unwrap();
    let instanced = t.make("Engine.ToyInstanced", "Instanced");
    let named_sym = t.vm.space.names.intern("ToyData");
    let named_data = with(
        &t.vm,
        &with(&t.vm, &zero, "BehaviorContext", Value::Byte(0)),
        "InstancedDataContextName",
        Value::Name(named_sym),
    );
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
        "expected out-parameter preflight refusal before GetInstanceData, got {e}"
    );
    assert_eq!(t.instance_reply.borrow().calls, 0, "GetInstanceData must not be invoked on bad out param");
}

/// `GetFirstInstanceDataObject` and `GetAllInstanceDataObjects` on missing name/context or non-`IInstanceData` objects.
#[test]
fn instance_data_helpers_handle_missing_or_plain_context() {
    let mut t = toy(ParityMode::Off);
    let ctx = t.make("Engine.Object", "Ctx");
    let fallback = t.make("Engine.Object", "Fallback");
    let pre = t.make("Engine.Object", "Pre");
    let none = t.vm.space.names.intern("None");
    let name = t.vm.space.names.intern("ToyData");
    for (c, n) in [(None, name), (Some(ctx), none), (Some(ctx), name)] {
        let r = t
            .call(FIRST_INSTANCE_DATA[0], None, vec![Value::Object(c), Value::Name(n), Value::Object(Some(fallback))])
            .unwrap();
        assert_eq!(r.ret, Value::Object(Some(fallback)));
        let r_all = t
            .call(
                ALL_INSTANCE_DATA,
                None,
                vec![Value::Object(c), Value::Name(n), Value::Array(Rc::new(vec![Value::Object(Some(pre))]))],
            )
            .unwrap();
        assert_eq!(r_all.ret, Value::Bool(false));
        assert_eq!(r_all.outs[2], Value::Array(Rc::new(vec![Value::Object(Some(pre))])));
    }
    // Omitted optional DefaultValue returns None.
    let r = t.call(FIRST_INSTANCE_DATA[0], None, vec![Value::Object(Some(ctx)), Value::Name(name)]).unwrap();
    assert_eq!(r.ret, Value::Object(None));
}

/// `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2 & §6 item 7: exact extraction semantics across
/// `StaticGetAllBehaviorContexts`, `StaticGetBehaviorContext`, `GetFirstInstanceDataObject`, and
/// `GetAllInstanceDataObjects` (using the reordered `TOY_IDT_ENUM`).
#[test]
fn instance_data_extraction_semantics_across_all_three_callers() {
    let mut t = toy(ParityMode::Off);
    let instanced = t.make("Engine.ToyInstanced", "Instanced");
    let a = t.make("Engine.Object", "ObjA");
    let comp_b = t.make("Engine.Object", "CompB");
    let pre = t.make("Engine.Object", "PreExisting");
    let fallback = t.make("Engine.Object", "Fallback");
    let data_name = t.vm.space.names.intern("SlotData");
    let zero_ctx = t.vm.space.classes.zero_value(&PropKind::Struct(t.context));
    let ctx_data = with(
        &t.vm,
        &with(&t.vm, &zero_ctx, "BehaviorContext", Value::Byte(0)),
        "InstancedDataContextName",
        Value::Name(data_name),
    );

    // Case 1: GetInstanceData returns (true, [IDT_Int, IDT_Object(A), IDT_ActorComponent(CompB), IDT_Actor(None)]).
    let entries_mixed = vec![
        t.union_entry("SlotData", "IDT_Int", None, None),
        t.union_entry("SlotData", "IDT_Object", Some(a), None),
        t.union_entry("SlotData", "IDT_ActorComponent", None, Some(comp_b)),
        t.union_entry("SlotData", "IDT_Actor", None, None),
    ];
    *t.instance_reply.borrow_mut() = InstanceDataReply { ok: true, entries: entries_mixed, ..Default::default() };

    let r_all_ctx = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(None),
                Value::Array(Rc::new(vec![Value::Object(Some(pre))])),
                ctx_data.clone(),
                Value::Object(Some(instanced)),
                Value::Object(None),
                Value::Object(None),
            ],
        )
        .unwrap();
    assert_eq!(r_all_ctx.ret, Value::Bool(true));
    assert_eq!(
        r_all_ctx.outs[1],
        Value::Array(Rc::new(vec![
            Value::Object(Some(pre)),
            Value::Object(Some(a)),
            Value::Object(Some(comp_b)),
            Value::Object(None),
        ])),
        "StaticGetAllBehaviorContexts appends A, CompB, and None without clearing"
    );

    let r_one_ctx = t
        .call(
            STATIC_CONTEXT,
            None,
            vec![
                Value::Object(None),
                ctx_data.clone(),
                Value::Object(Some(instanced)),
                Value::Object(None),
                Value::Object(None),
            ],
        )
        .unwrap();
    assert_eq!(r_one_ctx.ret, Value::Object(Some(a)));

    let r_first = t
        .call(
            FIRST_INSTANCE_DATA[0],
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
        )
        .unwrap();
    assert_eq!(
        r_first.ret,
        Value::Object(Some(fallback)),
        "GetFirstInstanceDataObject inspects entry 0 (IDT_Int) only and returns DefaultValue"
    );

    let r_all_helper = t
        .call(
            ALL_INSTANCE_DATA,
            None,
            vec![
                Value::Object(Some(instanced)),
                Value::Name(data_name),
                Value::Array(Rc::new(vec![Value::Object(Some(pre))])),
            ],
        )
        .unwrap();
    assert_eq!(r_all_helper.ret, Value::Bool(true));
    assert_eq!(
        r_all_helper.outs[2],
        Value::Array(Rc::new(vec![
            Value::Object(Some(pre)),
            Value::Object(Some(a)),
            Value::Object(Some(comp_b)),
        ])),
        "GetAllInstanceDataObjects skips None and appends onto existing"
    );

    // Case 2: GetInstanceData returns (true, [IDT_Object(None)]).
    let entries_none = vec![t.union_entry("SlotData", "IDT_Object", None, None)];
    *t.instance_reply.borrow_mut() = InstanceDataReply { ok: true, entries: entries_none, ..Default::default() };

    let r_first_none = t
        .call(
            FIRST_INSTANCE_DATA[0],
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
        )
        .unwrap();
    assert_eq!(r_first_none.ret, Value::Object(None), "IDT_Object(None) at index 0 replaces DefaultValue");

    let r_all_none = t
        .call(
            ALL_INSTANCE_DATA,
            None,
            vec![
                Value::Object(Some(instanced)),
                Value::Name(data_name),
                Value::Array(Rc::new(Vec::new())),
            ],
        )
        .unwrap();
    assert_eq!(r_all_none.ret, Value::Bool(false), "GetAllInstanceDataObjects skips None -> returns false");
    assert_eq!(r_all_none.outs[2], Value::Array(Rc::new(Vec::new())));

    let r_ctx_none = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(None),
                Value::Array(Rc::new(Vec::new())),
                ctx_data.clone(),
                Value::Object(Some(instanced)),
                Value::Object(None),
                Value::Object(None),
            ],
        )
        .unwrap();
    assert_eq!(r_ctx_none.ret, Value::Bool(true), "StaticGetAllBehaviorContexts marks true even for None object");
    assert_eq!(r_ctx_none.outs[1], Value::Array(Rc::new(vec![Value::Object(None)])));

    // Case 3: IDT_ActorComponent(CompB) and IDT_Actor(A) at index 0 for GetFirstInstanceDataObject.
    for (variant, obj, comp, want) in [
        ("IDT_ActorComponent", None, Some(comp_b), Some(comp_b)),
        ("IDT_ActorComponent", None, None, None),
        ("IDT_Actor", Some(a), None, Some(a)),
    ] {
        let entries = vec![t.union_entry("SlotData", variant, obj, comp)];
        *t.instance_reply.borrow_mut() = InstanceDataReply { ok: true, entries, ..Default::default() };
        let r = t
            .call(
                FIRST_INSTANCE_DATA[0],
                None,
                vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
            )
            .unwrap();
        assert_eq!(r.ret, Value::Object(want), "variant {variant}");
    }

    // Case 4: GetInstanceData returns (false, [IDT_Object(A)]): GetAllInstanceDataObjects ignores the bool return!
    let entries_a = vec![t.union_entry("SlotData", "IDT_Object", Some(a), None)];
    *t.instance_reply.borrow_mut() = InstanceDataReply { ok: false, entries: entries_a, ..Default::default() };

    let r_first_false = t
        .call(
            FIRST_INSTANCE_DATA[0],
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
        )
        .unwrap();
    assert_eq!(r_first_false.ret, Value::Object(Some(fallback)));

    let r_ctx_false = t
        .call(
            STATIC_ALL_CONTEXTS,
            None,
            vec![
                Value::Object(None),
                Value::Array(Rc::new(Vec::new())),
                ctx_data,
                Value::Object(Some(instanced)),
                Value::Object(None),
                Value::Object(None),
            ],
        )
        .unwrap();
    assert_eq!(r_ctx_false.ret, Value::Bool(false));
    assert_eq!(r_ctx_false.outs[1], Value::Array(Rc::new(Vec::new())));

    let r_all_false = t
        .call(
            ALL_INSTANCE_DATA,
            None,
            vec![
                Value::Object(Some(instanced)),
                Value::Name(data_name),
                Value::Array(Rc::new(Vec::new())),
            ],
        )
        .unwrap();
    assert_eq!(r_all_false.ret, Value::Bool(true), "GetAllInstanceDataObjects ignores GetInstanceData bool return");
    assert_eq!(r_all_false.outs[2], Value::Array(Rc::new(vec![Value::Object(Some(a))])));

    // Case 5: Post-write failure inside GetInstanceData is marked PARTIAL_WRITES; write-free failure is unmarked.
    *t.instance_reply.borrow_mut() = InstanceDataReply {
        ok: false,
        entries: Vec::new(),
        write_before_reply: false,
        fail_with_not_yet: true,
        calls: 0,
    };
    match t
        .call(
            FIRST_INSTANCE_DATA[0],
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
        )
        .unwrap_err()
    {
        VmError::NotYet(n) => assert!(!n.what.contains(PARTIAL_WRITES), "no write -> unmarked: {n}"),
        e => panic!("expected NotYet, got {e}"),
    }
    t.instance_reply.borrow_mut().write_before_reply = true;
    match t
        .call(
            FIRST_INSTANCE_DATA[0],
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
        )
        .unwrap_err()
    {
        VmError::NotYet(n) => assert!(n.what.contains(PARTIAL_WRITES), "write before refusal -> marked: {n}"),
        e => panic!("expected NotYet, got {e}"),
    }

    // Case 6: Out-of-range EInstanceDataType byte (e.g. 255) is treated as a non-object entry (returns DefaultValue / skipped).
    let zero_u = t.vm.space.classes.zero_value(&PropKind::Struct(t.inst_union));
    let oob_entry = with(&t.vm, &zero_u, "Type", Value::Byte(255));
    *t.instance_reply.borrow_mut() = InstanceDataReply { ok: true, entries: vec![oob_entry], ..Default::default() };
    let r_oob_first = t
        .call(
            FIRST_INSTANCE_DATA[0],
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Object(Some(fallback))],
        )
        .unwrap();
    assert_eq!(r_oob_first.ret, Value::Object(Some(fallback)));
    let r_oob_all = t
        .call(
            ALL_INSTANCE_DATA,
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Array(Rc::new(Vec::new()))],
        )
        .unwrap();
    assert_eq!(r_oob_all.ret, Value::Bool(false));

    // Case 7: Non-out arg 2 on GetAllInstanceDataObjects fails preflight BEFORE invoking GetInstanceData.
    let helper = t.vm.find_class("Engine.InstanceDataHelper").unwrap();
    let object = t.vm.find_class("Engine.Object").unwrap();
    let o = PropKind::Object { class: object };
    let bad_all_params = vec![
        param(&mut t.vm, "ContextObj", o.clone(), 0),
        param(&mut t.vm, "DataName", PropKind::Name, 0),
        param(&mut t.vm, "InstanceDataObjects", PropKind::Array(Box::new(o)), 0),
    ];
    let bad_all_f = declare(
        &mut t.vm,
        "Engine.InstanceDataHelper.ToyNonOutAllObjects",
        helper,
        bad_all_params,
        Some(PropKind::Bool),
    );
    t.vm.register_native_for(bad_all_f, Rc::new(all_instance_data)).unwrap();
    t.instance_reply.borrow_mut().calls = 0;
    let e = t
        .vm
        .call(
            bad_all_f,
            None,
            vec![Value::Object(Some(instanced)), Value::Name(data_name), Value::Array(Rc::new(Vec::new()))],
        )
        .unwrap_err();
    assert!(matches!(e, VmError::BadArgument { index: 2, .. }), "expected non-out preflight error, got {e}");
    assert_eq!(t.instance_reply.borrow().calls, 0, "GetInstanceData must not run on non-out parameter");
}

/// `Engine.InstanceDataHelper.GetInstanceDataState` appends exact `NameId` matches in index order without clearing.
#[test]
fn instance_data_state_appends_exact_name_matches_without_clearing() {
    let mut t = toy(ParityMode::Off);
    let a = t.make("Engine.Object", "ObjA");
    let b = t.make("Engine.Object", "ObjB");
    let c = t.make("Engine.Object", "ObjC");
    let e_pre = t.union_entry("Existing", "IDT_Object", Some(a), None);
    let e1 = t.union_entry("BodyMesh", "IDT_Object", Some(a), None);
    let e2 = t.union_entry("BodyMesh_1", "IDT_Object", Some(b), None);
    let e3 = t.union_entry("bodymesh", "IDT_Actor", Some(c), None);

    let zero_set = t.vm.space.classes.zero_value(&PropKind::Struct(t.inst_set));
    let state = with(&t.vm, &zero_set, "Data", Value::Array(Rc::new(vec![e1.clone(), e2.clone(), e3.clone()])));

    // Exact case-insensitive NameId match (e1 and e3 match "BodyMesh"; e2 "BodyMesh_1" has a distinct numbered name).
    let wanted = t.vm.space.names.intern("BodyMesh");
    let r = t
        .call(
            INSTANCE_DATA_STATE,
            None,
            vec![state.clone(), Value::Name(wanted), Value::Array(Rc::new(vec![e_pre.clone()]))],
        )
        .unwrap();
    assert_eq!(r.ret, Value::Bool(true));
    assert_eq!(r.outs[2], Value::Array(Rc::new(vec![e_pre.clone(), e1, e3])));

    // Distinct numbered NameId matches only BodyMesh_1.
    let numbered = t.vm.space.names.intern("BodyMesh_1");
    let r_num = t
        .call(
            INSTANCE_DATA_STATE,
            None,
            vec![state.clone(), Value::Name(numbered), Value::Array(Rc::new(Vec::new()))],
        )
        .unwrap();
    assert_eq!(r_num.ret, Value::Bool(true));
    assert_eq!(r_num.outs[2], Value::Array(Rc::new(vec![e2])));

    // No match: preserves pre-existing entries and returns false.
    let missing = t.vm.space.names.intern("NoSuchSlot");
    let r_miss = t
        .call(
            INSTANCE_DATA_STATE,
            None,
            vec![state, Value::Name(missing), Value::Array(Rc::new(vec![e_pre.clone()]))],
        )
        .unwrap();
    assert_eq!(r_miss.ret, Value::Bool(false));
    assert_eq!(r_miss.outs[2], Value::Array(Rc::new(vec![e_pre])));
}

/// Unloaded `IInstanceData` store object refuses with `NotYet::NotRead` without loading.
#[test]
fn unloaded_instance_data_target_refuses_without_loading() {
    let mut t = toy(ParityMode::Off);
    let cold = {
        let name = ow_core::PackageName::parse("Engine").unwrap();
        let (_, store) = t.vm.defs.code_mut();
        let id = store.load(&name).unwrap();
        let index = store.get(id).find_export("ColdInstanced").unwrap().expect("ColdInstanced export");
        t.vm.defs.handle_of_ref(&mut t.vm.space, id, index).unwrap()
    };
    assert!(t.vm.defs.is_unloaded(&t.vm.space, cold));
    let loads_before = t.vm.defs.load_transitions();
    let name = t.vm.space.names.intern("SlotData");
    match t
        .call(FIRST_INSTANCE_DATA[0], None, vec![Value::Object(Some(cold)), Value::Name(name)])
        .unwrap_err()
    {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("not loaded"), "{n}");
        }
        e => panic!("expected NotYet::NotRead, got {e}"),
    }
    assert!(t.vm.defs.is_unloaded(&t.vm.space, cold), "cold object must stay unloaded");
    assert_eq!(t.vm.defs.load_transitions(), loads_before);

    // Residency-only-on-dereference in PlayLocal:
    // 1. Cold Player on PlayerController is only class-checked (never dereferenced) -> returns false without loading.
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SMCold");
    let pawn = t.make("Engine.ToyPawn", "MayaCold");
    let pc = t.make("Engine.PlayerController", "PCCold");
    t.set(component, "SMI", Value::Object(Some(pawn)));
    t.set(pawn, "Controller", Value::Object(Some(pc)));
    t.set(pc, "Player", Value::Object(Some(cold)));
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.sm_entry));
    let local = with(&t.vm, &zero, "PlayLocal", Value::Bool(true));
    assert_eq!(t.call(SM_CAN_PLAY, Some(component), vec![local.clone()]).unwrap().ret, Value::Bool(false));
    assert!(t.vm.defs.is_unloaded(&t.vm.space, cold), "cold Player must stay unloaded");
    assert_eq!(t.vm.defs.load_transitions(), loads_before);

    // 2. Non-resident PlayerController (whose Player slot IS dereferenced) refuses write-free with NotRead.
    let pc_cls = t.vm.space.classes.by_path("Engine.PlayerController").unwrap();
    let short_pc = t
        .vm
        .space
        .alloc_stand_in(pc_cls, "ShortPC", ow_object::heap::Origin::Default { class: pc_cls })
        .unwrap();
    t.set(pawn, "Controller", Value::Object(Some(short_pc)));
    match t.call(SM_CAN_PLAY, Some(component), vec![local.clone()]).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(n.what.contains("not loaded"), "{n}");
        }
        e => panic!("expected NotYet::NotRead on unloaded PlayerController, got {e}"),
    }
    assert_eq!(t.vm.defs.load_transitions(), loads_before);

    // 3. Non-resident non-PlayerController (only class-checked) returns false without loading.
    let ctrl_cls = t.vm.space.classes.by_path("Engine.Controller").unwrap();
    let short_ctrl = t
        .vm
        .space
        .alloc_stand_in(ctrl_cls, "ShortCtrl", ow_object::heap::Origin::Default { class: ctrl_cls })
        .unwrap();
    t.set(pawn, "Controller", Value::Object(Some(short_ctrl)));
    assert_eq!(t.call(SM_CAN_PLAY, Some(component), vec![local]).unwrap().ret, Value::Bool(false));
    assert_eq!(t.vm.defs.load_transitions(), loads_before);
    assert!(t.vm.native_shadows().is_empty(), "zero native shadows");
}

/// `CanPlayBehaviorData` and `SpecialMoveComponent.RunBehaviors`: `PlayServer`, `PlayClient`, and `PlayLocal`
/// (`PlayerController.Player is Engine.LocalPlayer`, pure read-only, never calling `IsLocalController`).
#[test]
fn the_special_move_runs_the_entries_its_side_allows() {
    let mut t = toy(ParityMode::Off);
    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let pawn = t.make("Engine.ToyPawn", "Maya");
    let world = t.make("Engine.ToyWorldInfo", "World");
    let pc = t.make("Engine.PlayerController", "PC");
    let local_player = t.make("Engine.LocalPlayer", "LocalPlayer0");
    let net_conn = t.make("Engine.NetConnection", "NetConn0");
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

    t.set(pawn, "Controller", Value::Object(Some(pc)));
    assert_eq!(can(&mut t, &local), Value::Bool(false), "PlayerController with Player == None");
    t.set(pc, "Player", Value::Object(Some(net_conn)));
    assert_eq!(can(&mut t, &local), Value::Bool(false), "PlayerController with NetConnection");
    t.set(pc, "Player", Value::Object(Some(local_player)));
    assert_eq!(can(&mut t, &local), Value::Bool(true), "PlayerController with LocalPlayer");

    // Vehicle (subclass of Engine.Pawn) also qualifies for PlayLocal.
    let vehicle = t.make("Engine.ToyVehicle", "Runner");
    t.set(vehicle, "WorldInfo", Value::Object(Some(world)));
    t.set(vehicle, "Controller", Value::Object(Some(pc)));
    t.set(component, "SMI", Value::Object(Some(vehicle)));
    assert_eq!(can(&mut t, &local), Value::Bool(true), "Vehicle extends Pawn");
    t.set(component, "SMI", Value::Object(Some(pawn)));

    t.set(world, "NetMode", Value::Byte(2));
    assert_eq!(can(&mut t, &server), Value::Bool(false));
    assert_eq!(can(&mut t, &client), Value::Bool(true));
    t.set(world, "NetMode", Value::Byte(0));
    t.set(pc, "Player", Value::Object(None));
    t.call(SM_RUN_BEHAVIORS, Some(component), vec![list]).unwrap();
    assert_eq!(
        *t.log.borrow(),
        vec!["S self=Maya inst=- other=- init=Bool(true) counter=Int(0) delay=Float(0.0) tag=Int(0)".to_string()]
    );
    assert!(!t.is_local_called.get(), "CanPlayBehaviorData must never call IsLocalController");
}

/// `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.5 & §6 item 9: non-`Engine.Pawn` owners
/// (`ToyInteractiveObject`), AI controllers (`ToyMind`), script controllers, and foreign-package controllers all return
/// `false` for `PlayLocal` without ever invoking `IsLocalController`.
#[test]
fn play_local_non_pawn_and_non_player_controllers_return_false_without_calling_script() {
    let other = other_package();
    let mut t = toy_with(ParityMode::Off, &[("OtherGame.upk", &other)]);
    let other_class = t.vm.find_class("OtherGame.Controller").unwrap();
    let other_f = t.vm.find_method(other_class, "IsLocalController", None).unwrap().unwrap();
    let other_called = Rc::new(Cell::new(false));
    let other_spy = other_called.clone();
    t.vm.register_native_for(
        other_f,
        Rc::new(move |_c: &mut NativeCall<'_>| -> Result<Value, VmError> {
            other_spy.set(true);
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();

    let mind_f = t.vm.find_function("Engine.ToyMind.IsLocalController").unwrap();
    let mind_called = Rc::new(Cell::new(false));
    let mind_spy = mind_called.clone();
    t.vm.register_native_for(
        mind_f,
        Rc::new(move |_c: &mut NativeCall<'_>| -> Result<Value, VmError> {
            mind_spy.set(true);
            Ok(Value::Bool(true))
        }),
    )
    .unwrap();

    let component = t.make("GearboxFramework.SpecialMoveComponent", "SpecialMoveComponent0");
    let world = t.make("Engine.ToyWorldInfo", "World");
    let zero = t.vm.space.classes.zero_value(&PropKind::Struct(t.sm_entry));
    let local = with(&t.vm, &zero, "PlayLocal", Value::Bool(true));

    // Non-Engine.Pawn owner (WillowInteractiveObject equivalent): PlayLocal is false (no NotRead).
    let io = t.make("Engine.ToyInteractiveObject", "Chest");
    t.set(io, "WorldInfo", Value::Object(Some(world)));
    t.set(component, "SMI", Value::Object(Some(io)));
    assert_eq!(t.call(SM_CAN_PLAY, Some(component), vec![local.clone()]).unwrap().ret, Value::Bool(false));

    // AI pawn controlled by ToyMind / base Controller / script Controller / foreign Controller: all false on authority.
    let pawn = t.make("Engine.ToyPawn", "Bandit");
    t.set(pawn, "WorldInfo", Value::Object(Some(world)));
    t.set(component, "SMI", Value::Object(Some(pawn)));

    let mind = t.make("Engine.ToyMind", "Mind0");
    let base_ctrl = t.make("Engine.Controller", "Ctrl0");
    let script_ctrl = t.make("Engine.ToyScriptController", "ScriptCtrl0");
    let foreign_ctrl = t.vm.space.alloc(other_class, "ForeignCtrl0", None, Origin::Runtime).unwrap();
    for (label, ctrl) in [
        ("ToyMind (AI)", mind),
        ("base Engine.Controller", base_ctrl),
        ("ToyScriptController", script_ctrl),
        ("OtherGame.Controller", foreign_ctrl),
    ] {
        t.set(pawn, "Controller", Value::Object(Some(ctrl)));
        assert_eq!(
            t.call(SM_CAN_PLAY, Some(component), vec![local.clone()]).unwrap().ret,
            Value::Bool(false),
            "{label} must answer false for PlayLocal"
        );
    }
    assert!(!t.is_local_called.get(), "Engine.Controller.IsLocalController must never be called");
    assert!(!mind_called.get(), "ToyMind.IsLocalController must never be called");
    assert!(!other_called.get(), "OtherGame.Controller.IsLocalController must never be called");

    // Preflight still refuses a bad behavior in a later entry before any earlier allowed entry runs.
    let pc = t.make("Engine.PlayerController", "PC");
    let lp = t.make("Engine.LocalPlayer", "LP");
    t.set(pc, "Player", Value::Object(Some(lp)));
    t.set(pawn, "Controller", Value::Object(Some(pc)));
    let ok_local = {
        let list = t.behaviors(&[Some("L")]);
        with(&t.vm, &with(&t.vm, &zero, "Behaviors", list), "PlayLocal", Value::Bool(true))
    };
    let not_a_behavior = t.make("Engine.Object", "NotABehavior");
    let bad = with(
        &t.vm,
        &with(&t.vm, &zero, "Behaviors", Value::Array(Rc::new(vec![Value::Object(Some(not_a_behavior))]))),
        "PlayServer",
        Value::Bool(true),
    );
    let e = t
        .call(SM_RUN_BEHAVIORS, Some(component), vec![Value::Array(Rc::new(vec![ok_local, bad]))])
        .unwrap_err();
    assert!(e.to_string().contains("has no ApplyBehavior") && !e.to_string().contains(PARTIAL_WRITES), "{e}");
    assert!(t.log.borrow().is_empty(), "no behavior ran");
}

/// `GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart` (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md`
/// §3.4 & §6 item 8): fires on the anim definition's `BehaviorProviderDefinition` only, handles `Actor.GeneratedEvents`
/// (empty, base `SequenceEvent`, `SeqEvent_PopulatedActor`, non-matching `WillowSeqEvent_CustomEvent` as no-ops;
/// matching `WillowSeqEvent_CustomEvent` as `LayerAbsent` Kismet before mutating state; unread subclass as `NotRead`),
/// handles missing/invalid/unowned/released/crate handles cleanly, and checks residency without loading.
#[test]
fn anim_definition_events_fire_provider_and_preflight_generated_events() {
    let dir = std::env::temp_dir().join(format!(
        "ow-behavior-anim-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);

    let spec_a = Spec::new(
        "AnimProvA",
        vec![Seq {
            name: "Main",
            enabled_on_spawn: Some(true),
            events: vec![ev("OnStart", (0, 1)), ev("OnServerStart", (1, 1))],
            behaviors: vec![
                beh("StartA", "Behavior_ToySame", (0, 0)),
                beh("ServerStartA", "Behavior_ToySame", (0, 0)),
            ],
            links: vec![(0, -1, 0.0), (1, -1, 0.0)],
            ..Seq::default()
        }],
        vec![],
    );
    let spec_b = Spec::new(
        "AnimProvB",
        vec![Seq {
            name: "Other",
            enabled_on_spawn: Some(true),
            events: vec![ev("OnStart", (0, 1)), ev("OnServerStart", (1, 1))],
            behaviors: vec![
                beh("StartB", "Behavior_ToySame", (0, 0)),
                beh("ServerStartB", "Behavior_ToySame", (0, 0)),
            ],
            links: vec![(0, -1, 0.0), (1, -1, 0.0)],
            ..Seq::default()
        }],
        vec![],
    );
    let mut files = install(&[
        ("TestAnimA", provider_package(&spec_a)),
        ("TestAnimB", provider_package(&spec_b)),
    ]);
    let engine_bytes = package();
    files.push(("Engine.upk".to_string(), engine_bytes));
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let defs = DefStore::from_synthetic(&dir, &borrowed, IdentityPolicy::FirstInScanOrder, ParityMode::Off).unwrap();
    let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::new(AttributeSystem::new_empty()), ParityMode::Off);

    let object = vm.find_class("Engine.Object").unwrap();
    let seq_event = vm.find_class("Engine.SequenceEvent").unwrap();
    let populated_ev = vm
        .space
        .classes
        .define("GearboxFramework.SeqEvent_PopulatedActor", Some(seq_event), vec![])
        .unwrap();
    let custom_ev = vm
        .space
        .classes
        .define(
            "WillowGame.WillowSeqEvent_CustomEvent",
            Some(seq_event),
            vec![PropertyDecl::new(vm.space.names.intern("EventName"), PropKind::Name)],
        )
        .unwrap();
    let unread_ev = vm
        .space
        .classes
        .define("WillowGame.ToyUnreadSeqEvent", Some(seq_event), vec![])
        .unwrap();
    let handle = vm
        .space
        .classes
        .define_struct(
            "GearboxFramework.BehaviorConsumerHandle",
            None,
            vec![PropertyDecl::new(vm.space.names.intern("PID"), PropKind::Int)],
        )
        .unwrap();
    let bpd_cls = vm.find_class("GearboxFramework.BehaviorProviderDefinition").unwrap();
    let anim_cls = vm
        .space
        .classes
        .define(
            "GearboxFramework.GearboxAnimDefinition",
            Some(object),
            vec![PropertyDecl::new(
                vm.space.names.intern("BehaviorProviderDefinition"),
                PropKind::Object { class: bpd_cls },
            )],
        )
        .unwrap();
    let kernel_cls = vm.space.classes.define("GearboxFramework.BehaviorKernel", Some(object), vec![]).unwrap();
    let o = PropKind::Object { class: object };
    let h = PropKind::Struct(handle);
    let p_reg = vec![param(&mut vm, "Consumer", o.clone(), 0)];
    declare(&mut vm, REGISTER_CONSUMER, kernel_cls, p_reg, Some(h.clone()));
    let p_init = vec![param(&mut vm, "Handle", h.clone(), 0), param(&mut vm, "Provider", o.clone(), 0)];
    declare(&mut vm, INITIALIZE_PROVIDER, kernel_cls, p_init, None);
    let p_unreg = vec![param(&mut vm, "Handle", h.clone(), PropertyDecl::OUT)];
    declare(&mut vm, FORCE_UNREGISTER, kernel_cls, p_unreg, None);
    for path in ANIM_EVENTS {
        let p = vec![param(&mut vm, "ConsumerHandle", h.clone(), 0)];
        declare(&mut vm, path, anim_cls, p, None);
    }

    let fired = Rc::new(RefCell::new(Vec::<String>::new()));
    let fired_sink = fired.clone();
    registry::register(
        &mut vm,
        "WillowGame.Behavior_ToySame",
        Handler::run(move |_vm, p, id, event| {
            fired_sink.borrow_mut().push(format!("{event}:{}", p.behavior(id).name));
            Ok(vec![])
        }),
    )
    .unwrap();
    Pack.register(&mut vm).unwrap();

    // Load both providers and register both on one consumer actor.
    let load_def = |vm: &mut Vm, pkg: &str, export: &str| {
        let pkg_name = ow_core::PackageName::parse(pkg).unwrap();
        let (_, store) = vm.defs.code_mut();
        let id = store.load(&pkg_name).unwrap();
        let index = store.get(id).find_export(export).unwrap().expect("provider export");
        vm.defs.load_export(&mut vm.space, id, index, PropertyPrefix::Ordinary).unwrap()
    };
    let prov_a = load_def(&mut vm, "TestAnimA", "AnimProvA");
    let prov_b = load_def(&mut vm, "TestAnimB", "AnimProvB");
    let actor_cls = vm.find_class("Engine.Actor").unwrap();
    let consumer = vm.space.alloc(actor_cls, "MayaActor", None, Origin::Runtime).unwrap();
    let reg_f = vm.find_function(REGISTER_CONSUMER).unwrap();
    let init_f = vm.find_function(INITIALIZE_PROVIDER).unwrap();
    let unreg_f = vm.find_function(FORCE_UNREGISTER).unwrap();
    let on_start_f = vm.find_function(ANIM_EVENTS[0]).unwrap();
    let on_server_f = vm.find_function(ANIM_EVENTS[1]).unwrap();

    let consumer_handle = vm.call(reg_f, None, vec![Value::Object(Some(consumer))]).unwrap().ret;
    vm.call(init_f, None, vec![consumer_handle.clone(), Value::Object(Some(prov_a))]).unwrap();
    vm.call(init_f, None, vec![consumer_handle.clone(), Value::Object(Some(prov_b))]).unwrap();

    let anim_a = vm.space.alloc(anim_cls, "AnimDefA", None, Origin::Runtime).unwrap();
    let bpd_prop = vm.space.prop(anim_cls, "BehaviorProviderDefinition").unwrap();
    vm.space.write(anim_a, PropAddr::scalar(bpd_prop), Value::Object(Some(prov_a))).unwrap();

    // 1. Empty GeneratedEvents: OnStart fires AnimProvA only (not AnimProvB).
    vm.call(on_start_f, Some(anim_a), vec![consumer_handle.clone()]).unwrap();
    assert_eq!(*fired.borrow(), vec!["OnStart:StartA".to_string()]);
    fired.borrow_mut().clear();

    // 2. OnServerStart fires OnServerStart on AnimProvA only.
    vm.call(on_server_f, Some(anim_a), vec![consumer_handle.clone()]).unwrap();
    assert_eq!(*fired.borrow(), vec!["OnServerStart:ServerStartA".to_string()]);
    fired.borrow_mut().clear();

    // 3. GeneratedEvents with base SequenceEvent, SeqEvent_PopulatedActor, and non-matching CustomEvent: no-op!
    let ev_base = vm.space.alloc(seq_event, "BaseEv", None, Origin::Runtime).unwrap();
    let ev_pop = vm.space.alloc(populated_ev, "PopEv", None, Origin::Runtime).unwrap();
    let ev_other = vm.space.alloc(custom_ev, "OtherCustomEv", None, Origin::Runtime).unwrap();
    let ev_name_prop = vm.space.prop(custom_ev, "EventName").unwrap();
    let other_name = vm.space.names.intern("OnOther");
    vm.space.write(ev_other, PropAddr::scalar(ev_name_prop), Value::Name(other_name)).unwrap();
    let gen_prop = vm.space.prop(actor_cls, "GeneratedEvents").unwrap();
    vm.space
        .write(
            consumer,
            PropAddr::scalar(gen_prop),
            Value::Array(Rc::new(vec![
                Value::Object(None),
                Value::Object(Some(ev_base)),
                Value::Object(Some(ev_pop)),
                Value::Object(Some(ev_other)),
            ])),
        )
        .unwrap();
    vm.call(on_start_f, Some(anim_a), vec![consumer_handle.clone()]).unwrap();
    assert_eq!(*fired.borrow(), vec!["OnStart:StartA".to_string()]);
    fired.borrow_mut().clear();

    // 4. Matching WillowSeqEvent_CustomEvent (EventName == OnStart): LayerAbsent (Kismet) BEFORE Step 1 fires!
    let ev_match = vm.space.alloc(custom_ev, "StartCustomEv", None, Origin::Runtime).unwrap();
    let start_name = vm.space.names.intern("OnStart");
    vm.space.write(ev_match, PropAddr::scalar(ev_name_prop), Value::Name(start_name)).unwrap();
    vm.space
        .write(consumer, PropAddr::scalar(gen_prop), Value::Array(Rc::new(vec![Value::Object(Some(ev_match))])))
        .unwrap();
    match vm.call(on_start_f, Some(anim_a), vec![consumer_handle.clone()]).unwrap_err() {
        VmError::NotYet(n) => {
            assert!(matches!(n.missing, Missing::LayerAbsent(_)), "expected LayerAbsent, got {n}");
            assert!(!n.what.contains(PARTIAL_WRITES), "must refuse in preflight before writes: {n}");
        }
        e => panic!("expected LayerAbsent, got {e}"),
    }
    assert!(fired.borrow().is_empty(), "provider must NOT fire when GeneratedEvents preflight refuses");
    // Same consumer still succeeds for OnServerStart because EventName is OnStart (not OnServerStart).
    vm.call(on_server_f, Some(anim_a), vec![consumer_handle.clone()]).unwrap();
    assert_eq!(*fired.borrow(), vec!["OnServerStart:ServerStartA".to_string()]);
    fired.borrow_mut().clear();

    // 5. Unread SequenceEvent subclass: NotRead before Step 1 fires.
    let ev_unread = vm.space.alloc(unread_ev, "UnreadEv", None, Origin::Runtime).unwrap();
    vm.space
        .write(consumer, PropAddr::scalar(gen_prop), Value::Array(Rc::new(vec![Value::Object(Some(ev_unread))])))
        .unwrap();
    match vm.call(on_start_f, Some(anim_a), vec![consumer_handle.clone()]).unwrap_err() {
        VmError::NotYet(n) => {
            assert_eq!(n.missing, Missing::NotRead);
            assert!(!n.what.contains(PARTIAL_WRITES), "{n}");
        }
        e => panic!("expected NotRead, got {e}"),
    }
    assert!(fired.borrow().is_empty());

    // 6. None provider, invalid PID (-1), unowned PID, and released PID: all no-ops.
    vm.space.write(consumer, PropAddr::scalar(gen_prop), Value::Array(Rc::new(Vec::new()))).unwrap();
    let anim_empty = vm.space.alloc(anim_cls, "AnimDefEmpty", None, Origin::Runtime).unwrap();
    vm.call(on_start_f, Some(anim_empty), vec![consumer_handle.clone()]).unwrap();
    let zero_h = vm.space.classes.zero_value(&h);
    let invalid_h = with(&vm, &zero_h, "PID", Value::Int(-1));
    let unowned_h = with(&vm, &zero_h, "PID", Value::Int(999));
    vm.call(on_start_f, Some(anim_a), vec![invalid_h]).unwrap();
    vm.call(on_start_f, Some(anim_a), vec![unowned_h]).unwrap();
    assert!(fired.borrow().is_empty());

    // Crate-owned PID refuses with NotPorted.
    let crate_pid = allocate(&mut vm, "ow-combat", 50).unwrap();
    let crate_h = with(&vm, &zero_h, "PID", Value::Int(crate_pid));
    match vm.call(on_start_f, Some(anim_a), vec![crate_h]).unwrap_err() {
        VmError::NotYet(n) => assert_eq!(n.missing, Missing::NotPorted),
        e => panic!("expected NotPorted, got {e}"),
    }

    // Released PID is a no-op.
    vm.call(unreg_f, None, vec![consumer_handle.clone()]).unwrap();
    vm.call(on_start_f, Some(anim_a), vec![consumer_handle]).unwrap();
    assert!(fired.borrow().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// The preflight (review r1 of #439, item 2a): an entry that cannot be dispatched is refused before any entry runs.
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

/// The record starts from the plain zero value, not the struct's defaults (review r1 of #439, item 5).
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

/// The preflight runs the VM's own call-entry check with the dispatch's arguments (review r2 of #439, item 3).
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

/// The preflight's call-entry check refuses an unbound native `ApplyBehavior` in Off before any behavior runs.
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

#[test]
fn run_behaviors_rejects_declared_only_record_and_event_data_structs_write_free() {
    let mut t = toy(ParityMode::Off);
    let obj_cls = t.vm.find_class("Engine.Object").unwrap();
    let behavior_cls = t.vm.find_class("Engine.BehaviorBase").unwrap();

    // Case 1: ApplyBehavior whose record parameter (param 1) is a declared-only struct.
    let undeclared_record = t.vm.space.classes.declare_struct("Test.DeclaredOnlyRecord").unwrap();
    let bad_rec_cls = t
        .vm
        .space
        .classes
        .define("Test.BadRecordBehavior", Some(behavior_cls), vec![])
        .unwrap();
    let rec_params = vec![
        param(&mut t.vm, "SelfObject", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "KernelInfo", PropKind::Struct(undeclared_record), PropertyDecl::OUT),
        param(&mut t.vm, "Instigator", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "Other", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "EventData", PropKind::Int, 0),
    ];
    let rec_fn = declare(&mut t.vm, "Test.BadRecordBehavior.ApplyBehavior", bad_rec_cls, rec_params, None);
    t.vm.declare_method(bad_rec_cls, "ApplyBehavior", None, rec_fn).unwrap();
    let bad_rec = t.vm.space.alloc(bad_rec_cls, "BadRec", None, Origin::Runtime).unwrap();

    let before = t.vm.space.heap.committed_writes();
    let err = t
        .call(
            RUN_BEHAVIORS,
            None,
            vec![Value::Array(Rc::new(vec![Value::Object(Some(bad_rec))])), Value::Object(None)],
        )
        .unwrap_err();
    assert!(
        matches!(err, VmError::Script { ref message, .. } if message.contains("record parameter struct has no defined layout")),
        "expected VmError::Script for declared-only record struct, got {err:?}"
    );
    assert_eq!(t.vm.space.heap.committed_writes(), before, "declared-only record refusal must be write-free");

    // Case 2: ApplyBehavior whose event data parameter (param 4) is a declared-only struct.
    let undeclared_event = t.vm.space.classes.declare_struct("Test.DeclaredOnlyEventData").unwrap();
    let valid_record = t
        .vm
        .space
        .classes
        .define_struct(
            "Test.ValidRecordForEventTest",
            None,
            vec![PropertyDecl::new(
                t.vm.space.names.intern("bIsInitialRunOfThisBehavior"),
                PropKind::Bool,
            )],
        )
        .unwrap();
    let bad_ev_cls = t
        .vm
        .space
        .classes
        .define("Test.BadEventBehavior", Some(behavior_cls), vec![])
        .unwrap();
    let ev_params = vec![
        param(&mut t.vm, "SelfObject", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "KernelInfo", PropKind::Struct(valid_record), PropertyDecl::OUT),
        param(&mut t.vm, "Instigator", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "Other", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "EventData", PropKind::Struct(undeclared_event), 0),
    ];
    let ev_fn = declare(&mut t.vm, "Test.BadEventBehavior.ApplyBehavior", bad_ev_cls, ev_params, None);
    t.vm.declare_method(bad_ev_cls, "ApplyBehavior", None, ev_fn).unwrap();
    let bad_ev = t.vm.space.alloc(bad_ev_cls, "BadEv", None, Origin::Runtime).unwrap();

    let before2 = t.vm.space.heap.committed_writes();
    let err2 = t
        .call(
            RUN_BEHAVIORS,
            None,
            vec![Value::Array(Rc::new(vec![Value::Object(Some(bad_ev))])), Value::Object(None)],
        )
        .unwrap_err();
    assert!(
        matches!(err2, VmError::Script { ref message, .. } if message.contains("event data parameter struct has no defined layout")),
        "expected VmError::Script for declared-only event data struct, got {err2:?}"
    );
    assert_eq!(t.vm.space.heap.committed_writes(), before2, "declared-only event data refusal must be write-free");

    // Case 3: ApplyBehavior with an extra optional parameter (param 5) typed as a declared-only struct must refuse
    // write-free in preflight too (and ClassTable::define_struct already forbids defining an outer struct containing
    // a by-value declared-only inner struct).
    let undeclared_extra = t.vm.space.classes.declare_struct("Test.DeclaredOnlyExtraParam").unwrap();
    assert!(
        t.vm
            .space
            .classes
            .define_struct(
                "Test.OuterWithByValueDeclaredInner",
                None,
                vec![PropertyDecl::new(
                    t.vm.space.names.intern("Inner"),
                    PropKind::Struct(undeclared_extra),
                )],
            )
            .is_err(),
        "ClassTable::define_struct forbids by-value declared-only nested structs"
    );
    let bad_extra_cls = t
        .vm
        .space
        .classes
        .define("Test.BadExtraParamBehavior", Some(behavior_cls), vec![])
        .unwrap();
    let extra_params = vec![
        param(&mut t.vm, "SelfObject", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "KernelInfo", PropKind::Struct(valid_record), PropertyDecl::OUT),
        param(&mut t.vm, "Instigator", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "Other", PropKind::Object { class: obj_cls }, 0),
        param(&mut t.vm, "EventData", PropKind::Int, 0),
        param(&mut t.vm, "Extra", PropKind::Struct(undeclared_extra), PropertyDecl::OPTIONAL),
    ];
    let extra_fn = declare(&mut t.vm, "Test.BadExtraParamBehavior.ApplyBehavior", bad_extra_cls, extra_params, None);
    t.vm.declare_method(bad_extra_cls, "ApplyBehavior", None, extra_fn).unwrap();
    let bad_extra = t.vm.space.alloc(bad_extra_cls, "BadExtra", None, Origin::Runtime).unwrap();

    let before3 = t.vm.space.heap.committed_writes();
    let err3 = t
        .call(
            RUN_BEHAVIORS,
            None,
            vec![Value::Array(Rc::new(vec![Value::Object(Some(bad_extra))])), Value::Object(None)],
        )
        .unwrap_err();
    assert!(
        matches!(err3, VmError::Script { ref message, .. } if message.contains("parameter 5 struct has no defined layout")),
        "expected VmError::Script for declared-only parameter 5 struct, got {err3:?}"
    );
    assert_eq!(t.vm.space.heap.committed_writes(), before3, "declared-only parameter 5 refusal must be write-free");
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

#[test]
fn off_skipped_properties_refuse_write_free_with_not_read() {
    use ow_package::testkit::Export;
    use ow_package::testkit::reflect::Declarations;

    let dir = std::env::temp_dir().join(format!(
        "ow-behavior-run-skipped-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let pkg = {
        let mut d = Declarations::new(&["Object", "Byte", "Int", "Array", "Name"]);
        let object = d.cls("Object", 0);
        let actor = d.cls("Actor", object);
        d.array_of(actor, "GeneratedEvents", "Object", object);
        let net_enum = d.enum_(actor, "ENetMode", &["NM_Standalone", "NM_Client"]);
        let world_info = d.cls("WorldInfo", actor);
        d.prop("Byte", world_info, "NetMode", net_enum);
        let sm_comp = d.cls("SpecialMoveComponent", object);
        d.prop("Object", sm_comp, "SMI", object);

        // CDO with skipped-decode NetMode (IntProperty vs ByteProperty) and child inheriting vs overriding cleanly.
        let mut bad_wi = 0i32.to_le_bytes().to_vec();
        bad_wi.extend_from_slice(&d.p.tag("NetMode", "IntProperty", &1i32.to_le_bytes()));
        bad_wi.extend_from_slice(&d.none);
        let bad_wi_id = d.p.add_export(world_info, "Default__WorldInfo", bad_wi);

        let mut inh_wi = 0i32.to_le_bytes().to_vec();
        inh_wi.extend_from_slice(&d.none);
        let mut inh_wi_exp = Export::new(world_info, "WorldInfo_Inherited", inh_wi);
        inh_wi_exp.archetype = bad_wi_id;
        d.p.add_export_with(inh_wi_exp);

        let mut clean_wi = 0i32.to_le_bytes().to_vec();
        clean_wi.extend_from_slice(&d.p.byte_tag("NetMode", 1));
        clean_wi.extend_from_slice(&d.none);
        let mut clean_wi_exp = Export::new(world_info, "WorldInfo_Clean", clean_wi);
        clean_wi_exp.archetype = bad_wi_id;
        d.p.add_export_with(clean_wi_exp);

        // CDO with skipped-decode Actor.GeneratedEvents (IntProperty vs ArrayProperty) and inherited child.
        let mut bad_actor = 0i32.to_le_bytes().to_vec();
        bad_actor.extend_from_slice(&d.p.tag("GeneratedEvents", "IntProperty", &1i32.to_le_bytes()));
        bad_actor.extend_from_slice(&d.none);
        let bad_actor_id = d.p.add_export(actor, "Default__Actor", bad_actor);

        let mut inh_actor = 0i32.to_le_bytes().to_vec();
        inh_actor.extend_from_slice(&d.none);
        let mut inh_actor_exp = Export::new(actor, "Actor_Inherited", inh_actor);
        inh_actor_exp.archetype = bad_actor_id;
        d.p.add_export_with(inh_actor_exp);

        // SpecialMoveComponent with skipped-decode SMI.
        let mut bad_sm = 0i32.to_le_bytes().to_vec();
        bad_sm.extend_from_slice(&d.p.tag("SMI", "IntProperty", &1i32.to_le_bytes()));
        bad_sm.extend_from_slice(&d.none);
        d.p.add_export(sm_comp, "SM_Skipped", bad_sm);

        d.p.build()
    };
    let defs = DefStore::from_synthetic(
        &dir,
        &[("Engine.upk", pkg.as_slice())],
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
    let wi_cdo = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.Default__WorldInfo").unwrap())
        .unwrap()
        .unwrap();
    let wi_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.WorldInfo_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let wi_clean = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.WorldInfo_Clean").unwrap())
        .unwrap()
        .unwrap();
    let actor_inh = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.Actor_Inherited").unwrap())
        .unwrap()
        .unwrap();
    let sm_bad = vm
        .defs
        .find(&mut vm.space, &ObjectPath::parse("Engine.SM_Skipped").unwrap())
        .unwrap()
        .unwrap();

    let err_wi_cdo = is_client(&vm, wi_cdo, SM_CAN_PLAY).unwrap_err();
    assert!(matches!(&err_wi_cdo, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_wi_cdo:?}");
    let err_wi_inh = is_client(&vm, wi_inh, SM_CAN_PLAY).unwrap_err();
    assert!(matches!(&err_wi_inh, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_wi_inh:?}");
    assert!(is_client(&vm, wi_clean, SM_CAN_PLAY).unwrap());

    let err_ge = preflight_generated_events(&vm, actor_inh, "OnStart", ANIM_EVENTS[0]).unwrap_err();
    assert!(matches!(&err_ge, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_ge:?}");

    let err_smi = sm_owner(&vm, sm_bad, SM_CAN_PLAY).unwrap_err();
    assert!(matches!(&err_smi, VmError::NotYet(n) if n.missing == Missing::NotRead), "{err_smi:?}");

    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
}
