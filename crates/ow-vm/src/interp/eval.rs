//! Owner: lane W3-INTERP. One bytecode frame: the port of `Interp::invoke` (the frame part), `run`, `eval`, `lval`,
//! `bindArguments`, `callFunction`, `callVirtual` and `callNative` of `src/interp.cpp`.
//!
//! **Steps.** One step per statement, one per expression evaluated, one per place taken (`lval`) and one per call,
//! exactly where the C++ `tick()`s, so `--run`'s step count is the C++ one.
//!
//! **Frames and places.** A frame's storage (its slots, the local-variable references no declaration has, the typed
//! temporaries) lives on the VM's frame stack (`CodeState::frames`), not on the Rust stack, so a [`Place`] can name a
//! slot of any active frame. Where the C++ holds a `Value*` into a slot, this keeps a place (a frame slot, a typed
//! temporary, an object's property element, or a temporary value) and reads or writes through it.
//!
//! **Out arguments alias the caller's storage live**, as the C++ `Slot::alias`: an out argument's place is taken
//! before the call and travels with the argument ([`Alias`] on `Arg`). A script callee reads and writes the caller's
//! storage through it, and a native reads it with `NativeCall::arg` and writes it with `NativeCall::set_out` (the only
//! way to write one), both at once, so `F(x, x)` with two out parameters sees one variable and `x += ++x` reads the
//! incremented `x`. An out argument whose expression is not a storage location (the C++ `scratch`) gets no alias: the
//! callee keeps its own copy.
//!
//! **Stale frames.** A frame slot is named by the frame's index and the serial number the VM gave the frame
//! ([`FrameRef`]). A place kept past its frame's return (an `Arg` copied by a native) is a typed stale-frame
//! `VmError::Script` on its next read or write, never a panic, and never a read of or a write into the frame that took
//! the index since.
//!
//! **Bounds** (Rust-only refusals, decision 2026-11-15-14): a frame holds at most [`MAX_FRAME_SLOTS`] value slots and
//! all active frames together at most [`MAX_LIVE_SLOTS`], checked before anything is allocated, and the storage is
//! reserved fallibly; expressions nest at most [`MAX_NESTING`] levels across all frames. Each is a typed
//! `VmError::Script`, never an abort.

use std::rc::Rc;

use ow_core::detmap::{FixedHashMap, FixedHashSet};
use ow_core::{NotYet, ParityMode};
use ow_object::heap::{HeapError, Step};
use ow_object::ids::{ClassId, FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::{Value, same_value};
use ow_script::decode::{Code, Expr};
use ow_script::ops::op;

use super::load::{
    class_at, class_default, code_of, decl_at, ensure_class_code, function_at,
    instantiate_from_defaults, loaded_for_read, native_by_index, script_error,
};
use super::{
    FrameStore, FuncCode, MAX_FRAME_SLOTS, MAX_LIVE_SLOTS, MAX_NESTING, aggregate, attr, convert,
    delegate, iter,
};
use crate::api::{Arg, CallResult, Vm};
use crate::error::VmError;

/// The object an expression runs against (the C++ `ctx`); `None` is the null object.
pub(crate) type Ctx = Option<ObjRef>;

/// One running script function (the C++ `Frame`); its storage is `vm.code.frames[at.index]`.
pub(crate) struct Frame {
    pub(crate) code: Rc<FuncCode>,
    /// The frame's own object (`frame.self`): the call's object, or the owner's class default object.
    pub(crate) this: Ctx,
    /// This frame's storage on the VM's frame stack.
    pub(crate) at: FrameRef,
    /// Per `code.locals` entry: an optional parameter the call did not supply.
    omitted: Vec<bool>,
    /// Per `code.locals` entry: the caller's storage an out parameter aliases.
    aliases: Vec<Option<Place>>,
    switch_value: Value,
    result: Value,
    returned: bool,
}

impl Frame {
    pub(crate) fn path(&self) -> &str {
        &self.code.path
    }
}

/// One frame's storage on the VM's frame stack: its index and the serial number the VM gave it when it was pushed.
/// An index is reused by the next frame pushed after this one returns; the serial is not, so a place that outlived
/// its frame is told apart from one of the frame now at the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameRef {
    index: usize,
    serial: u64,
}

/// Where a value lives (the C++ `Value*` of `lval`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Place {
    /// Slot `.1` of frame `.0`.
    Slot(FrameRef, usize),
    /// A local-variable reference no declaration of the function has, in frame `.0`.
    Extra(FrameRef, i32),
    /// A hidden typed temporary (opcode, operand) of frame `.0`.
    Typed(FrameRef, u8, i32),
    /// Element `PropAddr` of an object's property.
    Prop(ObjRef, PropAddr),
    /// Not a storage location: a temporary holding this value (the C++ `scratch`). Writes are dropped.
    Temp(Value),
    /// Inside the struct or dynamic array held at the base place: its struct entries and array elements along the
    /// path, outermost first (W4-INTERP2, `aggregate.rs`). The base is never itself `In`.
    In(Box<Place>, Vec<Step>),
}

/// The caller's storage an out argument aliases (carried on `Arg`). A frame slot it names is checked against the
/// frame's serial on every use: once that frame has returned, the alias is a typed stale-frame error, never a read of
/// or a write into the frame that took the index since.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Alias(pub(crate) Place);

/// `NativeCall::set_out`'s write through an alias: the value stored as it is (the C++ write through `Arg::alias`).
pub(crate) fn write_alias(vm: &mut Vm, alias: &Alias, value: Value) -> Result<(), VmError> {
    store(vm, &alias.0, value)
}

/// Base storage and step path of `p`, or `None` for a temporary (`Place::Temp`, whose writes are dropped).
fn alias_parts(p: &Place) -> Option<(&Place, &[Step])> {
    match p {
        Place::Temp(_) => None,
        Place::In(base, path) => {
            if matches!(base.as_ref(), Place::Temp(_)) {
                None
            } else {
                Some((base.as_ref(), path.as_slice()))
            }
        }
        other => Some((other, &[])),
    }
}

/// Whether `a` and `b` alias strictly nested locations within the same storage (one is a strict ancestor of the
/// other, such as a local array/struct and one of its elements/fields). Equal locations (such as both aliasing the
/// same scalar float) and disjoint locations return `false`.
pub(crate) fn aliases_strictly_overlap(a: &Alias, b: &Alias) -> bool {
    let (Some((base_a, path_a)), Some((base_b, path_b))) = (alias_parts(&a.0), alias_parts(&b.0))
    else {
        return false;
    };
    if base_a != base_b || path_a.len() == path_b.len() {
        return false;
    }
    if path_a.len() < path_b.len() {
        path_b.starts_with(path_a)
    } else {
        path_a.starts_with(path_b)
    }
}

/// Whether [`write_alias`] of `value` would be accepted, writing nothing (`NativeCall::check_out`, lane
/// IMPL-ACTOR-TRACE): the frame a slot names is still live and the slot exists; a property write passes the heap's
/// own checks ([`ow_object::heap::Heap::check_write_in`]) on the value as [`store`] would fit it.
pub(crate) fn check_alias_write(vm: &Vm, alias: &Alias, value: &Value) -> Result<(), VmError> {
    match &alias.0 {
        Place::Slot(at, i) => frame_store(vm, *at)?
            .slots
            .get(*i)
            .map(|_| ())
            .ok_or_else(|| script_error("", "a frame slot outside its frame's storage")),
        Place::Extra(at, _) | Place::Typed(at, ..) => frame_store(vm, *at).map(|_| ()),
        Place::Prop(o, a) => {
            let kind = vm
                .space
                .classes
                .decl(a.prop)
                .map(|d| d.kind.clone())
                .ok_or_else(|| HeapError::from(ow_object::layout::LayoutError::NotAProperty(a.prop)))?;
            let value = fit_for_heap(vm, &kind, value.clone());
            vm.space.heap.check_write_in(&vm.space.classes, *o, *a, &[], &value).map_err(|e| match e {
                HeapError::WrongClass { found, .. } if through_native(vm, found) => NotYet::not_ported(
                    "whether an object of an engine-native stand-in class fits a typed object property",
                    "decision 2026-11-15-08 (engine-native stand-in classes)",
                )
                .into(),
                other => other.into(),
            })
        }
        Place::Temp(_) => Ok(()),
        Place::In(base, path) => aggregate::check_store_in(vm, base, path, value),
    }
}

/// `NativeCall::arg`'s read through an alias: the caller's storage as it is now (the C++ read through
/// `Arg::alias`).
pub(crate) fn alias_value<'a>(vm: &'a Vm, alias: &'a Alias) -> Result<&'a Value, VmError> {
    place_ref(vm, &alias.0)
}

/// The declared `PropertyDecl` of frame slot `(at, slot)`, if the frame is still live and `slot` belongs to a
/// declared local or parameter. Read only.
fn slot_decl(vm: &Vm, at: FrameRef, slot: usize) -> Option<&ow_object::layout::PropertyDecl> {
    let code = frame_store(vm, at).ok()?.code.as_ref()?;
    let idx = code.locals.partition_point(|l| l.slot <= slot).checked_sub(1)?;
    let local = &code.locals[idx];
    let width = usize::try_from(local.decl.array_dim.max(1)).unwrap_or(1);
    (slot < local.slot.saturating_add(width)).then_some(&local.decl)
}

/// The declared `array_dim` of the property, local variable, or struct field an `out` argument aliases (review r1 of
/// #834; Sol r3 of #921):
/// - `Place::Prop(_, at)`: `classes.decl(at.prop).array_dim`.
/// - `Place::Slot(at, slot)`: the owning frame local's `decl.array_dim` (so an element of a fixed-array local
///   `LocalArr[0]` reports `array_dim > 1`, just like an instance fixed-array property).
/// - `Place::In(base, path)`: for a `Place::Prop` or `Place::Slot` base, walks declared `PropKind`s along `path`
///   (`Step::Field(e)` reads `entry_field(e).1.array_dim`, `Step::Element(_)` resets `array_dim` to `1`); for any
///   other base, when `path` ends in `Step::Field(e)` inside a `Value::Struct(st)`, reads
///   `struct_layout(st.ty).entry_field(e).1.array_dim`.
/// Returns `None` for temporaries or undeclared storage. Read only.
pub(crate) fn alias_array_dim(vm: &Vm, alias: &Alias) -> Option<i32> {
    let classes = &vm.space.classes;
    let base_decl = |place: &Place| -> Option<&ow_object::layout::PropertyDecl> {
        match place {
            Place::Prop(_, at) => classes.decl(at.prop),
            Place::Slot(at, slot) => slot_decl(vm, *at, *slot),
            _ => None,
        }
    };
    match &alias.0 {
        Place::Prop(_, _) | Place::Slot(_, _) => base_decl(&alias.0).map(|d| d.array_dim),
        Place::In(base, path) => {
            if path.is_empty() {
                return base_decl(base).map(|d| d.array_dim);
            }
            if let Some(d) = base_decl(base) {
                let mut kind = d.kind.clone();
                let mut dim = d.array_dim;
                for &s in path {
                    match (kind, s) {
                        (PropKind::Array(inner), Step::Element(_)) => {
                            kind = *inner;
                            dim = 1;
                        }
                        (PropKind::Struct(ty), Step::Field(e)) => {
                            let fd = classes.struct_layout(ty)?.entry_field(e)?.1;
                            kind = fd.kind.clone();
                            dim = fd.array_dim;
                        }
                        _ => return None,
                    }
                }
                return Some(dim);
            }
            let parent = aggregate::walk(place_ref(vm, base).ok()?, &path[..path.len() - 1]).ok()?;
            match (parent, path[path.len() - 1]) {
                (Value::Struct(st), Step::Field(e)) => {
                    classes.struct_layout(st.ty)?.entry_field(e).map(|(_, d)| d.array_dim)
                }
                (Value::Array(_), Step::Element(_)) => Some(1),
                _ => None,
            }
        }
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------ the frame

/// Before the depth check, as the C++ `invoke`: a function that cannot run says why, and its script is decoded.
/// Nothing for a function the loader did not declare (its `NotYet` comes from [`run_frame`]).
pub(crate) fn prepare(vm: &mut Vm, f: FuncId) -> Result<(), VmError> {
    let Some(code) = code_of(vm, f) else {
        return Ok(());
    };
    if let Some(why) = &code.failure {
        return Err(cannot_run(&code.path, why));
    }
    decoded(vm, &code).map(|_| ())
}

/// [`crate::api::Vm`]'s `run_frame`: runs script function `f` with the bound arguments `args` on `this`.
pub(crate) fn run_frame(
    vm: &mut Vm,
    f: FuncId,
    this: Option<ObjRef>,
    args: Vec<Arg>,
) -> Result<CallResult, VmError> {
    let Some(code) = code_of(vm, f) else {
        return Err(NotYet::not_ported(
            format!(
                "running script function {}: it was declared by hand, with no package export and so no bytecode",
                vm.function_path(f)
            ),
            "lane W3-INTERP (script functions run from the code packages)",
        )
        .into());
    };
    if let Some(why) = &code.failure {
        return Err(cannot_run(&code.path, why));
    }
    let script = decoded(vm, &code)?;
    // A call with no object (static functions, or a top-level call) runs against the class default object.
    let this = match (this, code.owner) {
        (Some(t), _) => Some(t),
        (None, Some(owner)) => Some(class_default(vm, owner)?),
        (None, None) => None,
    };
    let mut store = new_frame_store(vm, &code)?;
    // The arguments go into the storage before it is pushed, so a refused argument leaves no frame behind.
    let mut omitted = vec![false; code.locals.len()];
    let mut aliases = vec![None; code.locals.len()];
    for (position, &entry) in code.params.iter().enumerate() {
        match args.get(position) {
            Some(a) if a.supplied => {
                bind_parameter(&mut store.slots, &code.locals[entry], a, &code.path)?;
                if a.out {
                    aliases[entry] = a.alias.as_ref().map(|al| al.0.clone());
                }
            }
            _ => omitted[entry] = true,
        }
    }
    vm.code.frame_serial = vm.code.frame_serial.wrapping_add(1);
    store.serial = vm.code.frame_serial;
    let at = FrameRef {
        index: vm.code.frames.len(),
        serial: store.serial,
    };
    struct FrameGuard<'a> {
        vm: &'a mut Vm,
        slot_count: usize,
        stack_pushed: bool,
    }
    impl Drop for FrameGuard<'_> {
        fn drop(&mut self) {
            if self.stack_pushed {
                self.vm.code.stack.pop();
            }
            self.vm.code.frames.pop();
            self.vm.code.live_slots = self.vm.code.live_slots.saturating_sub(self.slot_count);
        }
    }

    vm.code.live_slots += code.slot_count;
    vm.code.frames.push(store);
    let mut guard = FrameGuard {
        vm,
        slot_count: code.slot_count,
        stack_pushed: false,
    };
    let mut frame = Frame {
        code: code.clone(),
        this,
        at,
        omitted,
        aliases,
        switch_value: Value::None,
        result: Value::None,
        returned: false,
    };
    guard.vm.code.stack.push(f);
    guard.stack_pushed = true;
    let ran = run(guard.vm, &mut frame, &script);
    guard.vm.code.stack.pop();
    guard.stack_pushed = false;
    let outs = ran.and_then(|()| {
        args.iter()
            .enumerate()
            .map(|(position, a)| match code.params.get(position) {
                Some(&entry) if a.out && a.supplied => read_parameter(guard.vm, &frame, entry),
                _ => Ok(a.value.clone()),
            })
            .collect::<Result<Vec<_>, _>>()
    });
    drop(guard);
    Ok(CallResult {
        ret: frame.result,
        outs: outs?,
    })
}

/// A supplied argument into its parameter's slots. A scalar parameter takes the value as it is (the C++ copies the
/// value into the local). A static-array parameter (`array_dim > 1`, consecutive slots here, one array value in the
/// C++) takes the elements of an array of exactly its size, the value a static array read as a whole gives
/// (`aggregate::whole_static`), one element a slot (decision 2026-11-15-28, cause C); an `out` one with no alias (a
/// host call such as the sweep's, or a script temporary) is read back whole ([`read_parameter`]). Any other value, and
/// a static-array `out` argument aliasing the caller's storage, is `NotYet`: the C++ keeps such a value whole in the
/// local (or aliases the caller's one array), which slots cannot hold.
fn bind_parameter(
    slots: &mut [Value],
    local: &super::Local,
    a: &Arg,
    path: &str,
) -> Result<(), VmError> {
    let missing = || script_error(path, "a parameter slot outside its frame's storage");
    let Some(items) = parameter_items(local, a, path)? else {
        *slots.get_mut(local.slot).ok_or_else(missing)? = a.value.clone();
        return Ok(());
    };
    let end = local.slot.checked_add(items.len()).ok_or_else(missing)?;
    slots
        .get_mut(local.slot..end)
        .ok_or_else(missing)?
        .clone_from_slice(items);
    Ok(())
}

/// The argument check of [`bind_parameter`], on its own: `None` for a scalar parameter (any value is taken), the
/// elements for a static-array one, and the `NotYet` [`bind_parameter`] refuses with otherwise.
fn parameter_items<'a>(local: &super::Local, a: &'a Arg, path: &str) -> Result<Option<&'a [Value]>, VmError> {
    let dim = local.decl.array_dim;
    if dim <= 1 {
        return Ok(None);
    }
    a.value
        .elements()
        .filter(|items| a.alias.is_none() && i32::try_from(items.len()).is_ok_and(|n| n == dim))
        .map(Some)
        .ok_or_else(|| {
            VmError::from(NotYet::not_ported(
                format!(
                    "a static-array parameter of {path} given a value that is not an array of its {dim} elements, \
                     or aliasing the caller's storage"
                ),
                "decision 2026-11-15-28 (a static array is passed whole as an array of its elements)",
            ))
        })
}

/// Whether a call of `f` with `args` would be refused at its entry, without running it or changing anything: for a
/// script function, the refusals of the function's entry before its body runs (no bytecode, a function that cannot
/// run, an argument [`bind_parameter`] refuses); a native takes its arguments as they are (lane FIX-RUN-BEHAVIORS,
/// review r2 of #439, so a caller can check every call of a walk before it makes the first).
pub(crate) fn check_entry(vm: &Vm, f: FuncId, args: &[Arg]) -> Result<(), VmError> {
    if let Some(d) = vm.function(f).filter(|d| d.is_native()) {
        // An unbound native in Off is refused here, as the call would refuse it (review r3 of #439, item 2); Reference
        // leaves it to the stub policy, as the call does.
        if vm.parity == ow_core::ParityMode::Off
            && let Some(key) = d.native_key.clone()
            && !vm.is_bound_unaudited(f)
        {
            return Err(NotYet::not_ported(
                format!("{}: an unbound native {key}", d.path.as_str()),
                "the VM's call-entry check (Vm::check_call)",
            )
            .into());
        }
        return Ok(());
    }
    let Some(code) = code_of(vm, f) else {
        return Err(NotYet::not_ported(
            format!(
                "running script function {}: it was declared by hand, with no package export and so no bytecode",
                vm.function_path(f)
            ),
            "lane W3-INTERP (script functions run from the code packages)",
        )
        .into());
    };
    if let Some(why) = &code.failure {
        return Err(cannot_run(&code.path, why));
    }
    // The body's decoding, the same step the call takes first, checked without filling the decode cache (review r2 of
    // #810, item 1: a check writes nothing; the call decodes and caches it).
    check_prepared(vm, f)?;
    // The frame's two refusals, as the call meets them: the depth, then the slot bounds (review r2 of #631, item 2).
    vm.check_depth(f)?;
    frame_bounds(vm, &code)?;
    for (position, &entry) in code.params.iter().enumerate() {
        if let Some(a) = args.get(position).filter(|a| a.supplied) {
            parameter_items(&code.locals[entry], a, &code.path)?;
        }
    }
    Ok(())
}

/// An `out` parameter's value after the call: what its place holds, and for a static-array parameter the array of
/// its elements (the C++ local holds the one array).
fn read_parameter(vm: &Vm, frame: &Frame, entry: usize) -> Result<Value, VmError> {
    let local = &frame.code.locals[entry];
    match local_place_of(frame, entry) {
        Place::Slot(at, slot) if local.decl.array_dim > 1 => {
            let dim = usize::try_from(local.decl.array_dim).unwrap_or(0);
            (slot..slot.saturating_add(dim))
                .map(|i| read(vm, &Place::Slot(at, i)))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::array)
        }
        place => read(vm, &place),
    }
}

/// A frame's storage, its size checked against the bounds before anything is allocated and reserved fallibly; each
/// slot starts at its declaration's zero value (C++ `zeroValue`).
fn new_frame_store(vm: &Vm, code: &Rc<FuncCode>) -> Result<FrameStore, VmError> {
    let path = &code.path;
    let needed = code.slot_count;
    frame_bounds(vm, code)?;
    let mut slots = Vec::new();
    slots.try_reserve_exact(needed).map_err(|_| {
        script_error(
            path,
            format!("cannot allocate the {needed} value slots of the frame of {path}"),
        )
    })?;
    for local in &code.locals {
        let zero = vm
            .space
            .classes
            .default_value(&local.decl.kind)
            .map_err(HeapError::from)?;
        for _ in 0..local.decl.array_dim.max(1) {
            slots.push(zero.clone());
        }
    }
    Ok(FrameStore {
        code: Some(Rc::clone(code)),
        slots,
        ..FrameStore::default()
    })
}

/// The frame's slot bounds, read only (shared by [`new_frame_store`] and [`check_entry`]).
fn frame_bounds(vm: &Vm, code: &FuncCode) -> Result<(), VmError> {
    let path = &code.path;
    let needed = code.slot_count;
    let live = vm.code.live_slots.saturating_add(needed);
    if needed > MAX_FRAME_SLOTS || live > MAX_LIVE_SLOTS {
        return Err(script_error(
            path,
            format!(
                "the frame of {path} needs {needed} value slots ({live} with the active frames); the bound is \
                 {MAX_FRAME_SLOTS} per frame and {MAX_LIVE_SLOTS} for all active frames (a Rust-only refusal)"
            ),
        ));
    }
    Ok(())
}

fn cannot_run(path: &str, why: &str) -> VmError {
    script_error(path, format!("cannot run {path}: {why}"))
}

/// The function's script, decoded on its first call (C++ `Function::code`; a failure is kept and reported on every
/// call, as `decodeFailed`).
/// [`prepare`] without writing anything (review of #810, item 2): the cached decode's answer when there is one, else a
/// decode that is checked and not stored, so a write-free plan learns whether the call would run.
pub(crate) fn check_prepared(vm: &Vm, f: FuncId) -> Result<(), VmError> {
    let Some(code) = code_of(vm, f) else {
        return Ok(());
    };
    if let Some(why) = &code.failure {
        return Err(cannot_run(&code.path, why));
    }
    if let Some(done) = &*code
        .script
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("FuncCode.script"))?
    {
        return done.clone().map(|_| ()).map_err(|why| cannot_run(&code.path, &why));
    }
    let package = vm.defs.packages().shared(code.package);
    ow_script::decode::decode(&package, &code.info).map(|_| ()).map_err(|e| cannot_run(&code.path, &e.to_string()))
}

/// Whether `f`'s decoded body is in the decode cache (a read).
pub(crate) fn is_decoded(vm: &Vm, f: FuncId) -> bool {
    code_of(vm, f).is_some_and(|code| code.script.try_borrow().is_ok_and(|g| g.is_some()))
}

fn decoded(vm: &Vm, code: &FuncCode) -> Result<Rc<Code>, VmError> {
    if let Some(done) = &*code
        .script
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("FuncCode.script"))?
    {
        return done.clone().map_err(|why| cannot_run(&code.path, &why));
    }
    let package = vm.defs.packages().shared(code.package);
    let outcome = ow_script::decode::decode(&package, &code.info)
        .map(Rc::new)
        .map_err(|e| e.to_string());
    *code
        .script
        .try_borrow_mut()
        .map_err(|_| VmError::ServiceBorrowed("FuncCode.script"))? = Some(outcome.clone());
    outcome.map_err(|why| cannot_run(&code.path, &why))
}

fn kid_at<'e>(f: &Frame, e: &'e Expr, i: usize) -> Result<&'e Expr, VmError> {
    e.kids.get(i).ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing operand {i} in {}", e.op, f.path()),
        )
    })
}

fn ref_at(f: &Frame, e: &Expr, i: usize) -> Result<i32, VmError> {
    e.refs.get(i).copied().ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing reference {i} in {}", e.op, f.path()),
        )
    })
}

fn word_at(f: &Frame, e: &Expr, i: usize) -> Result<u16, VmError> {
    e.words.get(i).copied().ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing word {i} in {}", e.op, f.path()),
        )
    })
}

fn int_at(f: &Frame, e: &Expr, i: usize) -> Result<i32, VmError> {
    e.ints.get(i).copied().ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing int {i} in {}", e.op, f.path()),
        )
    })
}

fn float_at(f: &Frame, e: &Expr, i: usize) -> Result<f32, VmError> {
    e.floats.get(i).copied().ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing float {i} in {}", e.op, f.path()),
        )
    })
}

fn byte_at(f: &Frame, e: &Expr, i: usize) -> Result<u8, VmError> {
    e.bytes.get(i).copied().ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing byte {i} in {}", e.op, f.path()),
        )
    })
}

fn name_at<'e>(f: &Frame, e: &'e Expr, i: usize) -> Result<&'e str, VmError> {
    e.names.get(i).map(String::as_str).ok_or_else(|| {
        script_error(
            f.path(),
            format!("expression 0x{:02x} missing name {i} in {}", e.op, f.path()),
        )
    })
}

/// The statements (C++ `Interp::run`): the optional-parameter prologue, then each statement in turn.
fn run(vm: &mut Vm, f: &mut Frame, script: &Code) -> Result<(), VmError> {
    let statements = &script.statements;
    let mut pc = 0;
    // The frame's `foreach` states (the C++ `Frame::iterators`), innermost last.
    let mut iterators = iter::Iterators::default();
    // Prologue: one entry per optional parameter, either Nothing or DefaultParmValue ... EndParmValue.
    let optional: Vec<usize> = f
        .code
        .params
        .iter()
        .copied()
        .filter(|&e| f.code.locals[e].decl.is_optional())
        .collect();
    for entry in optional {
        let Some(s) = statements.get(pc) else {
            break;
        };
        if s.op == op::DEFAULT_PARM_VALUE {
            if f.omitted.get(entry).copied().unwrap_or(false) {
                let v = eval(vm, f, kid_at(f, s, 0)?, f.this)?;
                let place = local_place_of(f, entry);
                store(vm, &place, v)?;
            }
            pc += 1;
            if statements
                .get(pc)
                .is_some_and(|s| s.op == op::END_PARM_VALUE)
            {
                pc += 1;
            }
        } else if s.op == op::NOTHING {
            pc += 1;
        } else {
            break;
        }
    }
    // State code (W5-STATES) resumes where the object's state frame says, and hands control back to `crate::states`
    // at a label in another state's code, a latent call or a state change.
    let state_object = if f.code.state_code { f.this } else { None };
    if let Some(o) = state_object {
        pc = crate::states::resume_at(vm, o)?;
    }
    while pc < statements.len() && !f.returned {
        let s = &statements[pc];
        vm.tick()?;
        if let Some(o) = state_object {
            crate::states::at_statement(vm, o, pc, iterators.is_empty())?;
        }
        match s.op {
            op::END_OF_SCRIPT | op::STOP => return Ok(()),
            op::RETURN => {
                let k0 = kid_at(f, s, 0)?;
                let mut value = eval(vm, f, k0, f.this)?;
                if matches!(k0.op, op::RETURN_NOTHING | op::NOTHING)
                    && let Some(r) = f.code.result
                {
                    value = read(vm, &local_place_of(f, r))?;
                }
                f.result = value;
                f.returned = true;
                return Ok(());
            }
            op::JUMP => pc = target(f, script, word_at(f, s, 0)?)?,
            op::JUMP_IF_NOT => {
                if eval(vm, f, kid_at(f, s, 0)?, f.this)?.truth(&vm.space.names) {
                    pc += 1;
                } else {
                    pc = target(f, script, word_at(f, s, 0)?)?;
                }
            }
            op::SWITCH => {
                f.switch_value = eval(vm, f, kid_at(f, s, 0)?, f.this)?;
                pc += 1;
            }
            op::CASE => {
                let next_offset = word_at(f, s, 0)?;
                if next_offset == 0xFFFF {
                    pc += 1; // default: always matches
                } else {
                    let value = eval(vm, f, kid_at(f, s, 0)?, f.this)?;
                    if same_value(&f.switch_value, &value) {
                        pc += 1;
                    } else {
                        pc = target(f, script, next_offset)?;
                    }
                }
            }
            op::DYN_ARRAY_ITERATOR | op::ITERATOR | op::ITERATOR_NEXT | op::ITERATOR_POP => {
                let was_in_loop = !iterators.is_empty();
                pc = iter::statement(vm, f, &mut iterators, script, s, pc)?;
                if let Some(o) = state_object
                    && was_in_loop
                    && iterators.is_empty()
                {
                    crate::states::end_foreach(vm, o, pc)?;
                }
            }
            // A label table is data.
            op::LABEL_TABLE => pc += 1,
            // In state code a GotoLabel jumps to the label (W5-STATES). In a non-state function
            // (NATIVE_VM_INTERP_EVAL_GAPS.md §2, UNVERIFIED), Reference keeps C++'s step-over while Off evaluates
            // the label, updates the receiver's active StateFrame if any, and continues the function at pc + 1.
            op::GOTO_LABEL => match state_object {
                Some(o) => {
                    let label = eval(vm, f, kid_at(f, s, 0)?, f.this)?;
                    match crate::states::goto_label(vm, o, &label, iterators.is_empty())? {
                        Some(next) => pc = next,
                        None if iterators.is_empty() => return Ok(()),
                        None => pc += 1,
                    }
                }
                None if vm.parity == ParityMode::Reference => pc += 1,
                None => {
                    let label = eval(vm, f, kid_at(f, s, 0)?, f.this)?;
                    if let Some(o) = f.this {
                        crate::states::goto_label_in_function(vm, o, &label)?;
                    }
                    pc += 1;
                }
            },
            _ => {
                eval(vm, f, s, f.this)?;
                pc += 1;
            }
        }
        if let Some(o) = state_object
            && crate::states::yields(vm, o, iterators.is_empty())?
        {
            return Ok(());
        }
    }
    Ok(())
}

/// The statement a jump's in-memory offset names.
pub(crate) fn target(f: &Frame, script: &Code, offset: u16) -> Result<usize, VmError> {
    script
        .statement_at
        .get(&u32::from(offset))
        .copied()
        .ok_or_else(|| {
            script_error(
                f.path(),
                format!("jump to an unknown offset in {}", f.path()),
            )
        })
}

// ------------------------------------------------------------------------------------------------ places

/// RAII drop guard for one level of expression nesting (`vm.code.nesting`), unwinding on panic as well as return.
pub(crate) struct NestingGuard<'a>(pub(crate) &'a mut Vm);
impl Drop for NestingGuard<'_> {
    fn drop(&mut self) {
        self.0.code.nesting = self.0.code.nesting.saturating_sub(1);
    }
}

/// One more level of expression nesting (across all frames), refused past [`MAX_NESTING`].
pub(crate) fn enter<'a>(vm: &'a mut Vm, f: &Frame) -> Result<NestingGuard<'a>, VmError> {
    if vm.code.nesting >= MAX_NESTING {
        return Err(script_error(
            f.path(),
            format!(
                "expressions nest deeper than {MAX_NESTING} levels across the active frames in {} (a Rust-only \
                 bound)",
                f.path()
            ),
        ));
    }
    vm.code.nesting += 1;
    Ok(NestingGuard(vm))
}

/// `lval`: the place `e` names, running against `ctx`.
pub(crate) fn lval(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Place, VmError> {
    let guard = enter(vm, f)?;
    lval_inner(guard.0, f, e, ctx)
}

fn lval_inner(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Place, VmError> {
    vm.tick()?;
    match e.op {
        op::LOCAL_VARIABLE | op::LOCAL_OUT_VARIABLE => local_place(vm, f, ref_at(f, e, 0)?),
        op::OP_4C..=op::OP_50 => typed_place(vm, f, e),
        // A state variable reads as an instance variable, as the C++ does (UNVERIFIED in the game).
        op::INSTANCE_VARIABLE | op::OP_5E | op::STATE_VARIABLE => {
            instance_place(vm, f, ref_at(f, e, 0)?, ctx)
        }
        op::DEFAULT_VARIABLE => default_place(vm, f, ref_at(f, e, 0)?, ctx),
        op::BOOL_VARIABLE | op::INTERFACE_CONTEXT => lval(vm, f, kid_at(f, e, 0)?, ctx),
        op::STRUCT_MEMBER => aggregate::member_place(vm, f, e, ctx),
        op::ARRAY_ELEMENT | op::DYN_ARRAY_ELEMENT => aggregate::element_place(vm, f, e, ctx),
        op::CONTEXT | op::CLASS_CONTEXT => match context_target(vm, f, e, ctx)? {
            None => {
                note_none_context(vm, f);
                Ok(Place::Temp(zero_for(vm, f, e.refs.first().copied().unwrap_or(0))))
            }
            Some(target) => lval(vm, f, kid_at(f, e, 1)?, Some(target)),
        },
        // Not a storage location: operate on a temporary.
        _ => Ok(Place::Temp(eval(vm, f, e, ctx)?)),
    }
}

/// The place of `code.locals` entry `entry`: the caller's storage for an aliased out parameter, else the frame slot.
pub(crate) fn local_place_of(f: &Frame, entry: usize) -> Place {
    match &f.aliases[entry] {
        Some(alias) => alias.clone(),
        None => Place::Slot(f.at, f.code.locals[entry].slot),
    }
}

fn local_place(vm: &mut Vm, f: &Frame, reference: i32) -> Result<Place, VmError> {
    match f.code.by_export.get(&reference) {
        Some(&entry) => {
            if f.code.locals[entry].decl.array_dim > 1 {
                return Err(aggregate::static_array());
            }
            Ok(local_place_of(f, entry))
        }
        None => {
            // The C++ makes the slot (None) on first use.
            frame_store_mut(vm, f.at)?
                .extra
                .entry(reference)
                .or_insert(Value::None);
            Ok(Place::Extra(f.at, reference))
        }
    }
}

/// Opcodes 4C-50 (NATIVE_BYTECODE_OPCODES.md, UNVERIFIED in the running game): a hidden typed temporary of the frame.
/// The operand indexes the function's local-variable array as the engine keeps it (count first, then the values),
/// so it is odd and selects pair (operand - 1) / 2. A slot nothing wrote yet reads as the typed zero.
fn typed_place(vm: &mut Vm, f: &Frame, e: &Expr) -> Result<Place, VmError> {
    let operand = int_at(f, e, 0)?;
    let size = f.code.info.hidden_locals.len();
    if operand < 1 || operand & 1 == 0 || operand as usize >= size {
        return Err(script_error(
            f.path(),
            format!(
                "typed temporary {operand} is outside the local-variable array of {}",
                f.path()
            ),
        ));
    }
    frame_store_mut(vm, f.at)?
        .typed
        .entry((e.op, operand))
        .or_insert_with(|| match e.op {
            op::OP_4C => Value::Int(0),
            op::OP_4D => Value::Float(0.0),
            op::OP_4E => Value::Byte(0),
            op::OP_4F => Value::Bool(false),
            _ => Value::Object(None),
        });
    Ok(Place::Typed(f.at, e.op, operand))
}

/// An instance variable of `ctx`, found by the property's name in the object's class (as the C++ `property()`).
fn instance_place(vm: &mut Vm, f: &mut Frame, reference: i32, ctx: Ctx) -> Result<Place, VmError> {
    let Some(object) = ctx else {
        return Ok(Place::Temp(Value::None));
    };
    let decl = decl_at(vm, f.code.package, reference, f.path())?;
    if !loaded_for_read(vm, object, f.path())? {
        return Ok(Place::Temp(Value::None));
    }
    property_place(vm, object, decl.name)
}

fn property_place(vm: &Vm, object: ObjRef, name: ow_object::ids::NameId) -> Result<Place, VmError> {
    let class = vm.space.heap.get(object)?.class;
    match vm.space.classes.prop(class, name) {
        None => Ok(Place::Temp(Value::None)),
        Some(prop) => {
            if vm.space.classes.decl(prop).is_some_and(|d| d.array_dim > 1) {
                return Err(aggregate::static_array());
            }
            Ok(Place::Prop(object, PropAddr::scalar(prop)))
        }
    }
}

/// `default.Property`: the property of the class default object of `ctx`'s class.
fn default_place(vm: &mut Vm, f: &mut Frame, reference: i32, ctx: Ctx) -> Result<Place, VmError> {
    let Some(object) = ctx else {
        return Ok(Place::Temp(Value::None));
    };
    let decl = decl_at(vm, f.code.package, reference, f.path())?;
    let class = vm.space.heap.get(object)?.class;
    let defaults = class_default(vm, class)?;
    property_place(vm, defaults, decl.name)
}

/// The storage of frame `at`, if that frame is still active (its index holds the same serial).
fn frame_store(vm: &Vm, at: FrameRef) -> Result<&FrameStore, VmError> {
    vm.code
        .frames
        .get(at.index)
        .filter(|s| s.serial == at.serial)
        .ok_or_else(|| stale_frame(at))
}

fn frame_store_mut(vm: &mut Vm, at: FrameRef) -> Result<&mut FrameStore, VmError> {
    vm.code
        .frames
        .get_mut(at.index)
        .filter(|s| s.serial == at.serial)
        .ok_or_else(|| stale_frame(at))
}

fn stale_frame(at: FrameRef) -> VmError {
    script_error(
        "",
        format!(
            "stale frame: a place names frame {} (serial {}), which has returned",
            at.index, at.serial
        ),
    )
}

/// The value at `p`, in place.
pub(crate) fn place_ref<'a>(vm: &'a Vm, p: &'a Place) -> Result<&'a Value, VmError> {
    let missing = || script_error("", "a frame slot outside its frame's storage");
    match p {
        Place::Slot(at, i) => frame_store(vm, *at)?.slots.get(*i).ok_or_else(missing),
        Place::Extra(at, r) => frame_store(vm, *at)?.extra.get(r).ok_or_else(missing),
        Place::Typed(at, o, n) => frame_store(vm, *at)?
            .typed
            .get(&(*o, *n))
            .ok_or_else(missing),
        Place::Prop(o, a) => Ok(vm.space.read(*o, *a)?),
        Place::Temp(v) => Ok(v),
        Place::In(base, path) => aggregate::walk(place_ref(vm, base)?, path),
    }
}

/// The value at `p`.
pub(crate) fn read(vm: &Vm, p: &Place) -> Result<Value, VmError> {
    place_ref(vm, p).cloned()
}

/// An assignment to `p` (the C++ `assign(*target, value)`): the value converted by the assignment rule against what
/// `p` holds, then stored; returns what `p` now holds.
pub(crate) fn assign_to(vm: &mut Vm, p: &Place, value: Value) -> Result<Value, VmError> {
    let current = read(vm, p)?;
    let value = convert::assign(vm, &current, value);
    store(vm, p, value.clone())?;
    Ok(value)
}

/// Stores `value` at `p` as it is (the C++ write through a slot or an alias): only the heap's representation rules
/// of the module documentation of `interp` apply.
pub(crate) fn store(vm: &mut Vm, p: &Place, value: Value) -> Result<(), VmError> {
    match p {
        Place::Slot(at, i) => {
            let slot = frame_store_mut(vm, *at)?
                .slots
                .get_mut(*i)
                .ok_or_else(|| script_error("", "a frame slot outside its frame's storage"))?;
            *slot = value;
        }
        Place::Extra(at, r) => {
            frame_store_mut(vm, *at)?.extra.insert(*r, value);
        }
        Place::Typed(at, o, n) => {
            frame_store_mut(vm, *at)?.typed.insert((*o, *n), value);
        }
        Place::Prop(o, a) => store_property(vm, *o, *a, value)?,
        Place::Temp(_) => {}
        Place::In(base, path) => aggregate::store_in(vm, base, path, value)?,
    }
    Ok(())
}

/// The value a frame place holds, for changing in place (W4-INTERP2's array operations); `None` for a place that is
/// not a frame's storage.
pub(crate) fn frame_value_mut<'a>(
    vm: &'a mut Vm,
    p: &Place,
) -> Result<Option<&'a mut Value>, VmError> {
    let missing = || script_error("", "a frame slot outside its frame's storage");
    Ok(Some(match p {
        Place::Slot(at, i) => frame_store_mut(vm, *at)?
            .slots
            .get_mut(*i)
            .ok_or_else(missing)?,
        Place::Extra(at, r) => frame_store_mut(vm, *at)?
            .extra
            .get_mut(r)
            .ok_or_else(missing)?,
        Place::Typed(at, o, n) => frame_store_mut(vm, *at)?
            .typed
            .get_mut(&(*o, *n))
            .ok_or_else(missing)?,
        Place::Prop(..) | Place::Temp(_) | Place::In(..) => return Ok(None),
    }))
}

/// A heap write with the representation rules the C++ bag does not need (module documentation of `interp`).
fn store_property(vm: &mut Vm, object: ObjRef, at: PropAddr, value: Value) -> Result<(), VmError> {
    let kind = vm
        .space
        .classes
        .decl(at.prop)
        .map(|d| d.kind.clone())
        .ok_or_else(|| HeapError::from(ow_object::layout::LayoutError::NotAProperty(at.prop)))?;
    // A class into an object property declared as a class's ancestor is the heap's own rule (`check_value`).
    let value = fit_for_heap(vm, &kind, value);
    match vm.space.write(object, at, value) {
        // An object of an engine-native stand-in class: host stand-in class-chain boundary (NotPorted).
        Err(HeapError::WrongClass { found, .. }) if through_native(vm, found) => {
            Err(NotYet::not_ported(
                "whether an object of an engine-native stand-in class fits a typed object property",
                "decision 2026-11-15-08 (engine-native stand-in classes)",
            )
            .into())
        }
        other => Ok(other?),
    }
}

/// Whether `class` or a super class is an engine-native stand-in class (decision 2026-11-15-08).
pub(crate) fn through_native(vm: &Vm, class: ClassId) -> bool {
    let classes = &vm.space.classes;
    let mut cursor = Some(class);
    let mut left = classes.len();
    while let Some(c) = cursor.filter(|_| left > 0) {
        left -= 1;
        if classes.is_native(c) {
            return true;
        }
        cursor = classes.get_layout(c).and_then(|l| l.super_class());
    }
    false
}

/// The representation rules a heap slot needs that the C++ bag does not (module documentation of `interp`).
pub(crate) fn fit_for_heap(vm: &Vm, kind: &PropKind, value: Value) -> Value {
    match (kind, value) {
        (PropKind::Class { .. }, Value::Object(None) | Value::None) => Value::Class(None),
        (PropKind::Interface { .. }, Value::Object(o)) => Value::Interface(o),
        (PropKind::Interface { .. }, Value::None) => Value::Interface(None),
        (PropKind::Object { .. }, Value::Interface(o)) => Value::Object(o),
        (PropKind::Object { .. }, Value::None) => Value::Object(None),
        (PropKind::Delegate, Value::Object(None) | Value::None) => Value::Delegate(None),
        // The C++ bag keeps a byte in the integer field it reads for an int, so a byte it stores into an int slot
        // without the assignment rule (an `IntConstByte` argument added to an `array<int>`) reads as that int
        // everywhere: the int of the same number (decision 2026-11-15-28, cause C).
        (PropKind::Int, Value::Byte(b)) => Value::Int(i32::from(b)),
        (kind, Value::None) => vm.space.classes.zero_value(kind),
        (_, v) => v,
    }
}

// ------------------------------------------------------------------------------------------------ expressions

/// `eval`: the value of `e`, running against `ctx`.
pub(crate) fn eval(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let guard = enter(vm, f)?;
    eval_inner(guard.0, f, e, ctx)
}

/// The dispatch of `eval`. Each arm only calls the function that does the work, so this frame, which every level of
/// expression nesting holds, stays small in an unoptimised build too (module documentation of `interp`, "Stack
/// depth").
fn eval_inner(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    vm.tick()?;
    if e.is_native_call() {
        return call_native(vm, f, e, ctx);
    }
    match e.op {
        op::INT_CONST
        | op::FLOAT_CONST
        | op::STRING_CONST
        | op::UNICODE_STRING_CONST
        | op::NAME_CONST
        | op::INT_ZERO
        | op::INT_ONE
        | op::TRUE
        | op::FALSE
        | op::NO_OBJECT
        | op::VECTOR_CONST
        | op::ROTATION_CONST
        | op::BYTE_CONST
        | op::INT_CONST_BYTE => constant(vm, f, e),
        op::SELF => Ok(Value::Object(ctx)),
        op::NOTHING
        | op::EMPTY_PARM_VALUE
        | op::END_PARM_VALUE
        | op::DEBUG_INFO
        | op::LABEL_TABLE
        | op::FILTER_EDITOR_ONLY
        | op::EAT_RETURN_VALUE
        | op::NATIVE_PARM => Ok(Value::None),
        op::OBJECT_CONST => object_const(vm, f, ref_at(f, e, 0)?),
        op::LOCAL_VARIABLE
        | op::LOCAL_OUT_VARIABLE
        | op::INSTANCE_VARIABLE
        | op::DEFAULT_VARIABLE
        | op::OP_4C..=op::OP_50
        | op::OP_5E
        | op::STATE_VARIABLE
        | op::BOOL_VARIABLE
        | op::STRUCT_MEMBER => variable(vm, f, e, ctx),
        op::ARRAY_ELEMENT | op::DYN_ARRAY_ELEMENT => aggregate::read_element(vm, f, e, ctx),
        op::CONTEXT | op::CLASS_CONTEXT => context(vm, f, e, ctx),
        op::SKIP => eval(vm, f, kid_at(f, e, 0)?, ctx),
        op::OP_5F => let_attribute(vm, f, e, ctx),
        op::LET | op::LET_BOOL | op::LET_DELEGATE => let_(vm, f, e, ctx),
        op::CONDITIONAL => conditional(vm, f, e, ctx),
        op::VIRTUAL_FUNCTION => call_virtual(vm, f, e, ctx, false),
        op::GLOBAL_FUNCTION => call_virtual(vm, f, e, ctx, true),
        op::FINAL_FUNCTION => call_final(vm, f, e, ctx),
        op::PRIMITIVE_CAST => primitive_cast(vm, f, e, ctx),
        op::DYNAMIC_CAST | op::INTERFACE_CAST => dynamic_cast(vm, f, e, ctx),
        op::META_CAST => meta_cast(vm, f, e, ctx),
        op::NEW => new_object(vm, f, e, ctx),
        op::ASSERT => assert(vm, f, e, ctx),
        op::RETURN_NOTHING => Ok(zero_for(vm, f, e.refs.first().copied().unwrap_or(0))),
        op::INTERFACE_CONTEXT => eval(vm, f, kid_at(f, e, 0)?, ctx),
        op::STRUCT_CMP_EQ
        | op::STRUCT_CMP_NE
        | op::DYN_ARRAY_LENGTH
        | op::DYN_ARRAY_ADD
        | op::DYN_ARRAY_ADD_ITEM
        | op::DYN_ARRAY_INSERT
        | op::DYN_ARRAY_INSERT_ITEM
        | op::DYN_ARRAY_REMOVE
        | op::DYN_ARRAY_REMOVE_ITEM
        | op::DYN_ARRAY_FIND
        | op::DYN_ARRAY_FIND_STRUCT
        | op::DYN_ARRAY_SORT => aggregate::expression(vm, f, e, ctx),
        op::DELEGATE_FUNCTION => delegate::call(vm, f, e, ctx),
        op::EQUAL_EQUAL_DEL_DEL
        | op::EQUAL_EQUAL_DEL_FUNC
        | op::NOT_EQUAL_DEL_DEL
        | op::NOT_EQUAL_DEL_FUNC
        | op::EMPTY_DELEGATE
        | op::DELEGATE_PROPERTY
        | op::INSTANCE_DELEGATE => delegate::expression(vm, f, e, ctx),
        other => Err(not_evaluable(f, other)),
    }
}

/// The constants.
fn constant(vm: &mut Vm, f: &Frame, e: &Expr) -> Result<Value, VmError> {
    Ok(match e.op {
        op::INT_CONST => Value::Int(int_at(f, e, 0)?),
        op::FLOAT_CONST => Value::Float(float_at(f, e, 0)?),
        op::STRING_CONST => Value::Str(convert::ansi_text(&e.text)),
        op::UNICODE_STRING_CONST => Value::Str(convert::unicode_text(&e.text)),
        op::NAME_CONST => Value::Name(vm.space.names.intern(name_at(f, e, 0)?)),
        op::INT_ZERO => Value::Int(0),
        op::INT_ONE => Value::Int(1),
        op::TRUE => Value::Bool(true),
        op::FALSE => Value::Bool(false),
        op::VECTOR_CONST => native_const(
            vm,
            "Vector",
            ["X", "Y", "Z"],
            e.floats.iter().map(|&x| Value::Float(x)),
        )?,
        op::ROTATION_CONST => native_const(
            vm,
            "Rotator",
            ["Pitch", "Yaw", "Roll"],
            e.ints.iter().map(|&x| Value::Int(x)),
        )?,
        op::BYTE_CONST | op::INT_CONST_BYTE => Value::Byte(byte_at(f, e, 0)?),
        _ => Value::Object(None), // NoObject
    })
}

/// A variable: its place, then its value.
fn variable(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    if aggregate::names_static(vm, f, e) {
        return aggregate::whole_static(vm, f, e, ctx);
    }
    let place = lval(vm, f, e, ctx)?;
    read(vm, &place)
}

/// `Context` / `ClassContext`: the member against the context's object; on None, the zero of the return property.
fn context(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    match context_target(vm, f, e, ctx)? {
        None => {
            note_none_context(vm, f);
            Ok(zero_for(vm, f, e.refs.first().copied().unwrap_or(0)))
        }
        Some(target) => eval(vm, f, kid_at(f, e, 1)?, Some(target)),
    }
}

/// 0x5F: a statement, no result.
fn let_attribute(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    attr::let_attribute(vm, f, e, ctx)?;
    Ok(Value::None)
}

/// `Let` / `LetBool`: the place first, then the value; the assignment's value is what the target now holds (not a
/// second evaluation of the left side).
fn let_(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let lhs = kid_at(f, e, 0)?;
    if lhs.op == op::DYN_ARRAY_LENGTH {
        return aggregate::set_length(vm, f, e, ctx);
    }
    let place = lval(vm, f, lhs, ctx)?;
    let value = eval(vm, f, kid_at(f, e, 1)?, ctx)?;
    assign_to(vm, &place, value)
}

fn conditional(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let chosen = if eval(vm, f, kid_at(f, e, 0)?, ctx)?.truth(&vm.space.names) {
        kid_at(f, e, 1)?
    } else {
        kid_at(f, e, 2)?
    };
    eval(vm, f, chosen, ctx)
}

/// `FinalFunction`: the function the reference names (a super call is one too).
fn call_final(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let fn_ref = ref_at(f, e, 0)?;
    let Some(function) = function_at(vm, f.code.package, fn_ref)? else {
        return Err(script_error(
            f.path(),
            format!("call to a missing function (reference {fn_ref})"),
        ));
    };
    call_function(vm, f, function, ctx, e)
}

fn primitive_cast(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let v = eval(vm, f, kid_at(f, e, 0)?, ctx)?;
    convert::cast(vm, byte_at(f, e, 0)?, v)
}

/// `MetaCast`: the class when it is the wanted class or a child of it, else a null class.
fn meta_cast(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let v = eval(vm, f, kid_at(f, e, 0)?, ctx)?;
    let want = class_at(vm, f.code.package, ref_at(f, e, 0)?, f.path())?;
    Ok(match (v, want) {
        (Value::Class(Some(c)), Some(want)) if is_child(vm, c, want)? => Value::Class(Some(c)),
        _ => Value::Class(None),
    })
}

/// The record of `New`'s operands and its template rule (decision 2026-11-26, NEW-FIVE-OPERANDS).
#[allow(dead_code)]
pub const RECORD_NEW: &str = "docs/verification/NATIVE_TOUCH_COMPONENT_TEMPLATE.md (section 3)";
/// The follow-up gaps record closing all 14 `NotRead` stops in `eval.rs` (decision 2026-12-05-76).
pub const RECORD_EVAL_GAPS: &str = "docs/verification/NATIVE_VM_INTERP_EVAL_GAPS.md";
/// `New`'s template refusals (NATIVE_TOUCH_COMPONENT_TEMPLATE.md section 3.3 & NATIVE_VM_INTERP_EVAL_GAPS.md §§3, 7).
pub const NEW_TEMPLATE_NOT_LOADED: &str = "new: a template the store has not loaded (a load is a write)";
pub const NEW_DEFAULT_NOT_BUILT: &str = "new: a class default the store has not built (building it is a write)";
pub const NEW_TEMPLATE_OTHER_CLASS: &str = "new: a template of another class";
/// A class whose body did not decode: its flags cannot rule the instancing step out (with a template only).
pub const NEW_INSTANCING: &str = "new: instancing a template's components";
pub const NEW_CONFIG: &str = "new: a per-object configuration read";
/// The record of the component-instancing pass and the configuration read (decision 2026-11-26-08).
#[allow(dead_code)]
pub const RECORD_INSTANCING: &str = "docs/verification/NATIVE_NEW_COMPONENT_INSTANCING.md (section 3)";
/// The instancing pass's refusals (NATIVE_NEW_COMPONENT_INSTANCING.md section 3 & NATIVE_VM_INTERP_EVAL_GAPS.md §§5, 7).
pub const NEW_CLASSIFY_NOT_LOADED: &str =
    "new: classifying an object field whose class is not loaded (a load is a write)";
pub const NEW_COMPONENT_INSTANCING: &str = "new: instancing a referenced component";

/// Class flag bits tested during object construction (`NATIVE_VM_INTERP_EVAL_GAPS.md` §§4–5, fitted/UNVERIFIED).
const CLASS_CONFIG: u32 = 1 << 2;
const CLASS_LOCALIZED: u32 = 1 << 5;
const CLASS_PER_OBJECT_CONFIG: u32 = 0x0000_0400;
const CLASS_HAS_COMPONENTS: u32 = 0x0080_0000;

/// Property flag bits tested during property initialization, config loading, and component instancing (UNVERIFIED).
const CPF_NATIVE: u64 = 1 << 12;
const CPF_CONFIG: u64 = 1 << 14;
const CPF_DUPLICATE_TRANSIENT: u64 = 1 << 37;

/// Maximum recursion depth for component instancing graph owned subobject construction.
const MAX_INSTANCING_DEPTH: usize = 64;

/// `New(outer, name, flags, class, template)`. **UNVERIFIED in the running game** (`NATIVE_TOUCH_COMPONENT_TEMPLATE.md`,
/// `NATIVE_NEW_COMPONENT_INSTANCING.md`, and `NATIVE_VM_INTERP_EVAL_GAPS.md` §§3–5, 7).
///
/// **Off:** evaluates all five operands in order. Rejects null class and `Engine.Actor` subclasses (`None`).
/// Supports exact-class and strict-superclass templates (`would_be_slots` zero-fills strict subclass fields and resets
/// transient/duplicate-transient fields from the CDO); strict-subclass or unrelated templates refuse with `NotPorted`.
/// Runs the component instancing graph pass for `CLASS_HasComponents` (skipping `CPF_Native`, preserving external non-owned
/// references, stripping owned `DistributionFloat`/`DistributionVector` to `None`, and recursively instancing owned
/// subobjects with deduplication) and gates `CLASS_PerObjectConfig` on `(CLASS_Config && has CPF_Config) ||
/// CLASS_Localized` (`NotPorted` for the external configuration/localization store, pure no-op otherwise).
///
/// **Reference:** keeps the C++ four-operand evaluation unchanged.
fn new_object(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let (k0, k1, k2, k3, k4) = (
        kid_at(f, e, 0)?,
        kid_at(f, e, 1)?,
        kid_at(f, e, 2)?,
        kid_at(f, e, 3)?,
        kid_at(f, e, 4)?,
    );
    if vm.parity == ParityMode::Reference {
        let class = eval(vm, f, k3, ctx)?;
        let mut made = None;
        if let Value::Class(Some(class)) = class {
            let object = instantiate_from_defaults(vm, class)?;
            if let Value::Object(outer) = eval(vm, f, k0, ctx)? {
                vm.space.heap.get_mut(object)?.outer = outer;
                vm.space.heap.note_write();
            }
            made = Some(object);
        }
        eval(vm, f, k4, ctx)?;
        return Ok(Value::Object(made));
    }
    let outer = eval(vm, f, k0, ctx)?;
    eval(vm, f, k1, ctx)?;
    eval(vm, f, k2, ctx)?;
    let class = eval(vm, f, k3, ctx)?;
    let template = eval(vm, f, k4, ctx)?;
    let Value::Class(Some(class)) = class else {
        return Ok(Value::Object(None));
    };
    if class_named(vm, class, "Engine.Actor") {
        vm.log.push(format!("{}: new of the Actor class {} (use Spawn): None", f.path(), class_label(vm, class)));
        return Ok(Value::Object(None));
    }
    let flags = class_flags(vm, class);
    if let Value::Object(Some(template)) | Value::Interface(Some(template)) = template {
        let default = template_preflight(vm, class, template)?;
        let flags = flags.ok_or_else(|| NotYet::not_ported(NEW_INSTANCING, RECORD_EVAL_GAPS))?;
        let (slots, overwritten) = would_be_slots(vm, class, template, default)?;
        let needs_instancing = flags_preflight(vm, class, flags, &slots, template)?;
        if needs_instancing {
            return construct_with_instancing(vm, class, template, default, Some(template), slots, overwritten, outer, flags)
                .map(|o| Value::Object(Some(o)));
        }
        return copy_template(vm, class, template, default, slots, overwritten, outer)
            .map(|o| Value::Object(Some(o)));
    }
    if let Some(flags) = flags.filter(|f| f & (CLASS_HAS_COMPONENTS | CLASS_PER_OBJECT_CONFIG) != 0) {
        let default = built_default(vm, class)
            .ok_or_else(|| NotYet::not_ported(NEW_DEFAULT_NOT_BUILT, RECORD_EVAL_GAPS))?;
        if let Ok(props) = vm.space.classes.props(class) {
            for (p, d) in props {
                if d.flags & CPF_NATIVE == 0 {
                    check_not_skipped(vm, default, p, d.name)?;
                }
            }
        }
        let slots = vm.space.heap.get(default)?.slots.clone();
        let needs_instancing = flags_preflight(vm, class, flags, &slots, default)?;
        if needs_instancing {
            return construct_with_instancing(vm, class, default, default, None, slots, None, outer, flags)
                .map(|o| Value::Object(Some(o)));
        }
    }
    let object = instantiate_from_defaults(vm, class)?;
    if let Value::Object(outer) = outer {
        vm.space.heap.get_mut(object)?.outer = outer;
        vm.space.heap.note_write();
    }
    Ok(Value::Object(Some(object)))
}

fn class_label(vm: &Vm, class: ClassId) -> String {
    vm.space.classes.get_layout(class).map_or_else(|| format!("{class:?}"), |l| l.path().as_str().to_string())
}

/// Whether `class` or a loaded super class has the path `path` (case-insensitive). Loads nothing.
fn class_named(vm: &Vm, class: ClassId, path: &str) -> bool {
    let mut cursor = Some(class);
    for _ in 0..256 {
        let Some(c) = cursor else {
            break;
        };
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return false;
        };
        if layout.path().as_str().eq_ignore_ascii_case(path) {
            return true;
        }
        cursor = layout.super_class();
    }
    false
}

/// Whether `class` or a loaded ancestor is `DistributionFloat` or `DistributionVector` (§5.2 item 3).
/// Refuses with `NotPorted(NEW_CLASSIFY_NOT_LOADED)` if any hop is undefined or the chain exceeds 256 links.
fn is_distribution_class(vm: &Vm, class: ClassId) -> Result<bool, NotYet> {
    let mut cursor = Some(class);
    for _ in 0..256 {
        let Some(c) = cursor else {
            return Ok(false);
        };
        let Some(layout) = vm.space.classes.get_layout(c).filter(|l| l.is_defined()) else {
            return Err(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS));
        };
        let n = layout.path().name();
        if n.eq_ignore_ascii_case("DistributionFloat") || n.eq_ignore_ascii_case("DistributionVector") {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Err(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS))
}

/// Refuses write-free with `NotRead` if `prop` was skipped during package decode on `o` (or inherited from a tainted
/// CDO/archetype without a clean whole-slot override).
fn check_not_skipped(vm: &Vm, o: ObjRef, prop: ow_object::ids::PropId, name: ow_object::ids::NameId) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        let label = vm.space.names.text(name);
        return Err(NotYet::not_read(
            format!("new: property {label} was skipped during decode"),
            RECORD_EVAL_GAPS,
        )
        .into());
    }
    Ok(())
}

/// The class flags, the store's `ClassBody.class_flags`: a class with no code index entry (one defined by hand) has
/// none set; `None` for a class whose body did not decode.
fn class_flags(vm: &Vm, class: ClassId) -> Option<u32> {
    let code = vm.defs.code();
    match code.key_of(class) {
        None => Some(0),
        Some(k) => code.class(k).body.as_ref().ok().map(|b| b.class_flags),
    }
}

/// The class default object of `class` when it is resident with all its slots (read only; nothing is built).
fn built_default(vm: &Vm, class: ClassId) -> Option<ObjRef> {
    let slot_count = vm.space.classes.get_layout(class).map_or(0, |l| l.slot_count() as usize);
    vm.space.heap.handles().into_iter().find(|&o| {
        vm.space.heap.get(o).is_ok_and(|x| {
            x.class == class
                && matches!(x.origin, ow_object::heap::Origin::Default { .. })
                && x.slots.len() >= slot_count
        })
    })
}

/// Whether `o` is not loaded, failed to load, or shorter than its class layout's slot count.
fn is_unready_object(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let t = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(t.class).is_some_and(|l| t.slots.len() < l.slot_count() as usize);
    Ok(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short)
}

/// Whether `obj` is owned by `root` via its `Outer` chain (bounded at 256 links; §5.1 step 3).
/// Propagates stale handles (`VmError::Heap`) and refuses cyclic or >256-deep `Outer` chains write-free.
fn is_owned_by(vm: &Vm, obj: ObjRef, root: ObjRef) -> Result<bool, VmError> {
    let mut cursor = vm.space.heap.get(obj)?.outer;
    for _ in 0..256 {
        let Some(outer) = cursor else {
            return Ok(false);
        };
        if outer == root {
            return Ok(true);
        }
        cursor = vm.space.heap.get(outer)?.outer;
    }
    Err(VmError::Script {
        function: "new".into(),
        message: format!("Outer chain for {obj:?} exceeded 256 links (cycle or excessive depth)"),
    })
}

/// Preflight for `New` with a template (`NATIVE_VM_INTERP_EVAL_GAPS.md` §§3, 7), read only:
/// template live (`VmError::Heap`), resident (`NotPorted`), class default built (`NotPorted`), and template class equal
/// to `class` or a strict superclass of `class` (strict subclass or unrelated class -> `NotPorted`).
fn template_preflight(vm: &Vm, class: ClassId, template: ObjRef) -> Result<ObjRef, VmError> {
    let not_ported = |what: &'static str| Err(VmError::from(NotYet::not_ported(what, RECORD_EVAL_GAPS)));
    let template_class = vm.space.heap.get(template)?.class;
    if is_unready_object(vm, template)? {
        return not_ported(NEW_TEMPLATE_NOT_LOADED);
    }
    let Some(default) = built_default(vm, class) else {
        return not_ported(NEW_DEFAULT_NOT_BUILT);
    };
    if template_class != class && !vm.space.classes.is_child_of(class, template_class) {
        return not_ported(NEW_TEMPLATE_OTHER_CLASS);
    }
    Ok(default)
}

/// Checks `CLASS_PerObjectConfig` (§4.2): pure no-op unless `(CLASS_Config && at least one CPF_Config property)` or
/// `CLASS_Localized` is set; otherwise `NotPorted(NEW_CONFIG)`.
fn check_per_object_config(vm: &Vm, class: ClassId, flags: u32) -> Result<(), NotYet> {
    if flags & CLASS_PER_OBJECT_CONFIG == 0 {
        return Ok(());
    }
    if flags & CLASS_LOCALIZED != 0 {
        return Err(NotYet::not_ported(NEW_CONFIG, RECORD_EVAL_GAPS));
    }
    if flags & CLASS_CONFIG != 0 {
        let props = vm
            .space
            .classes
            .props(class)
            .map_err(|_| NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS))?;
        if props.iter().any(|(_, d)| d.flags & CPF_CONFIG != 0) {
            return Err(NotYet::not_ported(NEW_CONFIG, RECORD_EVAL_GAPS));
        }
    }
    Ok(())
}

/// Write-free preflight of `CLASS_HasComponents` and `CLASS_PerObjectConfig` (`NATIVE_VM_INTERP_EVAL_GAPS.md` §§4–5,
/// UNVERIFIED). Returns `Ok(true)` if at least one owned component or distribution needs instancing or stripping.
fn flags_preflight(
    vm: &Vm,
    class: ClassId,
    flags: u32,
    slots: &[Value],
    source_root: ObjRef,
) -> Result<bool, VmError> {
    let mut needs_instancing = false;
    if flags & CLASS_HAS_COMPONENTS != 0 {
        let mut visited = FixedHashSet::default();
        visited.insert(source_root);
        preflight_component_slots(vm, class, slots, source_root, &mut visited, 0, &mut needs_instancing)?;
    }
    check_per_object_config(vm, class, flags)?;
    Ok(needs_instancing)
}

fn preflight_component_slots(
    vm: &Vm,
    class: ClassId,
    slots: &[Value],
    source_root: ObjRef,
    visited: &mut FixedHashSet<ObjRef>,
    depth: usize,
    needs_instancing: &mut bool,
) -> Result<(), VmError> {
    let props = vm
        .space
        .classes
        .props(class)
        .map_err(|_| NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS))?;
    for (p, d) in props {
        if d.flags & CPF_NATIVE != 0 {
            continue;
        }
        for i in 0..d.array_dim.max(1) as usize {
            if let Some(idx) = (p.slot as usize).checked_add(i)
                && let Some(v) = slots.get(idx)
            {
                preflight_component_value(vm, &d.kind, v, source_root, visited, depth, needs_instancing)?;
            }
        }
    }
    Ok(())
}

fn preflight_component_value(
    vm: &Vm,
    kind: &PropKind,
    v: &Value,
    source_root: ObjRef,
    visited: &mut FixedHashSet<ObjRef>,
    depth: usize,
    needs_instancing: &mut bool,
) -> Result<(), VmError> {
    match kind {
        PropKind::Object { class } => {
            if let Value::Object(Some(obj)) = *v
                && is_component_field(vm, *class)?
                && is_owned_by(vm, obj, source_root)?
            {
                *needs_instancing = true;
                if is_unready_object(vm, obj)? {
                    return Err(NotYet::not_ported(NEW_TEMPLATE_NOT_LOADED, RECORD_EVAL_GAPS).into());
                }
                let obj_class = vm.space.heap.get(obj)?.class;
                if !is_distribution_class(vm, obj_class)? {
                    preflight_owned_subobject(vm, obj, source_root, visited, depth)?;
                }
            }
        }
        PropKind::Array(inner) => {
            for e in v.elements().unwrap_or(&[]) {
                preflight_component_value(vm, inner, e, source_root, visited, depth, needs_instancing)?;
            }
        }
        PropKind::Struct(s) => {
            let (Some(layout), Some(value)) = (vm.space.classes.struct_layout(*s), v.as_struct()) else {
                return Ok(());
            };
            for (first, d) in layout.fields() {
                if d.flags & CPF_NATIVE != 0 {
                    continue;
                }
                for i in 0..d.array_dim.max(1) as usize {
                    if let Some(idx) = (first as usize).checked_add(i)
                        && let Some(f) = value.fields.get(idx)
                    {
                        preflight_component_value(vm, &d.kind, f, source_root, visited, depth, needs_instancing)?;
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Write-free preflight for one owned subobject `src` to be instanced (mirrors `instance_owned_subobject` 1:1).
fn preflight_owned_subobject(
    vm: &Vm,
    src: ObjRef,
    source_root: ObjRef,
    visited: &mut FixedHashSet<ObjRef>,
    depth: usize,
) -> Result<(), VmError> {
    if visited.contains(&src) {
        return Ok(());
    }
    if depth >= MAX_INSTANCING_DEPTH {
        return Err(NotYet::not_ported(NEW_COMPONENT_INSTANCING, RECORD_EVAL_GAPS).into());
    }
    let (src_class, parent_outer) = {
        let o = vm.space.heap.get(src)?;
        (o.class, o.outer)
    };
    if is_unready_object(vm, src)? {
        return Err(NotYet::not_ported(NEW_TEMPLATE_NOT_LOADED, RECORD_EVAL_GAPS).into());
    }
    visited.insert(src);
    if let Some(parent_outer) = parent_outer
        && parent_outer != source_root
        && is_owned_by(vm, parent_outer, source_root)?
    {
        preflight_owned_subobject(vm, parent_outer, source_root, visited, depth + 1)?;
    }
    let Some(src_default) = built_default(vm, src_class) else {
        return Err(NotYet::not_ported(NEW_DEFAULT_NOT_BUILT, RECORD_EVAL_GAPS).into());
    };
    let Some(src_flags) = class_flags(vm, src_class) else {
        return Err(NotYet::not_ported(NEW_INSTANCING, RECORD_EVAL_GAPS).into());
    };
    check_per_object_config(vm, src_class, src_flags)?;
    let (sub_slots, _) = match would_be_slots(vm, src_class, src, src_default) {
        Ok(s) => s,
        Err(VmError::Heap(HeapError::Layout(_))) => {
            return Err(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS).into());
        }
        Err(e) => return Err(e),
    };
    if src_flags & CLASS_HAS_COMPONENTS != 0 {
        let mut nested = false;
        preflight_component_slots(vm, src_class, &sub_slots, source_root, visited, depth + 1, &mut nested)?;
    }
    Ok(())
}

/// Whether `declared`'s class chain reaches `Core.Component` (loads nothing; undefined layout -> `NotPorted`).
fn is_component_field(vm: &Vm, declared: ClassId) -> Result<bool, NotYet> {
    let mut cursor = Some(declared);
    for _ in 0..256 {
        let Some(c) = cursor else {
            return Ok(false);
        };
        let Some(layout) = vm.space.classes.get_layout(c).filter(|l| l.is_defined()) else {
            return Err(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS));
        };
        if layout.path().as_str().eq_ignore_ascii_case("Core.Component") {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Err(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS))
}

/// The new object's would-be slots from a template (`NATIVE_TOUCH_COMPONENT_TEMPLATE.md` §3.2 &
/// `NATIVE_VM_INTERP_EVAL_GAPS.md` §3.2), built before anything is written:
/// 1. start from `class`'s zero-valued slots (so fields declared strictly below a superclass template stay zeroed);
/// 2. copy every slot of `template`'s class (and its superclasses) from `template`;
/// 3. reset every transient (`PropertyDecl::TRANSIENT`) or duplicate-transient (`CPF_DUPLICATE_TRANSIENT`) property
///    of `class` from `default`;
/// 4. when `class` declares scalar `ObjectArchetype` as an object (`array_dim == 1`), set that slot to `template` and
///    return it in `overwritten` so `inherit_skipped_taints_from_template` keeps `ObjectArchetype` clean.
fn would_be_slots(
    vm: &Vm,
    class: ClassId,
    template: ObjRef,
    default: ObjRef,
) -> Result<(Vec<Value>, Option<PropId>), VmError> {
    let mut slots = vm.space.classes.zero_slots(class).map_err(HeapError::Layout)?;
    let tpl_class = vm.space.heap.get(template)?.class;
    let tpl_slots = &vm.space.heap.get(template)?.slots;
    for (p, d) in vm.space.classes.props(tpl_class).map_err(HeapError::Layout)? {
        let start = p.slot as usize;
        let end = start.saturating_add(d.array_dim.max(1) as usize);
        for s in start..end {
            if let (Some(to), Some(from)) = (slots.get_mut(s), tpl_slots.get(s)) {
                *to = from.clone();
            }
        }
    }
    let defaults = &vm.space.heap.get(default)?.slots;
    for (p, d) in vm.space.classes.props(class).map_err(HeapError::Layout)? {
        if !d.is_transient() && d.flags & CPF_DUPLICATE_TRANSIENT == 0 {
            continue;
        }
        let start = p.slot as usize;
        let end = start.saturating_add(d.array_dim.max(1) as usize);
        for s in start..end {
            if let (Some(to), Some(from)) = (slots.get_mut(s), defaults.get(s)) {
                *to = from.clone();
            }
        }
    }
    let archetype_slot = vm.space.prop(class, "ObjectArchetype").filter(|&p| {
        vm.space
            .classes
            .decl(p)
            .is_some_and(|d| d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }))
    });
    let mut overwritten = None;
    if let Some(p) = archetype_slot
        && let Some(slot) = slots.get_mut(p.slot as usize)
    {
        *slot = Value::Object(Some(template));
        overwritten = Some(p);
    }
    Ok((slots, overwritten))
}

/// Allocates `new_obj` and runs the recursive component instancing graph commit pass (§5.2) after write-free preflight.
#[allow(clippy::too_many_arguments)]
fn construct_with_instancing(
    vm: &mut Vm,
    class: ClassId,
    source_root: ObjRef,
    default: ObjRef,
    archetype: Option<ObjRef>,
    mut slots: Vec<Value>,
    overwritten: Option<PropId>,
    outer: Value,
    flags: u32,
) -> Result<ObjRef, VmError> {
    let object = vm.instantiate(class, "")?;
    let finish = (|| -> Result<(), VmError> {
        {
            let o = vm.space.heap.get_mut(object)?;
            o.archetype = archetype;
            if let Value::Object(Some(outer_ref)) = outer {
                o.outer = Some(outer_ref);
            }
            vm.space.heap.note_write();
        }
        let mut graph = FixedHashMap::default();
        graph.insert(source_root, object);
        if flags & CLASS_HAS_COMPONENTS != 0 {
            rewrite_component_slots(vm, class, &mut slots, source_root, &mut graph, 0)?;
        }
        vm.space.heap.get_mut(object)?.slots = slots;
        vm.space.heap.note_write();
        vm.defs.inherit_skipped_taints_from_template(
            &vm.space,
            object,
            class,
            source_root,
            default,
            overwritten,
        );
        Ok(())
    })();
    match finish {
        Ok(()) => Ok(object),
        Err(VmError::NotYet(n)) => Err(VmError::NotYet(n.after_partial_writes())),
        Err(e) => Err(e),
    }
}

fn rewrite_component_slots(
    vm: &mut Vm,
    class: ClassId,
    slots: &mut [Value],
    source_root: ObjRef,
    graph: &mut FixedHashMap<ObjRef, ObjRef>,
    depth: usize,
) -> Result<(), VmError> {
    let props: Vec<(usize, usize, PropKind)> = vm
        .space
        .classes
        .props(class)
        .map_err(|_| VmError::from(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS)))?
        .into_iter()
        .filter(|(_, d)| d.flags & CPF_NATIVE == 0)
        .map(|(p, d)| (p.slot as usize, d.array_dim.max(1) as usize, d.kind.clone()))
        .collect();
    for (base, dim, kind) in props {
        for i in 0..dim {
            if let Some(idx) = base.checked_add(i)
                && let Some(v) = slots.get_mut(idx)
            {
                rewrite_component_value(vm, &kind, v, source_root, graph, depth)?;
            }
        }
    }
    Ok(())
}

fn rewrite_component_value(
    vm: &mut Vm,
    kind: &PropKind,
    v: &mut Value,
    source_root: ObjRef,
    graph: &mut FixedHashMap<ObjRef, ObjRef>,
    depth: usize,
) -> Result<(), VmError> {
    match kind {
        PropKind::Object { class } => {
            if let Value::Object(Some(src)) = *v
                && is_component_field(vm, *class)?
                && is_owned_by(vm, src, source_root)?
            {
                let src_class = vm.space.heap.get(src)?.class;
                if is_distribution_class(vm, src_class)? {
                    *v = Value::Object(None);
                } else {
                    let inst = instance_owned_subobject(vm, src, source_root, graph, depth)?;
                    *v = Value::Object(Some(inst));
                }
            }
        }
        PropKind::Array(inner) => {
            if let Some(elems) = v.array_mut() {
                for e in elems.iter_mut() {
                    rewrite_component_value(vm, inner, e, source_root, graph, depth)?;
                }
            }
        }
        PropKind::Struct(s) => {
            let fields_meta: Vec<(usize, usize, PropKind)> = match vm.space.classes.struct_layout(*s) {
                Some(layout) => layout
                    .fields()
                    .filter(|(_, d)| d.flags & CPF_NATIVE == 0)
                    .map(|(first, d)| (first as usize, d.array_dim.max(1) as usize, d.kind.clone()))
                    .collect(),
                None => return Ok(()),
            };
            if let Some(sv) = v.struct_mut() {
                for (first, dim, fk) in fields_meta {
                    for i in 0..dim {
                        if let Some(idx) = first.checked_add(i)
                            && let Some(f) = sv.fields.get_mut(idx)
                        {
                            rewrite_component_value(vm, &fk, f, source_root, graph, depth)?;
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Recursively instances one owned subobject `src` into `graph`, mapping its `Outer` through `graph`.
fn instance_owned_subobject(
    vm: &mut Vm,
    src: ObjRef,
    source_root: ObjRef,
    graph: &mut FixedHashMap<ObjRef, ObjRef>,
    depth: usize,
) -> Result<ObjRef, VmError> {
    if let Some(&existing) = graph.get(&src) {
        return Ok(existing);
    }
    if depth >= MAX_INSTANCING_DEPTH {
        return Err(NotYet::not_ported(NEW_COMPONENT_INSTANCING, RECORD_EVAL_GAPS).into());
    }
    let (src_class, src_outer) = {
        let o = vm.space.heap.get(src)?;
        (o.class, o.outer)
    };
    let src_default = built_default(vm, src_class)
        .ok_or_else(|| VmError::from(NotYet::not_ported(NEW_DEFAULT_NOT_BUILT, RECORD_EVAL_GAPS)))?;
    let src_flags = class_flags(vm, src_class)
        .ok_or_else(|| VmError::from(NotYet::not_ported(NEW_INSTANCING, RECORD_EVAL_GAPS)))?;
    let (mut sub_slots, sub_overwritten) = match would_be_slots(vm, src_class, src, src_default) {
        Ok(s) => s,
        Err(VmError::Heap(HeapError::Layout(_))) => {
            return Err(NotYet::not_ported(NEW_CLASSIFY_NOT_LOADED, RECORD_EVAL_GAPS).into());
        }
        Err(e) => return Err(e),
    };
    let dest = vm.instantiate(src_class, "")?;
    {
        let o = vm.space.heap.get_mut(dest)?;
        o.archetype = Some(src);
        vm.space.heap.note_write();
    }
    // Insert before resolving `src_outer` so if `parent` also references `src` in its own component slots,
    // `graph.get(&src)` returns `dest` instead of allocating a duplicate instance.
    graph.insert(src, dest);
    let mapped_outer = match src_outer {
        Some(parent) => match graph.get(&parent).copied() {
            Some(mapped) => Some(mapped),
            None => {
                if is_owned_by(vm, parent, source_root)? {
                    Some(instance_owned_subobject(vm, parent, source_root, graph, depth + 1)?)
                } else {
                    Some(parent)
                }
            }
        },
        None => None,
    };
    {
        let o = vm.space.heap.get_mut(dest)?;
        o.outer = mapped_outer;
        vm.space.heap.note_write();
    }
    if src_flags & CLASS_HAS_COMPONENTS != 0 {
        rewrite_component_slots(vm, src_class, &mut sub_slots, source_root, graph, depth + 1)?;
    }
    vm.space.heap.get_mut(dest)?.slots = sub_slots;
    vm.space.heap.note_write();
    vm.defs.inherit_skipped_taints_from_template(
        &vm.space,
        dest,
        src_class,
        src,
        src_default,
        sub_overwritten,
    );
    Ok(dest)
}

/// Template copy fast path when no component instancing or distribution stripping is needed.
fn copy_template(
    vm: &mut Vm,
    class: ClassId,
    template: ObjRef,
    default: ObjRef,
    slots: Vec<Value>,
    overwritten: Option<PropId>,
    outer: Value,
) -> Result<ObjRef, VmError> {
    let object = vm.instantiate(class, "")?;
    let finish = (|| -> Result<(), VmError> {
        let o = vm.space.heap.get_mut(object)?;
        o.slots = slots;
        o.archetype = Some(template);
        if let Value::Object(Some(outer)) = outer {
            o.outer = Some(outer);
        }
        vm.space.heap.note_write();
        vm.defs.inherit_skipped_taints_from_template(
            &vm.space,
            object,
            class,
            template,
            default,
            overwritten,
        );
        Ok(())
    })();
    match finish {
        Ok(()) => Ok(object),
        Err(VmError::NotYet(n)) => Err(VmError::NotYet(n.after_partial_writes())),
        Err(e) => Err(e),
    }
}

fn assert(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    if !eval(vm, f, kid_at(f, e, 0)?, ctx)?.truth(&vm.space.names) {
        let line = e.words.first().copied().unwrap_or(0);
        vm.log.push(format!("Assertion failed at line {line}"));
    }
    Ok(Value::None)
}

fn not_evaluable(f: &Frame, op: u8) -> VmError {
    script_error(f.path(), format!("expression 0x{op:02x} is not evaluable"))
}

/// A `VectorConst` / `RotationConst`: the native struct's zero value with its three fields set.
fn native_const(
    vm: &Vm,
    name: &str,
    fields: [&str; 3],
    values: impl Iterator<Item = Value>,
) -> Result<Value, VmError> {
    let path = format!("Core.Object.{name}");
    let classes = &vm.space.classes;
    let layout = classes
        .struct_by_path(&path)
        .and_then(|s| classes.struct_layout(s))
        .ok_or_else(|| {
            VmError::from(NotYet::layer_absent(
                format!("the {path} struct"),
                "ow-object reflection of the Core package",
                "lane W3-INTERP (a struct is defined when a class or function that uses it loads)",
            ))
        })?;
    let mut value = layout.zero().clone();
    if let Some(s) = value.struct_mut() {
        for (field, v) in fields.iter().zip(values) {
            if let Some((first, _)) = vm.space.names.find(field).and_then(|n| layout.field(n))
                && let Some(slot) = s.fields.get_mut(first as usize)
            {
                *slot = v;
            }
        }
    }
    Ok(value)
}

/// `ObjectConst`: a class export is a class (its class reference is 0, or names `Class`); any other object is the
/// definition store's object for that reference (identity by path, `DefStore::resolve_ref`).
fn object_const(vm: &mut Vm, f: &Frame, reference: i32) -> Result<Value, VmError> {
    let package = f.code.package;
    let is_class = {
        let (code, store) = vm.defs.code_mut();
        code.resolve_ref(store, package, reference)
            .is_some_and(|(p, i)| code.class_name(store, p, i) == "Class")
    };
    if is_class {
        return Ok(Value::Class(class_at(vm, package, reference, f.path())?));
    }
    let found = vm.defs.resolve_ref(&mut vm.space, package, reference);
    vm.log.extend(vm.defs.take_log());
    found
        .map(Value::Object)
        .map_err(|e| super::load::def_error(f.path(), e))
}

/// The object a `Context` expression's member runs against (C++ `contextTarget`): a class gives its class default
/// object (`Class.default`, static calls), an object itself; anything else, and a null reference, is `None`.
pub(crate) fn context_target(
    vm: &mut Vm,
    f: &mut Frame,
    e: &Expr,
    ctx: Ctx,
) -> Result<Ctx, VmError> {
    match eval(vm, f, kid_at(f, e, 0)?, ctx)? {
        Value::Class(Some(c)) => class_default(vm, c).map(Some),
        Value::Object(o) | Value::Interface(o) => Ok(o),
        _ => Ok(None),
    }
}

/// Census only: a `Context` expression whose object was None yields a zero value; count it against the function.
pub(crate) fn note_none_context(vm: &mut Vm, f: &Frame) {
    if let Some(census) = &mut vm.census {
        *census.none_contexts.entry(f.code.path.clone()).or_insert(0) += 1;
    }
}

/// The zero value of the property `reference` names (C++ `zeroFor`): `None` for no reference or one that does not
/// type, as the C++ catches it.
pub(crate) fn zero_for(vm: &mut Vm, f: &Frame, reference: i32) -> Value {
    if reference == 0 {
        return Value::None;
    }
    let Ok(decl) = decl_at(vm, f.code.package, reference, f.path()) else {
        return Value::None;
    };
    let Ok(zero) = vm.space.classes.default_value(&decl.kind) else {
        return Value::None;
    };
    if decl.array_dim > 1 {
        let dim = usize::try_from(decl.array_dim).unwrap_or(0);
        if dim > aggregate::MAX_ARRAY_LEN {
            return Value::None;
        }
        let mut items = Vec::new();
        if items.try_reserve_exact(dim).is_err() {
            return Value::None;
        }
        items.resize(dim, zero);
        Value::array(items)
    } else {
        zero
    }
}

/// `DynamicCast` and `InterfaceCast` (one C++ case): the value when it is an object whose class is the wanted class
/// or a child of it, or implements it (`Vm::implements`, the C++ `Runtime::implements`); otherwise None. A "no"
/// through an engine-native stand-in class is `NotYet` ([`is_child`]).
fn dynamic_cast(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    let v = eval(vm, f, kid_at(f, e, 0)?, ctx)?;
    let want = class_at(vm, f.code.package, ref_at(f, e, 0)?, f.path())?;
    let (Value::Object(Some(object)) | Value::Interface(Some(object))) = v else {
        return Ok(Value::Object(None));
    };
    let Some(want) = want else {
        return Ok(Value::Object(None));
    };
    let class = vm.space.heap.get(object)?.class;
    if vm.space.classes.is_child_of(class, want) || vm.implements(class, want) {
        return Ok(v);
    }
    is_child(vm, class, want)?;
    Ok(Value::Object(None))
}

/// `class` is `want` or a child of it. Through an engine-native stand-in class (decision 2026-11-15-08) the real
/// chain is unknown, so a "no" there is `NotYet`, not `false`.
pub(crate) fn is_child(vm: &Vm, class: ClassId, want: ClassId) -> Result<bool, VmError> {
    let classes = &vm.space.classes;
    if classes.is_child_of(class, want) {
        return Ok(true);
    }
    let mut cursor = Some(class);
    let mut left = classes.len();
    while let Some(c) = cursor.filter(|_| left > 0) {
        left -= 1;
        if classes.is_native(c) {
            let path = classes
                .get_layout(c)
                .map_or_else(String::new, |l| l.path().as_str().to_string());
            return Err(NotYet::not_ported(
                format!(
                    "whether a class derives from another through the engine-native class {path}"
                ),
                "decision 2026-11-15-08 (engine-native stand-in classes)",
            )
            .into());
        }
        cursor = classes.get_layout(c).and_then(|l| l.super_class());
    }
    Ok(false)
}

/// `Object.IsA(name)` (`natives_core.rs`): whether `class` or a super class is named `name` (any case). Through an
/// engine-native stand-in class the real chain is unknown, so a "no" there is `NotYet`, not `false`.
pub(crate) fn is_a_named(vm: &Vm, class: ClassId, name: &str) -> Result<bool, VmError> {
    let classes = &vm.space.classes;
    let mut cursor = Some(class);
    let mut left = classes.len();
    while let Some(c) = cursor.filter(|_| left > 0) {
        left -= 1;
        let Some(layout) = classes.get_layout(c) else {
            break;
        };
        if layout.path().name().eq_ignore_ascii_case(name) {
            return Ok(true);
        }
        if classes.is_native(c) {
            return Err(NotYet::not_ported(
                format!(
                    "whether a class is named {name} above the engine-native class {}",
                    layout.path().as_str()
                ),
                "decision 2026-11-15-08 (engine-native stand-in classes)",
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

// ------------------------------------------------------------------------------------------------ calls

/// `callVirtual`: the function `name` as the object `ctx` sees it in its current state (or in no state, for
/// `Global.`). A call on None is logged and yields None; a name the object's class chain does not declare is a stub
/// site (`<Class>.<Name>`) whose arguments are still evaluated.
fn call_virtual(
    vm: &mut Vm,
    f: &mut Frame,
    e: &Expr,
    ctx: Ctx,
    global: bool,
) -> Result<Value, VmError> {
    let name = name_at(f, e, 0)?;
    let Some(object) = ctx else {
        vm.log.push(format!("call of {name} on a None object"));
        return Ok(Value::None);
    };
    let (class, state) = {
        let o = vm.space.heap.get(object)?;
        (o.class, if global { None } else { o.state })
    };
    match vm.find_method(class, name, state)? {
        Some(function) => call_function(vm, f, function, Some(object), e),
        None => {
            let class_name = vm
                .space
                .classes
                .get_layout(class)
                .map_or("?", |l| l.path().name())
                .to_string();
            vm.stub_site(
                &format!("{class_name}.{name}"),
                format!("UNIMPLEMENTED function {class_name}.{name}"),
            )?;
            for kid in &e.kids {
                eval(vm, f, kid, f.this)?;
            }
            Ok(Value::None)
        }
    }
}

/// `callNative`: a numbered native (an index no code package declares is a stub site, `native index <n>`, whose
/// arguments are still evaluated); `&&` and `||` skip their second operand when the first decides the result. Kept
/// small: it is on the stack while the arguments are evaluated.
fn call_native(vm: &mut Vm, f: &mut Frame, e: &Expr, ctx: Ctx) -> Result<Value, VmError> {
    match native_target(vm, e)? {
        NativeTarget::Missing => unbound_native_index(vm, f, e),
        NativeTarget::ShortCircuit(and) => short_circuit(vm, f, e, and),
        NativeTarget::Call(function) => call_function(vm, f, function, ctx, e),
    }
}

enum NativeTarget {
    Missing,
    /// `&&` (true) or `||` (false) with two operands.
    ShortCircuit(bool),
    Call(FuncId),
}

fn native_target(vm: &mut Vm, e: &Expr) -> Result<NativeTarget, VmError> {
    let Some(function) = native_by_index(vm, e.native)? else {
        return Ok(NativeTarget::Missing);
    };
    let symbol = code_of(vm, function).map(|c| c.info.friendly_name.clone());
    Ok(match symbol.as_deref() {
        Some("&&") if e.kids.len() == 2 => NativeTarget::ShortCircuit(true),
        Some("||") if e.kids.len() == 2 => NativeTarget::ShortCircuit(false),
        _ => NativeTarget::Call(function),
    })
}

fn unbound_native_index(vm: &mut Vm, f: &mut Frame, e: &Expr) -> Result<Value, VmError> {
    vm.stub_site(
        &format!("native index {}", e.native),
        format!("UNIMPLEMENTED native index {}", e.native),
    )?;
    for kid in &e.kids {
        if kid.op != op::EMPTY_PARM_VALUE {
            eval(vm, f, kid, f.this)?;
        }
    }
    Ok(Value::None)
}

fn short_circuit(vm: &mut Vm, f: &mut Frame, e: &Expr, and: bool) -> Result<Value, VmError> {
    let first = eval(vm, f, kid_at(f, e, 0)?, f.this)?.truth(&vm.space.names);
    if first != and {
        return Ok(Value::Bool(first));
    }
    let second = eval(vm, f, kid_at(f, e, 1)?, f.this)?;
    Ok(Value::Bool(second.truth(&vm.space.names)))
}

/// `bindArguments` + `invoke`: the arguments are evaluated in the caller's own context (the frame's object, not the
/// call's target: UE3's `Stack.Object` versus `Context`, UNVERIFIED), an omitted optional one is not supplied, an
/// out argument aliases its place (the callee writes the caller's storage live), surplus arguments are evaluated and
/// dropped. Out arguments were written through their aliases during the call, so nothing is copied back.
pub(crate) fn call_function(
    vm: &mut Vm,
    f: &mut Frame,
    function: FuncId,
    target: Ctx,
    e: &Expr,
) -> Result<Value, VmError> {
    let args = bind_arguments(vm, f, function, e)?;
    invoke(vm, function, target, args)
}

pub(crate) fn bind_arguments(
    vm: &mut Vm,
    f: &mut Frame,
    function: FuncId,
    e: &Expr,
) -> Result<Vec<Arg>, VmError> {
    let shape = parameter_shape(vm, function);
    let mut args = Vec::with_capacity(shape.len());
    for (i, &(out, optional)) in shape.iter().enumerate() {
        let mut arg = bind_argument(vm, f, e.kids.get(i), out, optional)?;
        if arg.supplied
            && !arg.out
            && matches!(arg.value, Value::None)
            && let Some(zero) = native_struct_zero(vm, function, i)
        {
            arg.value = zero;
        }
        args.push(arg);
    }
    for kid in e.kids.iter().skip(shape.len()) {
        eval(vm, f, kid, f.this)?;
    }
    Ok(args)
}

/// Each parameter's (out, optional).
fn parameter_shape(vm: &Vm, function: FuncId) -> Vec<(bool, bool)> {
    vm.function(function)
        .map(|d| {
            d.params
                .iter()
                .map(|p| (p.is_out(), p.is_optional()))
                .collect()
        })
        .unwrap_or_default()
}

/// The zero struct a `None` given by value to parameter `i` of native `function` becomes, when that parameter is a
/// struct (decision 2026-11-15-28, cause C). The C++ hands the native the `None` and its `comp` reads every field of a
/// value that is not a struct as 0, so the vector and rotator natives compute with a zero struct; the Rust natives take
/// a struct and leave the conversion to the interpreter (`natives_core.rs`, "Arguments"). A script callee keeps the
/// `None` in its untyped local, as the C++ does. The one Core native that reads the value whole,
/// `==(vector,vector)` / `!=(vector,vector)`, then compares a zero vector where the C++ compares `None` (unequal to a
/// zero vector there). The sweeps of the nine code packages make this conversion 4 times, none for those two natives
/// (decision 2026-11-15-28).
///
/// A native whose key [`Vm::keep_struct_none`] holds (Off only) is handed the `None` (review r1 of #638, item 2).
fn native_struct_zero(vm: &Vm, function: FuncId, i: usize) -> Option<Value> {
    let decl = vm.function(function).filter(|d| d.is_native())?;
    if decl.native_key.as_deref().is_some_and(|k| vm.keeps_struct_none(k)) {
        return None;
    }
    match &decl.params.get(i)?.kind {
        kind @ PropKind::Struct(_) => Some(vm.space.classes.zero_value(kind)),
        _ => None,
    }
}

fn bind_argument(
    vm: &mut Vm,
    f: &mut Frame,
    kid: Option<&Expr>,
    out: bool,
    optional: bool,
) -> Result<Arg, VmError> {
    let Some(kid) = kid else {
        return Ok(Arg::new(Value::None, out, false));
    };
    if kid.op == op::EMPTY_PARM_VALUE || (kid.op == op::NOTHING && optional) {
        return Ok(Arg::new(Value::None, out, false));
    }
    if !out {
        let value = eval(vm, f, kid, f.this)?;
        return Ok(Arg::new(value, false, true));
    }
    let place = lval(vm, f, kid, f.this)?;
    out_argument(vm, place)
}

fn out_argument(vm: &Vm, place: Place) -> Result<Arg, VmError> {
    let value = read(vm, &place)?;
    Ok(match place {
        // Not a storage location (the C++ scratch): the callee keeps its own copy.
        Place::Temp(_) => Arg::new(value, true, true),
        place => Arg::aliasing(value, super::Alias(place)),
    })
}

/// The call itself, once the arguments are bound.
fn invoke(vm: &mut Vm, function: FuncId, target: Ctx, args: Vec<Arg>) -> Result<Value, VmError> {
    if let Some(code) = code_of(vm, function)
        && let Some(why) = &code.failure
        && vm.function(function).is_some_and(|d| d.is_native())
    {
        return Err(script_error(
            &code.path,
            format!("cannot call {}: {why}", code.path),
        ));
    }
    if let Some(object) = target {
        let class = vm.space.heap.get(object)?.class;
        ensure_class_code(vm, class)?;
    }
    Ok(vm.call_bound(function, target, args)?.ret)
}
