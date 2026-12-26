//! Owner: lane W4-INTERP2 (architecture section 8). Delegates: delegate calls, delegate values and the delegate
//! comparisons, a port of `callDelegate` and the delegate cases of `eval` in `src/interp.cpp` (`LetDelegate` is the
//! plain `Let` there and in `eval.rs`). AI-assisted (Claude Code).
//!
//! - **A delegate value** names an object and a function. `DelegateProperty` and `InstanceDelegate` give the running
//!   context's object and the named function; `EmptyDelegate` gives an unbound delegate (`Value::Delegate(None)`, the
//!   C++ delegate kind with no object and no function).
//! - **A delegate call** (`DelegateFunction`: a byte saying the delegate is a local, the delegate's own function, the
//!   delegate property's name, then the arguments) reads the delegate property of the context object. When it is
//!   bound to an object and a function name, the function is found on that object's class in its current state and
//!   called on that object; otherwise the delegate's own declaration (its default body) is called on the context
//!   object. No function is logged (`delegate <name> is not bound`) and gives None. The arguments are bound as for any
//!   call (`eval::call_function`).
//! - **A delegate held in a local variable.** The C++ does not read it and always calls the declaration (its own note:
//!   "not supported yet", UNVERIFIED). Under `ParityMode::Reference` that is reproduced; in `ParityMode::Off` local and
//!   instance delegates share one dispatch path (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §6.2): live bound
//!   delegates and unbound-object explicit-name delegates dispatch directly, while unbound (`FunctionName == ""`) and
//!   pending-kill bound delegates refuse write-free and before evaluating arguments with `NotYet::not_ported` until
//!   `ow-object`/`ow-vm` carry `DelegateProperty` source-delegate linkage metadata.
//! - **The comparisons** (`==` and `!=`, delegate with delegate or with a function) compare the object and the
//!   function name of both sides, as the C++ compares its value's object and text fields: a value that is not a
//!   delegate contributes its object (an object reference), its text (a string or a name), or nothing. Names compare
//!   by their text as interned (names are interned case-insensitively, so the first spelling met is the text; the C++
//!   compares the two spellings byte for byte).
//!
//! Status: a port of the C++ reading; every rule here is UNVERIFIED in the running game.

use std::collections::VecDeque;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{NameId, ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::{DelegateValue, Value};
use ow_script::decode::Expr;
use ow_script::ops::op;

use super::eval::{Ctx, Frame, call_function, eval, local_place_of, read};
use super::load::{function_at, loaded_for_read, script_error};
use crate::api::Vm;
use crate::error::VmError;

/// The delegate values and comparisons (every delegate opcode but the call and `LetDelegate`).
pub(crate) fn expression(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    match e.op {
        op::EMPTY_DELEGATE => Ok(Value::Delegate(None)),
        op::DELEGATE_PROPERTY | op::INSTANCE_DELEGATE => {
            let name = e
                .names
                .first()
                .ok_or_else(|| missing(f, e, "a function name"))?;
            let function = vm.space.names.intern(name);
            Ok(Value::Delegate(Some(DelegateValue {
                object: ctx,
                function,
            })))
        }
        op::EQUAL_EQUAL_DEL_DEL
        | op::EQUAL_EQUAL_DEL_FUNC
        | op::NOT_EQUAL_DEL_DEL
        | op::NOT_EQUAL_DEL_FUNC => {
            let a = eval(
                vm,
                f,
                e.kids.first().ok_or_else(|| missing(f, e, "operand 0"))?,
                ctx,
            )?;
            let b = eval(
                vm,
                f,
                e.kids.get(1).ok_or_else(|| missing(f, e, "operand 1"))?,
                ctx,
            )?;
            let same = parts(vm, &a) == parts(vm, &b);
            let equal = matches!(e.op, op::EQUAL_EQUAL_DEL_DEL | op::EQUAL_EQUAL_DEL_FUNC);
            Ok(Value::Bool(if equal { same } else { !same }))
        }
        other => Err(script_error(
            f.path(),
            format!("expression 0x{other:02x} is not a delegate expression"),
        )),
    }
}

fn missing(f: &Frame, e: &Expr, what: &str) -> VmError {
    script_error(
        f.path(),
        format!("expression 0x{:02x} has no {what} in {}", e.op, f.path()),
    )
}

/// The object and the text a comparison compares (the C++ value's `o` and `s` fields).
fn parts(vm: &Vm, v: &Value) -> (Option<ObjRef>, String) {
    match v {
        Value::Delegate(Some(d)) => (d.object, vm.space.names.text(d.function).into_owned()),
        Value::Object(o) | Value::Interface(o) => (*o, String::new()),
        Value::Str(s) => (None, s.to_string()),
        Value::Name(n) => (None, vm.space.names.text(*n).into_owned()),
        _ => (None, String::new()),
    }
}

/// `DelegateFunction` (opcode 42, C++ `callDelegate`; `NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §6.2,
/// UNVERIFIED in game).
///
/// In `ParityMode::Off`, local and instance delegates share one dispatch path:
/// - a live bound delegate (`object: Some(obj)`, non-empty `function`) dispatches `function` on `obj` in its current
///   class/state;
/// - an unbound-object delegate with an explicit non-empty `function` (`object: None`, non-empty `function`) dispatches
///   `function` on `ctx`;
/// - an unbound delegate with empty `function` (including after a bound pending-kill object would clear the slot in
///   place) requires `DelegateProperty` source-delegate linkage metadata to distinguish logging/skipping arguments from
///   invoking `declared` on `ctx`; until `ow-object`/`ow-vm` carry that metadata, `ParityMode::Off` refuses write-free,
///   load-free, and before evaluating arguments with `NotYet::not_ported` ([`UNBOUND_LINKAGE_UNKNOWN`]).
///
/// `ParityMode::Reference` keeps the C++ reference interpreter behavior unchanged.
pub(crate) fn call(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let property = e
        .names
        .first()
        .ok_or_else(|| missing(f, e, "a delegate property name"))?
        .clone();
    let local = e.bytes.first().is_some_and(|&b| b != 0);
    let declared = *e
        .refs
        .first()
        .ok_or_else(|| missing(f, e, "a delegate function reference"))?;
    let held = if local {
        local_delegate(vm, f, &property)?
    } else {
        property_delegate(vm, f, ctx, &property)?
    };
    if vm.parity != ParityMode::Off {
        let (function, target) = match bound(vm, &held) {
            Some((object, name)) => {
                let (class, state) = {
                    let o = vm.space.heap.get(object)?;
                    (o.class, o.state)
                };
                (vm.find_method(class, &name, state)?, Some(object))
            }
            None => (function_at(vm, f.code.package, declared)?, ctx),
        };
        let Some(function) = function else {
            vm.log.push(format!("delegate {property} is not bound"));
            return Ok(Value::None);
        };
        return call_function(vm, f, function, target, e);
    }

    // ParityMode::Off unified local/instance dispatch (NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §6.2).
    // Check pending-kill BEFORE mutating the slot or evaluating arguments: clearing a pending-kill slot produces an
    // unbound (`FunctionName == ""`) delegate whose source-delegate linkage metadata is not yet carried by
    // `ow-object`/`ow-vm`, so refuse write-free and before evaluating arguments rather than partially mutating or
    // silently falling back to `declared` (unless opt-in `UnboundDelegateNoOp` is enabled; UNVERIFIED in game).
    let code_loads = vm.class_code_loads();
    if let Value::Delegate(Some(DelegateValue {
        object: Some(object),
        ..
    })) = held
        && is_pending_kill(vm, object)?
    {
        return handle_unbound_or_refuse(vm, UnboundDelegateReason::PendingKill, &property);
    }

    let mark_partial = |vm: &Vm, e: VmError| match e {
        VmError::NotYet(n) if vm.class_code_loads() != code_loads => n.after_partial_writes().into(),
        other => other,
    };

    let (function, target) = match held {
        Value::Delegate(Some(DelegateValue {
            object: Some(object),
            function: fn_name_id,
        })) if fn_name_id != NameId::NONE => {
            let name = vm
                .space
                .names
                .get(fn_name_id)
                .ok_or_else(|| script_error(f.path(), format!("delegate holds unknown NameId {fn_name_id:?}")))?
                .into_owned();
            if name.is_empty() {
                return handle_unbound_or_refuse(vm, UnboundDelegateReason::Unbound, &property);
            }
            let (class, state) = {
                let o = vm.space.heap.get(object)?;
                (o.class, o.state)
            };
            if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
                return Err(mark_partial(
                    vm,
                    NotYet::not_read(
                        format!("delegate call on object whose class is not defined ({name})"),
                        DELEGATE_GAPS_RECORD,
                    )
                    .into(),
                ));
            }
            (vm.find_method(class, &name, state).map_err(|e| mark_partial(vm, e))?, Some(object))
        }
        Value::Delegate(Some(DelegateValue {
            object: None,
            function: fn_name_id,
        })) if fn_name_id != NameId::NONE => {
            let name = vm
                .space
                .names
                .get(fn_name_id)
                .ok_or_else(|| script_error(f.path(), format!("delegate holds unknown NameId {fn_name_id:?}")))?
                .into_owned();
            if name.is_empty() {
                return handle_unbound_or_refuse(vm, UnboundDelegateReason::Unbound, &property);
            }
            if let Some(ctx_obj) = ctx {
                let (class, state) = {
                    let o = vm.space.heap.get(ctx_obj)?;
                    (o.class, o.state)
                };
                if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
                    return Err(mark_partial(
                        vm,
                        NotYet::not_read(
                            format!("delegate call on context whose class is not defined ({name})"),
                            DELEGATE_GAPS_RECORD,
                        )
                        .into(),
                    ));
                }
                (vm.find_method(class, &name, state).map_err(|e| mark_partial(vm, e))?, ctx)
            } else {
                (None, None)
            }
        }
        _ => {
            return handle_unbound_or_refuse(vm, UnboundDelegateReason::Unbound, &property);
        }
    };
    let Some(function) = function else {
        vm.log.push(format!("delegate {property} is not bound"));
        return Ok(Value::None);
    };
    call_function(vm, f, function, target, e).map_err(|e| mark_partial(vm, e))
}

const DELEGATE_GAPS_RECORD: &str = "docs/verification/NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md (section 6.2)";
pub(crate) const UNBOUND_LINKAGE_UNKNOWN: &str =
    "DelegateFunction: unbound delegate call without source-delegate linkage metadata";

/// Hard upper bound on retained records in [`UnboundDelegateNoOp`].
pub const HARD_MAX_DELEGATE_RECORDS: usize = 4_096;
/// Maximum UTF-8 byte length of a stored delegate property label.
const MAX_DELEGATE_LABEL_BYTES: usize = 128;
const UNBOUND_DELEGATE_NOOP_KEY: &str = "UnboundDelegateNoOp";

/// Why an opted-in [`UnboundDelegateNoOp`] call returned `Value::None` instead of refusing (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnboundDelegateReason {
    /// Empty or `None` delegate value without source-delegate linkage metadata.
    Unbound,
    /// Bound delegate target object was destroyed or marked pending-kill.
    PendingKill,
}

/// One bounded record emitted by [`UnboundDelegateNoOp`] (`ParityMode::Off` only; **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnboundDelegateRecord {
    /// Monotonic 0-based sequence number.
    pub seq: u64,
    /// Why the call was skipped.
    pub reason: UnboundDelegateReason,
    /// Bounded UTF-8 delegate property name.
    pub property: String,
}

/// Opt-in, bounded `ParityMode::Off` service allowing unbound and pending-kill delegate calls to log and return
/// `Value::None` instead of halting on [`UNBOUND_LINKAGE_UNKNOWN`] (**UNVERIFIED** in the running game).
///
/// Never installed automatically: `ParityMode::Reference` refuses registration, and unconfigured `ParityMode::Off`
/// keeps refusing with [`UNBOUND_LINKAGE_UNKNOWN`]. Residency, undefined-class, and skipped-property checks in
/// `is_pending_kill` remain strictly enforced even when enabled.
#[derive(Debug)]
pub struct UnboundDelegateNoOp {
    max_records: usize,
    next_seq: u64,
    dropped_records: u64,
    unbound_calls: u64,
    pending_kill_calls: u64,
    records: VecDeque<UnboundDelegateRecord>,
}

impl UnboundDelegateNoOp {
    /// Creates an empty tracker with capacity clamped to `0..=HARD_MAX_DELEGATE_RECORDS`.
    pub fn new(max_records: usize) -> Self {
        Self {
            max_records: max_records.min(HARD_MAX_DELEGATE_RECORDS),
            next_seq: 0,
            dropped_records: 0,
            unbound_calls: 0,
            pending_kill_calls: 0,
            records: VecDeque::new(),
        }
    }

    pub fn max_records(&self) -> usize {
        self.max_records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn dropped_records(&self) -> u64 {
        self.dropped_records
    }

    pub fn unbound_calls(&self) -> u64 {
        self.unbound_calls
    }

    pub fn pending_kill_calls(&self) -> u64 {
        self.pending_kill_calls
    }

    pub fn snapshot(&self) -> Vec<UnboundDelegateRecord> {
        self.records.iter().cloned().collect()
    }

    pub fn drain(&mut self) -> Vec<UnboundDelegateRecord> {
        self.records.drain(..).collect()
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }

    fn record(&mut self, reason: UnboundDelegateReason, property: &str) -> bool {
        match reason {
            UnboundDelegateReason::Unbound => {
                self.unbound_calls = self.unbound_calls.saturating_add(1);
            }
            UnboundDelegateReason::PendingKill => {
                self.pending_kill_calls = self.pending_kill_calls.saturating_add(1);
            }
        }
        if self.records.len() >= self.max_records {
            self.dropped_records = self.dropped_records.saturating_add(1);
            return false;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.records.push_back(UnboundDelegateRecord {
            seq,
            reason,
            property: truncate_utf8(property, MAX_DELEGATE_LABEL_BYTES),
        });
        true
    }
}

/// Enables [`UnboundDelegateNoOp`] on `vm` (`ParityMode::Off` only; **UNVERIFIED** in game).
/// Refuses `ParityMode::Reference` and duplicate registration with [`VmError::Registration`].
pub fn enable_unbound_delegate_noop(
    vm: &mut Vm,
    max_records: usize,
) -> Result<std::rc::Rc<std::cell::RefCell<UnboundDelegateNoOp>>, VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: UNBOUND_DELEGATE_NOOP_KEY.to_string(),
            reason: "UnboundDelegateNoOp is an Off-only opt-in; Reference keeps delegate dispatch unchanged",
        });
    }
    vm.add_service(UnboundDelegateNoOp::new(max_records))
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if next > max_bytes {
            break;
        }
        end = next;
    }
    text[..end].to_string()
}

fn handle_unbound_or_refuse(
    vm: &mut Vm,
    reason: UnboundDelegateReason,
    property: &str,
) -> Result<Value, VmError> {
    if vm.parity == ParityMode::Off
        && let Some(svc) = vm.service::<UnboundDelegateNoOp>()
    {
        svc.try_borrow_mut()
            .map_err(|_| VmError::ServiceBorrowed(UNBOUND_DELEGATE_NOOP_KEY))?
            .record(reason, property);
        vm.log.push(format!("delegate {property} is not bound"));
        return Ok(Value::None);
    }
    Err(NotYet::not_ported(UNBOUND_LINKAGE_UNKNOWN, DELEGATE_GAPS_RECORD).into())
}

fn is_pending_kill(vm: &Vm, object: ObjRef) -> Result<bool, VmError> {
    let Ok(entry) = vm.space.heap.get(object) else {
        return Ok(true);
    };
    if entry.destroyed {
        return Ok(true);
    }
    let class = entry.class;
    let short = vm
        .space
        .classes
        .get_layout(class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, object) || vm.defs.is_failed(&vm.space, object) || short {
        return Err(NotYet::layer_absent(
            "delegate pending-kill check: bound object is not loaded (a load is a write)",
            "ow-defs",
            DELEGATE_GAPS_RECORD,
        )
        .into());
    }
    if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
        return Err(NotYet::not_read(
            "delegate pending-kill check: object class is not defined",
            DELEGATE_GAPS_RECORD,
        )
        .into());
    }
    for flag in ["bPendingDelete", "bDeleteMe"] {
        if let Some(p) = vm.space.prop(class, flag) {
            if vm.defs.is_skipped_or_inherited(&vm.space, object, p) {
                return Err(NotYet::not_read(
                    format!("delegate pending-kill check: skipped property {flag}"),
                    DELEGATE_GAPS_RECORD,
                )
                .into());
            }
            if matches!(vm.space.read(object, PropAddr::scalar(p)), Ok(Value::Bool(true))) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A delegate bound to an object and a function name (the C++ `o && !s.empty()`).
fn bound(vm: &Vm, v: &Value) -> Option<(ObjRef, String)> {
    match v {
        Value::Delegate(Some(DelegateValue {
            object: Some(object),
            function,
        })) => {
            let name = vm.space.names.text(*function).into_owned();
            (!name.is_empty()).then_some((*object, name))
        }
        _ => None,
    }
}

/// The delegate property `name` of the context object (the C++ `rt.property(*ctx, name)`), None without one.
///
/// In `ParityMode::Off` (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §6.2), reads are strictly resident-only
/// (never triggering a definition load before unknown-linkage refusal); `ParityMode::Reference` keeps the existing
/// [`loaded_for_read`] path unchanged.
fn property_delegate(vm: &mut Vm, f: &Frame, ctx: Ctx, name: &str) -> Result<Value, VmError> {
    let Some(object) = ctx else {
        return Ok(Value::None);
    };
    if vm.parity == ParityMode::Off {
        let entry = vm.space.heap.get(object)?;
        let class = entry.class;
        let short = vm
            .space
            .classes
            .get_layout(class)
            .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
        if vm.defs.is_unloaded(&vm.space, object) || vm.defs.is_failed(&vm.space, object) || short {
            return Err(NotYet::layer_absent(
                format!("delegate property {name}: receiver object is not loaded (a load is a write)"),
                "ow-defs",
                DELEGATE_GAPS_RECORD,
            )
            .into());
        }
        if vm.space.classes.get_layout(class).is_some_and(|l| !l.is_defined()) {
            return Err(NotYet::not_read(
                format!("delegate property {name}: class is not defined"),
                DELEGATE_GAPS_RECORD,
            )
            .into());
        }
        let Some(prop) = vm
            .space
            .names
            .find(name)
            .and_then(|n| vm.space.classes.prop(class, n))
        else {
            return Ok(Value::None);
        };
        if vm.defs.is_skipped_or_inherited(&vm.space, object, prop) {
            return Err(NotYet::not_read(
                format!("delegate property {name}: skipped property"),
                DELEGATE_GAPS_RECORD,
            )
            .into());
        }
        let Some(decl) = vm.space.classes.decl(prop) else {
            return Err(script_error(f.path(), format!("delegate property {name} is undeclared")));
        };
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Delegate) {
            return Err(script_error(
                f.path(),
                format!("delegate property {name} is not declared as a scalar delegate"),
            ));
        }
        return Ok(vm.space.read(object, PropAddr::scalar(prop))?.clone());
    }
    if !loaded_for_read(vm, object, f.path())? {
        return Ok(Value::None);
    }
    let class = vm.space.heap.get(object)?.class;
    let Some(prop) = vm
        .space
        .names
        .find(name)
        .and_then(|n| vm.space.classes.prop(class, n))
    else {
        return Ok(Value::None);
    };
    Ok(vm.space.read(object, PropAddr::scalar(prop))?.clone())
}

/// A delegate held in a local variable (`NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md` §6.2, UNVERIFIED in game):
/// `ParityMode::Reference` keeps the C++ reading (never reads locals); `ParityMode::Off` reads the local slot and
/// dispatches identically to an instance delegate property.
fn local_delegate(vm: &mut Vm, f: &Frame, name: &str) -> Result<Value, VmError> {
    if vm.parity == ParityMode::Reference {
        return Ok(Value::None);
    }
    let wanted = vm.space.names.find(name);
    let entry = f
        .code
        .locals
        .iter()
        .position(|l| Some(l.decl.name) == wanted);
    let value = match entry {
        Some(idx) => {
            let decl = &f.code.locals[idx].decl;
            if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Delegate) {
                return Err(script_error(
                    f.path(),
                    format!("local delegate {name} is not declared as a scalar delegate"),
                ));
            }
            read(vm, &local_place_of(f, idx))?
        }
        None => Value::None,
    };
    Ok(value)
}

/// Delegate calls, values and comparisons, and the interface query (`QueryInterface`, the casts, `InterfaceContext`,
/// the iterators' InterfaceClass filter) with `tests/vm_test.py`'s interface-table cases, on the shared fixture of
/// `aggregate.rs`.
#[cfg(test)]
mod tests {
    use ow_core::ParityMode;
    use ow_object::value::{DelegateValue, Value};
    use ow_package::testkit::reflect::{ClassBodySpec, class_body};
    use ow_package::testkit::script::{CPF_OPT, CPF_OUT, FunctionSpec, Param, ScriptToy};
    use ow_package::testkit::{Export, ints};

    use crate::interp::aggregate::tests::{OPERATOR, Run, SCRIPT, Toy, class_param, let_, returns};

    const CPF_PARM: u64 = 0x80;
    const FUNC_DELEGATE: u32 = 0x100000;

    /// Foo with a delegate property `__OnHit__Delegate`, its declaration `OnHit()` (returns Self, the default
    /// body), `Target()` (returns Self) and the functions that bind, call and compare the delegate.
    fn delegates() -> Toy {
        let mut toy = Toy::new();
        let (foo, object) = (toy.foo, toy.object);
        let property = toy.t.prop("Delegate", foo, "__OnHit__Delegate", 0, 0);
        let on_hit = toy
            .function(
                foo,
                "OnHit",
                SCRIPT | FUNC_DELEGATE,
                &[],
                Some(("Object", object)),
                &[],
                |_, a| {
                    returns(a, |a| {
                        a.self_();
                    })
                },
            )
            .function;
        toy.function(
            foo,
            "Target",
            0x2 | 0x20000,
            &[],
            Some(("Object", object)),
            &[],
            |_, a| {
                returns(a, |a| {
                    a.self_();
                })
            },
        );
        let names = |toy: &mut Toy, n: &str| toy.t.p.fname(n, 0);
        let (prop_name, target, missing) = (
            names(&mut toy, "__OnHit__Delegate"),
            names(&mut toy, "Target"),
            names(&mut toy, "Missing"),
        );
        // CallHit() = OnHit() through the property (DelegateFunction: not local, the declaration, the property).
        toy.script("CallHit", &[], Some(("Object", object)), |_, a| {
            returns(a, |a| {
                a.raw(&[0x42, 0])
                    .reference(on_hit)
                    .raw(&prop_name)
                    .raw(&[0x16]);
            })
        });
        let o = Param {
            type_ref: object,
            ..Param::new("Object", "O")
        };
        // Bind(O) = (__OnHit__Delegate = O.Target); BindMissing(O) names a function O does not have.
        for (name, function) in [("Bind", target), ("BindMissing", missing)] {
            toy.script(name, std::slice::from_ref(&o), None, |ids, a| {
                a.stmt().raw(&[0x44]).instance(property);
                a.context(
                    |a| {
                        a.local(ids.get("O"));
                    },
                    |a| {
                        a.raw(&[0x4B]).raw(&function);
                    },
                );
                a.end();
            });
        }
        toy.script("Unbind", &[], None, |_, a| {
            a.stmt().raw(&[0x44]).instance(property).raw(&[0x3F]);
            a.end();
        });
        // IsTarget(O) = (__OnHit__Delegate == O.Target), and the three other comparisons.
        for (name, op) in [
            ("IsTarget", 0x3Bu8),
            ("IsNotTarget", 0x3C),
            ("IsTargetFunc", 0x3D),
            ("IsNotTargetFunc", 0x3E),
        ] {
            toy.script(
                name,
                std::slice::from_ref(&o),
                Some(("Bool", 0)),
                |ids, a| {
                    returns(a, |a| {
                        a.raw(&[op]).instance(property);
                        a.context(
                            |a| {
                                a.local(ids.get("O"));
                            },
                            |a| {
                                a.raw(&[0x43]).raw(&target).reference(0);
                            },
                        );
                        a.raw(&[0x16]);
                    })
                },
            );
        }
        toy.script("IsEmpty", &[], Some(("Bool", 0)), |_, a| {
            returns(a, |a| {
                a.raw(&[0x3B]).instance(property).raw(&[0x3F, 0x16]);
            })
        });
        // CallLocal(D) = D() for a delegate parameter (DelegateFunction with the local byte set).
        let d_name = names(&mut toy, "D");
        toy.script(
            "CallLocal",
            &[Param::new("Delegate", "D")],
            Some(("Object", object)),
            |_, a| {
                returns(a, |a| {
                    a.raw(&[0x42, 1])
                        .reference(on_hit)
                        .raw(&d_name)
                        .raw(&[0x16]);
                })
            },
        );
        toy
    }

    fn obj(o: ow_object::ids::ObjRef) -> Value {
        Value::Object(Some(o))
    }

    #[test]
    fn a_delegate_calls_the_bound_function_on_its_object_or_else_its_declaration() {
        use crate::error::VmError;

        let mut toy = delegates();
        let bytes = toy.t.build();
        for mode in [ParityMode::Off, ParityMode::Reference] {
            let mut r = crate::interp::aggregate::tests::run_on(&bytes, mode);
            let (a, b) = (r.object("Core.Foo"), r.object("Core.Foo"));
            // Unbound: Reference calls the declaration's default body; Off refuses NotPorted until source-delegate
            // linkage metadata is tracked (NATIVE_GAMEPLAY_BALANCE_SKILLS_AND_VM_GAPS.md §6.2).
            match mode {
                ParityMode::Reference => assert_eq!(r.on(a, "Core.Foo.CallHit", vec![]), obj(a)),
                ParityMode::Off => {
                    let writes_before = r.vm.space.heap.committed_writes();
                    let err = r.call("Core.Foo.CallHit", Some(a), vec![]).unwrap_err();
                    assert!(
                        matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
                        "expected NotPorted on unbound delegate in Off, got {err:?}"
                    );
                    assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
                }
            }
            // Bound to b.Target: Target runs on b.
            r.on(a, "Core.Foo.Bind", vec![obj(b)]);
            assert_eq!(r.on(a, "Core.Foo.CallHit", vec![]), obj(b));
            assert_eq!(
                r.on(a, "Core.Foo.IsTarget", vec![obj(b)]),
                Value::Bool(true)
            );
            assert_eq!(
                r.on(a, "Core.Foo.IsTarget", vec![obj(a)]),
                Value::Bool(false)
            );
            assert_eq!(
                r.on(a, "Core.Foo.IsNotTarget", vec![obj(b)]),
                Value::Bool(false)
            );
            assert_eq!(
                r.on(a, "Core.Foo.IsTargetFunc", vec![obj(b)]),
                Value::Bool(true)
            );
            assert_eq!(
                r.on(a, "Core.Foo.IsNotTargetFunc", vec![obj(a)]),
                Value::Bool(true)
            );
            assert_eq!(r.on(a, "Core.Foo.IsEmpty", vec![]), Value::Bool(false));
            // A function the bound object does not have: logged, None.
            r.on(a, "Core.Foo.BindMissing", vec![obj(b)]);
            assert_eq!(r.on(a, "Core.Foo.CallHit", vec![]), Value::None);
            assert!(
                r.vm.log
                    .iter()
                    .any(|l| l == "delegate __OnHit__Delegate is not bound"),
                "{:?}",
                r.vm.log
            );
            // EmptyDelegate unbinds it.
            r.on(a, "Core.Foo.Unbind", vec![]);
            assert_eq!(r.on(a, "Core.Foo.IsEmpty", vec![]), Value::Bool(true));
            match mode {
                ParityMode::Reference => assert_eq!(r.on(a, "Core.Foo.CallHit", vec![]), obj(a)),
                ParityMode::Off => {
                    let err = r.call("Core.Foo.CallHit", Some(a), vec![]).unwrap_err();
                    assert!(
                        matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
                        "expected NotPorted after Unbind in Off, got {err:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_delegate_held_in_a_local_dispatches_in_off_and_follows_the_cxx_under_reference() {
        use crate::error::VmError;

        let mut toy = delegates();
        let bytes = toy.t.build();
        for mode in [ParityMode::Off, ParityMode::Reference] {
            let mut r = crate::interp::aggregate::tests::run_on(&bytes, mode);
            let (a, b) = (r.object("Core.Foo"), r.object("Core.Foo"));
            let target = r.vm.space.names.intern("Target");
            let bound = Value::Delegate(Some(DelegateValue {
                object: Some(b),
                function: target,
            }));
            // Unbound (not supplied): Reference calls the declaration; Off refuses NotPorted (unknown linkage).
            match mode {
                ParityMode::Reference => assert_eq!(r.on(a, "Core.Foo.CallLocal", vec![]), obj(a)),
                ParityMode::Off => {
                    let err = r.call("Core.Foo.CallLocal", Some(a), vec![]).unwrap_err();
                    assert!(
                        matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
                        "expected NotPorted on unbound local delegate in Off, got {err:?}"
                    );
                }
            }
            let called = r.call("Core.Foo.CallLocal", Some(a), vec![bound]).unwrap();
            match mode {
                // Reference keeps the C++ behavior (never reads the local -> declaration on a).
                ParityMode::Reference => assert_eq!(called.ret, obj(a)),
                // Off dispatches the bound local delegate identically to an instance delegate (b.Target -> b).
                ParityMode::Off => assert_eq!(called.ret, obj(b)),
            }
        }
    }

    #[test]
    fn off_delegate_unbound_object_calls_function_on_this_and_pending_kill_refuses_not_ported() {
        use crate::error::VmError;

        let mut toy = delegates();
        let foo = toy.foo;
        toy.t.prop("Bool", foo, "bPendingDelete", 0, 0);
        let bytes = toy.t.build();
        let mut r = crate::interp::aggregate::tests::run_on(&bytes, ParityMode::Off);
        let (a, b) = (r.object("Core.Foo"), r.object("Core.Foo"));
        let target = r.vm.space.names.intern("Target");
        let p_pending = r.vm.space.prop(r.vm.space.heap.get(b).unwrap().class, "bPendingDelete").unwrap();
        let p_del = r.vm.space.prop(r.vm.space.heap.get(a).unwrap().class, "__OnHit__Delegate").unwrap();

        // 1. Instance delegate bound to pending-kill object: clearing would produce an unbound delegate whose
        //    source-delegate linkage is unknown, so Off refuses write-free with NotPorted without mutating the slot.
        r.on(a, "Core.Foo.Bind", vec![obj(b)]);
        let bound_before = r
            .vm
            .space
            .read(a, ow_object::ids::PropAddr::scalar(p_del))
            .unwrap()
            .clone();
        r.vm.space.write(b, ow_object::ids::PropAddr::scalar(p_pending), Value::Bool(true)).unwrap();
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallHit", Some(a), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN && !ow_core::notyet::is_partial_writes(&n.to_string())),
            "pending-kill bound delegate must refuse write-free with NotPorted, got {err:?}"
        );
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);
        assert_eq!(
            r.vm.space.read(a, ow_object::ids::PropAddr::scalar(p_del)).unwrap(),
            &bound_before,
            "pending-kill delegate property must stay untouched on write-free NotPorted refusal"
        );

        // 2. Local delegate with Object == None and non-empty FunctionName ("Target"): calls Target on `a` (ctx).
        let self_fn = Value::Delegate(Some(DelegateValue {
            object: None,
            function: target,
        }));
        assert_eq!(r.on(a, "Core.Foo.CallLocal", vec![self_fn]), obj(a));
    }

    #[test]
    fn off_delegate_refuses_unbound_and_pending_kill_before_evaluating_args_and_rejects_bad_property() {
        use std::cell::Cell;
        use std::rc::Rc;
        use crate::error::VmError;

        let mut toy = Toy::new();
        let (foo, object) = (toy.foo, toy.object);
        toy.t.prop("Bool", foo, "bPendingDelete", 0, 0);
        let property = toy.t.prop("Delegate", foo, "__OnBoom__Delegate", 0, 0);
        const FUNC_NATIVE: u32 = 0x400;
        let on_boom = toy
            .function(
                foo,
                "OnBoom",
                FUNC_NATIVE | FUNC_DELEGATE,
                &[Param::new("Int", "X")],
                Some(("Object", object)),
                &[],
                |_, _| {},
            )
            .function;
        let inc_arg = toy
            .function(
                foo,
                "IncArg",
                FUNC_NATIVE,
                &[],
                Some(("Int", 0)),
                &[],
                |_, _| {},
            )
            .function;
        toy.function(
            foo,
            "Target",
            0x2 | 0x20000,
            &[Param::new("Int", "X")],
            Some(("Object", object)),
            &[],
            |_, a| {
                returns(a, |a| {
                    a.self_();
                })
            },
        );
        let prop_name = toy.t.p.fname("__OnBoom__Delegate", 0);
        let local_name = toy.t.p.fname("D", 0);
        let target_name = toy.t.p.fname("Target", 0);
        let o_param = Param {
            type_ref: object,
            ..Param::new("Object", "O")
        };
        toy.script("BindBoom", std::slice::from_ref(&o_param), None, |ids, a| {
            a.stmt().raw(&[0x44]).instance(property);
            a.context(
                |a| {
                    a.local(ids.get("O"));
                },
                |a| {
                    a.raw(&[0x4B]).raw(&target_name);
                },
            );
            a.end();
        });
        // CallBoomArg() = __OnBoom__Delegate(IncArg())
        toy.script("CallBoomArg", &[], Some(("Object", object)), |_, a| {
            returns(a, |a| {
                a.raw(&[0x42, 0])
                    .reference(on_boom)
                    .raw(&prop_name);
                a.final_function(inc_arg, |_| {});
                a.raw(&[0x16]);
            })
        });
        // CallLocalArg(D) = D(IncArg())
        toy.script(
            "CallLocalArg",
            &[Param::new("Delegate", "D")],
            Some(("Object", object)),
            |_, a| {
                returns(a, |a| {
                    a.raw(&[0x42, 1])
                        .reference(on_boom)
                        .raw(&local_name);
                    a.final_function(inc_arg, |_| {});
                    a.raw(&[0x16]);
                })
            },
        );

        // Non-delegate property (`BadInt`) and static-array delegate property (`array_dim == 2`) named in
        // EX_DelegateFunction must fail cleanly with VmError::Script before any write or argument evaluation.
        toy.t.prop("Int", foo, "BadInt", 0, 0);
        let bad_int_name = toy.t.p.fname("BadInt", 0);
        toy.script("CallBadInt", &[], Some(("Object", object)), |_, a| {
            returns(a, |a| {
                a.raw(&[0x42, 0])
                    .reference(on_boom)
                    .raw(&bad_int_name);
                a.final_function(inc_arg, |_| {});
                a.raw(&[0x16]);
            })
        });

        let bytes = toy.t.build();
        let mut r = crate::interp::aggregate::tests::run_on(&bytes, ParityMode::Off);
        let arg_calls = Rc::new(Cell::new(0u32));
        let arg_calls_cb = Rc::clone(&arg_calls);
        let inc_arg_id = r.vm.find_function("Core.Foo.IncArg").unwrap();
        r.vm.register_native_for(
            inc_arg_id,
            Rc::new(move |_| {
                let n = arg_calls_cb.get() + 1;
                arg_calls_cb.set(n);
                Ok(Value::Int(n as i32))
            }),
        )
        .unwrap();
        let (a, b) = (r.object("Core.Foo"), r.object("Core.Foo"));
        let foo_cls = r.vm.space.heap.get(a).unwrap().class;
        let p_pending = r.vm.space.prop(foo_cls, "bPendingDelete").unwrap();
        let target = r.vm.space.names.intern("Target");

        // 1. Unbound instance delegate: refuses NotPorted BEFORE evaluating IncArg() (0 arg calls, 0 writes, 0 logs).
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallBoomArg", Some(a), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
            "unbound instance delegate must refuse NotPorted, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 0, "unbound delegate refusal must not evaluate arguments");
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);

        // 2. Unbound local delegate: refuses NotPorted BEFORE evaluating IncArg().
        let err = r.call("Core.Foo.CallLocalArg", Some(a), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
            "unbound local delegate must refuse NotPorted, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 0, "unbound local delegate refusal must not evaluate arguments");

        // 3. Pending-kill bound instance and local delegates: refuse NotPorted BEFORE evaluating IncArg() or mutating slots.
        r.on(a, "Core.Foo.BindBoom", vec![obj(b)]);
        r.vm.space
            .write(b, ow_object::ids::PropAddr::scalar(p_pending), Value::Bool(true))
            .unwrap();
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallBoomArg", Some(a), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN && !ow_core::notyet::is_partial_writes(&n.to_string())),
            "pending-kill instance delegate must refuse write-free with NotPorted, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 0, "pending-kill refusal must not evaluate arguments");
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);

        let dead_local = Value::Delegate(Some(DelegateValue {
            object: Some(b),
            function: target,
        }));
        let err = r.call("Core.Foo.CallLocalArg", Some(a), vec![dead_local]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
            "pending-kill local delegate must refuse NotPorted, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 0, "pending-kill local refusal must not evaluate arguments");

        // 3b. Heap-destroyed bound target (without reflected bPendingDelete/bDeleteMe flags): treated as
        //     pending-kill and refuses NotPorted BEFORE evaluating IncArg() or mutating slots.
        let destroyed_b = r.object("Core.Foo");
        r.on(a, "Core.Foo.BindBoom", vec![obj(destroyed_b)]);
        r.vm.space.heap.destroy(destroyed_b).unwrap();
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallBoomArg", Some(a), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN && !ow_core::notyet::is_partial_writes(&n.to_string())),
            "heap-destroyed instance delegate target must refuse write-free with NotPorted, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 0, "heap-destroyed refusal must not evaluate arguments");
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);

        let destroyed_local = Value::Delegate(Some(DelegateValue {
            object: Some(destroyed_b),
            function: target,
        }));
        let err = r.call("Core.Foo.CallLocalArg", Some(a), vec![destroyed_local]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotPorted && n.what == super::UNBOUND_LINKAGE_UNKNOWN),
            "heap-destroyed local delegate target must refuse NotPorted, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 0, "heap-destroyed local refusal must not evaluate arguments");

        // 3c. Unloaded instance-delegate receiver in Off: refuses LayerAbsent("ow-defs") with 0 loads, 0 writes, 0 arg calls.
        let unloaded = r
            .vm
            .space
            .alloc_stand_in(
                foo_cls,
                "UnloadedHost",
                ow_object::heap::Origin::Default { class: foo_cls },
            )
            .unwrap();
        let loads_before = r.vm.defs.load_transitions();
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallBoomArg", Some(unloaded), vec![]).unwrap_err();
        assert!(
            matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::LayerAbsent("ow-defs") && !ow_core::notyet::is_partial_writes(&n.to_string())),
            "unloaded instance delegate receiver must refuse LayerAbsent(\"ow-defs\"), got {err:?}"
        );
        assert_eq!(r.vm.defs.load_transitions(), loads_before, "unloaded receiver must trigger 0 loads");
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);
        assert_eq!(arg_calls.get(), 0, "unloaded receiver refusal must not evaluate arguments");

        // 4. Live bound delegate evaluates IncArg() once and dispatches Target on live_b.
        let live_b = r.object("Core.Foo");
        r.on(a, "Core.Foo.BindBoom", vec![obj(live_b)]);
        assert_eq!(r.on(a, "Core.Foo.CallBoomArg", vec![]), obj(live_b));
        assert_eq!(arg_calls.get(), 1, "live bound delegate must evaluate its argument once");

        // 5. Non-delegate property fails with VmError::Script before evaluating IncArg() or writing/logging.
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallBadInt", Some(a), vec![]).unwrap_err();
        assert!(
            matches!(err, VmError::Script { .. }),
            "non-delegate property must fail with VmError::Script, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 1);
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);

        // 6. Static-array delegate property (array_dim == 2) fails with VmError::Script before evaluating IncArg().
        let arr_prop = ow_object::layout::PropertyDecl::new(
            r.vm.space.names.intern("BadInt"),
            ow_object::layout::PropKind::Delegate,
        )
        .with_array_dim(2);
        let arr_cls = r
            .vm
            .space
            .classes
            .define("Core.FooArrDel", Some(foo_cls), vec![arr_prop])
            .unwrap();
        let c = r
            .vm
            .space
            .alloc(arr_cls, "ArrHost", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let writes_before = r.vm.space.heap.committed_writes();
        let logs_before = r.vm.log.len();
        let err = r.call("Core.Foo.CallBadInt", Some(c), vec![]).unwrap_err();
        assert!(
            matches!(err, VmError::Script { .. }),
            "non-scalar delegate property must fail with VmError::Script, got {err:?}"
        );
        assert_eq!(arg_calls.get(), 1);
        assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        assert_eq!(r.vm.log.len(), logs_before);
    }

    #[test]
    fn off_delegate_refuses_direct_and_inherited_skipped_props_and_tracks_cold_code_loads() {
        use std::rc::Rc;
        use ow_core::ObjectPath;
        use crate::error::VmError;

        let mut toy = Toy::new();
        let (object, foo) = (toy.object, toy.foo);
        toy.t.prop("Bool", foo, "bPendingDelete", 0, 0);
        let property = toy.t.prop("Delegate", foo, "__OnBoom__Delegate", 0, 0);
        let on_boom = toy
            .function(
                foo,
                "OnBoom",
                0x2 | 0x400 | 0x20000,
                &[],
                Some(("Object", object)),
                &[],
                |_, _| {},
            )
            .function;
        toy.function(
            foo,
            "Target",
            0x2 | 0x20000,
            &[],
            Some(("Object", object)),
            &[],
            |_, a| {
                returns(a, |a| {
                    a.self_();
                })
            },
        );
        // Cold subclass whose script `Target` calls `OnBoom` (which returns NotYet in step 2).
        let cold_sub = toy.t.class("ColdSub", foo);
        toy.function(
            cold_sub,
            "Target",
            0x2 | 0x20000,
            &[],
            Some(("Object", object)),
            &[],
            |_, a| {
                returns(a, |a| {
                    a.final_function(on_boom, |_| {});
                })
            },
        );
        let prop_name = toy.t.p.fname("__OnBoom__Delegate", 0);
        let target_name = toy.t.p.fname("Target", 0);
        let o_param = Param {
            type_ref: object,
            ..Param::new("Object", "O")
        };
        toy.script("BindBoom", std::slice::from_ref(&o_param), None, |ids, a| {
            a.stmt().raw(&[0x44]).instance(property);
            a.context(
                |a| {
                    a.local(ids.get("O"));
                },
                |a| {
                    a.raw(&[0x4B]).raw(&target_name);
                },
            );
            a.end();
        });
        toy.script("CallBoom", &[], Some(("Object", object)), |_, a| {
            returns(a, |a| {
                a.raw(&[0x42, 0])
                    .reference(on_boom)
                    .raw(&prop_name)
                    .raw(&[0x16]);
            })
        });

        // Direct and inherited exports with skipped `__OnBoom__Delegate` and `bPendingDelete` tags.
        let mut skipped_body = 0i32.to_le_bytes().to_vec();
        skipped_body.extend(toy.t.p.int_tag("__OnBoom__Delegate", 1));
        skipped_body.extend(toy.t.p.int_tag("bPendingDelete", 1));
        skipped_body.extend_from_slice(&toy.t.none);
        let direct_idx = toy.t.p.add_export_with(Export::new(foo, "SkippedFoo", skipped_body));

        let mut child_body = 0i32.to_le_bytes().to_vec();
        child_body.extend_from_slice(&toy.t.none);
        let mut child_exp = Export::new(foo, "ChildSkippedFoo", child_body);
        child_exp.archetype = direct_idx;
        toy.t.p.add_export_with(child_exp);

        let bytes = toy.t.build();

        // 1. Off mode: direct & inherited skipped delegate property and bPendingDelete refuse with NotRead write-free.
        let mut r = crate::interp::aggregate::tests::run_on(&bytes, ParityMode::Off);
        let on_boom_id = r.vm.find_function("Core.Foo.OnBoom").unwrap();
        r.vm.register_native_for(
            on_boom_id,
            Rc::new(|_| Err(ow_core::NotYet::layer_absent("cold delegate body", "test", "test").into())),
        )
        .unwrap();
        let direct = r
            .vm
            .defs
            .find(&mut r.vm.space, &ObjectPath::parse("Core.SkippedFoo").unwrap())
            .unwrap()
            .unwrap();
        let child = r
            .vm
            .defs
            .find(&mut r.vm.space, &ObjectPath::parse("Core.ChildSkippedFoo").unwrap())
            .unwrap()
            .unwrap();
        let clean = r.object("Core.Foo");

        for host in [direct, child] {
            let writes_before = r.vm.space.heap.committed_writes();
            let err = r.call("Core.Foo.CallBoom", Some(host), vec![]).unwrap_err();
            assert!(
                matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotRead),
                "expected NotRead on skipped delegate prop, got {err:?}"
            );
            assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        }
        for target in [direct, child] {
            r.on(clean, "Core.Foo.BindBoom", vec![obj(target)]);
            let writes_before = r.vm.space.heap.committed_writes();
            let err = r.call("Core.Foo.CallBoom", Some(clean), vec![]).unwrap_err();
            assert!(
                matches!(&err, VmError::NotYet(n) if n.missing == ow_core::notyet::Missing::NotRead),
                "expected NotRead on skipped bPendingDelete, got {err:?}"
            );
            assert_eq!(r.vm.space.heap.committed_writes(), writes_before);
        }

        // 2. Off mode: cold `find_method` loading class code before unbound native `NotYet` marks `after_partial_writes`.
        let cold_cls = {
            let (code, store) = r.vm.defs.code_mut();
            let key = code.find_class(store, "Core.ColdSub").unwrap();
            code.define_layout(store, &mut r.vm.space.names, &mut r.vm.space.classes, key)
                .unwrap()
        };
        assert!(!r.vm.class_code_loaded(cold_cls), "ColdSub must start cold");
        let cold_obj = r
            .vm
            .space
            .alloc(cold_cls, "ColdInstance", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        r.on(clean, "Core.Foo.BindBoom", vec![obj(cold_obj)]);
        let loads_before = r.vm.class_code_loads();
        let err = r.call("Core.Foo.CallBoom", Some(clean), vec![]).unwrap_err();
        assert!(
            r.vm.class_code_loads() > loads_before,
            "cold delegate target must have loaded ColdSub class code"
        );
        match err {
            VmError::NotYet(n) => {
                assert!(
                    ow_core::notyet::is_partial_writes(&n.to_string()),
                    "NotYet after cold class code load must carry after_partial_writes: {n}"
                );
            }
            other => panic!("expected VmError::NotYet, got {other:?}"),
        }

        // 3. Reference mode stays untouched on the same skipped-property objects.
        let mut r_ref = crate::interp::aggregate::tests::run_on(&bytes, ParityMode::Reference);
        let on_boom_ref = r_ref.vm.find_function("Core.Foo.OnBoom").unwrap();
        r_ref
            .vm
            .register_native_for(on_boom_ref, Rc::new(|_| Ok(Value::Object(None))))
            .unwrap();
        let direct_ref = r_ref
            .vm
            .defs
            .find(&mut r_ref.vm.space, &ObjectPath::parse("Core.SkippedFoo").unwrap())
            .unwrap()
            .unwrap();
        let child_ref = r_ref
            .vm
            .defs
            .find(&mut r_ref.vm.space, &ObjectPath::parse("Core.ChildSkippedFoo").unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            r_ref.on(direct_ref, "Core.Foo.CallBoom", vec![]),
            Value::Object(None)
        );
        assert_eq!(
            r_ref.on(child_ref, "Core.Foo.CallBoom", vec![]),
            Value::Object(None)
        );
    }

    // ---- interfaces

    /// A class export with a decodable body (class reference 0, as in the installed packages) and its default
    /// object, as `vm_test.py`'s `make_class` writes them (no `VfTable_` property: the query does not read it).
    fn real_class(
        t: &mut ScriptToy,
        name: &str,
        super_ref: i32,
        within: i32,
        flags: u32,
        table: &[i32],
    ) -> i32 {
        let at = t.p.next_export();
        let spec = ClassBodySpec {
            flags,
            interfaces: table.iter().map(|&c| (c, 0)).collect(),
            ..ClassBodySpec::new(super_ref, within, at + 1)
        };
        let body = class_body(&mut t.p, &spec);
        let mut export = Export::new(0, name, body);
        export.super_ = super_ref;
        assert_eq!(t.p.add_export_with(export), at);
        let mut default = ints(&[0]);
        default.extend_from_slice(&t.none);
        let mut export = Export::new(at, &format!("Default__{name}"), default);
        export.outer = 0;
        t.p.add_export_with(export);
        at
    }

    const INTERFACE: u32 = 2 | 0x4000;

    /// vm_test.py's interface-table fixture (all names invented): IThing and IThingChild declare no function, Impl
    /// names IThing, Derived inherits it, ChildImpl names the derived interface only, Plain names nothing; and two
    /// actors for the iterators' filter.
    fn interfaces() -> Toy {
        let mut t = ScriptToy::with_imports(&[
            "Class",
            "Function",
            "State",
            "ScriptStruct",
            "IntProperty",
            "ObjectProperty",
            "ClassProperty",
            "DelegateProperty",
        ]);
        let object = real_class(&mut t, "Object", 0, 1, 2, &[]);
        let thing = real_class(&mut t, "IThing", object, object, INTERFACE, &[]);
        let thing_child = real_class(&mut t, "IThingChild", thing, object, INTERFACE, &[]);
        let impl_ = real_class(&mut t, "Impl", object, object, 2, &[thing]);
        real_class(&mut t, "Derived", impl_, object, 2, &[]);
        real_class(&mut t, "ChildImpl", object, object, 2, &[thing_child]);
        real_class(&mut t, "Plain", object, object, 2, &[]);
        let actor = real_class(&mut t, "Actor", object, object, 2, &[]);
        real_class(&mut t, "ImplActor", actor, object, 2, &[thing]);
        real_class(&mut t, "PlainActor", actor, object, 2, &[]);
        let foo = real_class(&mut t, "Foo", object, object, 2, &[]);
        let mut add = FunctionSpec::new(OPERATOR, "+");
        add.native = 146;
        let operands = [Param::new("Int", "P0"), Param::new("Int", "P1")];
        t.function(
            object,
            "Add_IntInt",
            &operands,
            Some(("Int", 0)),
            &[],
            &add,
            |_| None,
        );
        let mut toy = Toy { t, object, foo };
        let query = toy.native(
            object,
            "QueryInterface",
            &[Param::new("Class", "InterfaceClass")],
            Some(("Object", object)),
            0,
        );
        class_param(&mut toy, query.get("InterfaceClass"), CPF_PARM, object);
        let all = toy.native(
            actor,
            "AllActors",
            &[
                Param::new("Class", "BaseClass"),
                Param {
                    flags: CPF_OUT,
                    type_ref: actor,
                    ..Param::new("Object", "Actor")
                },
                Param {
                    flags: CPF_OPT,
                    ..Param::new("Class", "InterfaceClass")
                },
            ],
            None,
            304,
        );
        class_param(&mut toy, all.get("BaseClass"), CPF_PARM, object);
        class_param(
            &mut toy,
            all.get("InterfaceClass"),
            CPF_PARM | CPF_OPT,
            object,
        );
        // AskThing() = QueryInterface(IThing), AskChild() = QueryInterface(IThingChild), on Object.
        for (name, iface) in [("AskThing", thing), ("AskChild", thing_child)] {
            toy.function(
                object,
                name,
                SCRIPT,
                &[],
                Some(("Object", object)),
                &[],
                |_, a| {
                    returns(a, |a| {
                        a.final_function(query.function, |a| {
                            a.raw(&[0x20]).reference(iface);
                        });
                    })
                },
            );
        }
        let o = Param {
            type_ref: object,
            ..Param::new("Object", "O")
        };
        // The casts to IThing, an object-to-interface primitive cast and an InterfaceContext, on Foo.
        for (name, op) in [("CastDynamic", 0x2Eu8), ("CastInterface", 0x52)] {
            toy.script(
                name,
                std::slice::from_ref(&o),
                Some(("Object", object)),
                |ids, a| {
                    returns(a, |a| {
                        a.raw(&[op]).reference(thing).local(ids.get("O"));
                    })
                },
            );
        }
        toy.script(
            "View",
            std::slice::from_ref(&o),
            Some(("Object", object)),
            |ids, a| {
                returns(a, |a| {
                    a.raw(&[0x51, 0x38, 0x46]).local(ids.get("O"));
                })
            },
        );
        // CountThings(C) = foreach AllActors(C, A, IThing) N++; return N.
        let params = [
            Param::new("Class", "C"),
            Param {
                type_ref: actor,
                ..Param::new("Object", "A")
            },
            Param::new("Int", "N"),
        ];
        let ids = toy.script("CountThings", &params, Some(("Int", 0)), |ids, a| {
            let (c, item, n) = (ids.get("C"), ids.get("A"), ids.get("N"));
            a.stmt()
                .raw(&[0x2F, 0x61, 0x30])
                .local(c)
                .local(item)
                .raw(&[0x20])
                .reference(thing)
                .raw(&[0x16]);
            let at = a.bytes.len();
            a.w(0);
            let_(
                a,
                |a| {
                    a.local(n);
                },
                |a| {
                    a.native(146, |a| {
                        a.local(n).int_const(1);
                    });
                },
            );
            a.stmt().raw(&[0x31]);
            let end = u16::try_from(a.here()).unwrap();
            a.stmt().raw(&[0x30]);
            a.bytes[at..at + 2].copy_from_slice(&end.to_le_bytes());
            returns(a, |a| {
                a.local(n);
            });
        });
        class_param(&mut toy, ids.get("C"), CPF_PARM, object);
        toy
    }

    /// Lane FIX-FLAG-PROVIDER-ORDER, finding 2: `Vm::implements_read_only` reads only resolved entries. A cold
    /// interface-table target stays cold (no load, no write), and once the caching lookup has resolved it the answer
    /// is the same as `implements_checked`'s.
    #[test]
    fn implements_read_only_leaves_a_cold_target_cold() {
        let mut toy = interfaces();
        let mut r = toy.run(ParityMode::Off);
        let class = |r: &mut Run, p: &str| r.vm.find_class(p).unwrap();
        let (impl_, thing, plain) = (class(&mut r, "Core.Impl"), class(&mut r, "Core.IThing"), class(&mut r, "Core.Plain"));
        let counts = |vm: &crate::api::Vm| {
            let (writes, loads, draws) = (vm.space.heap.committed_writes(), vm.defs.load_transitions(), vm.rng.draws());
            (writes, loads, draws, vm.space.classes.len(), vm.space.names.len())
        };
        let before = counts(&r.vm);
        assert_eq!(r.vm.implements_read_only(impl_, thing).unwrap(), None, "cold: would need a load");
        assert_eq!(r.vm.implements_read_only(impl_, thing).unwrap(), None, "still cold");
        assert_eq!(counts(&r.vm), before, "nothing loaded or written");
        assert_eq!(r.vm.implements_read_only(plain, thing).unwrap(), Some(false));
        assert!(r.vm.implements_checked(impl_, thing).unwrap(), "the caching lookup resolves it");
        assert_eq!(r.vm.implements_read_only(impl_, thing).unwrap(), Some(true));
    }

    #[test]
    fn query_interface_reads_the_interface_tables_of_the_class_chain() {
        let mut toy = interfaces();
        let mut r = toy.run(ParityMode::Off);
        let ask = |r: &mut Run, function: &str, class: &str| {
            let o = r.object(&format!("Core.{class}"));
            let got = r.on(o, &format!("Core.Object.{function}"), vec![]);
            (got, o)
        };
        // Own table, a super class's table, a table naming a derived interface.
        for class in ["Impl", "Derived", "ChildImpl"] {
            let (got, o) = ask(&mut r, "AskThing", class);
            assert_eq!(got, obj(o), "{class}");
        }
        assert_eq!(ask(&mut r, "AskThing", "Plain").0, Value::Object(None));
        let (got, o) = ask(&mut r, "AskChild", "ChildImpl");
        assert_eq!(got, obj(o));
        // A base-interface implementer is not the derived one.
        for class in ["Impl", "Derived"] {
            assert_eq!(
                ask(&mut r, "AskChild", class).0,
                Value::Object(None),
                "{class}"
            );
        }
        // The interface class itself, and a child of it, is a yes by the class chain.
        let (got, o) = ask(&mut r, "AskThing", "IThingChild");
        assert_eq!(got, obj(o));
    }

    #[test]
    fn the_casts_and_the_interface_context_answer_through_the_interface_query() {
        let mut toy = interfaces();
        let mut r = toy.run(ParityMode::Off);
        let foo = r.object("Core.Foo");
        let (impl_, plain) = (r.object("Core.Impl"), r.object("Core.Plain"));
        for f in ["Core.Foo.CastDynamic", "Core.Foo.CastInterface"] {
            assert_eq!(r.on(foo, f, vec![obj(impl_)]), obj(impl_), "{f}");
            assert_eq!(r.on(foo, f, vec![obj(plain)]), Value::Object(None), "{f}");
            assert_eq!(
                r.on(foo, f, vec![Value::Object(None)]),
                Value::Object(None),
                "{f}"
            );
        }
        // InterfaceContext and the object-interface cast pass the reference through.
        assert_eq!(r.on(foo, "Core.Foo.View", vec![obj(plain)]), obj(plain));
    }

    #[test]
    fn the_iterators_interface_filter_keeps_the_implementers() {
        let mut toy = interfaces();
        let mut r = toy.run(ParityMode::Off);
        let foo = r.object("Core.Foo");
        r.object("Core.ImplActor");
        r.object("Core.PlainActor");
        r.object("Core.ImplActor");
        let actor = Value::Class(Some(r.vm.find_class("Core.Actor").unwrap()));
        assert_eq!(
            r.on(foo, "Core.Foo.CountThings", vec![actor]),
            Value::Int(2)
        );
    }
}
