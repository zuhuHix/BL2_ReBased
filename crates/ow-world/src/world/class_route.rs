//! Owner: lane FIX-PLAYER-CLASS (decision 2026-11-19-41), completed by lane IMPL-CLASS-ROUTE-GAPS (decision
//! 2026-12-05-67). AI-assisted (Claude Code, Antigravity). The two natives on the script route of the player's class,
//! implemented in `ParityMode::Off` only (registered by [`super::pawn_data::Pack`]).
//!
//! **Clean room.** Implemented strictly from `docs/verification/NATIVE_PLAYER_CLASS.md` and
//! `docs/verification/NATIVE_CLASS_ROUTE_GAPS.md` (decision `2026-12-05-65`); this lane did not read the executable.
//! **Every behavioral rule here is UNVERIFIED in the running game.**
//!
//! Zero `NotRead` stops remain in this module:
//!
//! **`GBXDefinition.GetDefinition(DefinitionClass, DefinitionName)`** (`NATIVE_CLASS_ROUTE_GAPS.md` §1):
//! - Null `DefinitionClass` or empty `DefinitionName`: returns `None`.
//! - **Step 1 (in memory, `ExactClass` false -> `IsA(DefinitionClass)`):**
//!   - Bare name (no `.`): scans live `IsA(DefinitionClass)` objects in reverse allocation order (newest first,
//!     matching UE3's hash-bucket head insertion), skipping unloaded/failed store handles; returns the first
//!     case-insensitive leaf-name match, or `None` directly on a miss (bare names cannot load from disk).
//!   - Qualified path (contains `.`): scans live `IsA(DefinitionClass)` objects with a present `Outer` (skipping
//!     top-level objects whose `Outer` is `None`, since they have no `.` in their path) in reverse allocation order;
//!     returns the first case-insensitive full-path match. Any non-top-level name match whose `path_name` is
//!     unnameable refuses with `NotYet { NotPorted }` before any load.
//! - **Steps 2–3 (definition-store load & package-load retry):** parses `DefinitionName` as an `ObjectPath` (returning
//!   `None` on parse failure); queries `DefStore::holder_class` before loading to verify `IsA(DefinitionClass)`
//!   without loading unrelated exports into the heap. Because `DefStore` already indexes all installed packages, any
//!   absent or non-`IsA` holder returns `None` cleanly.
//!
//! **`WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync(PawnDataPath, PlayerContext, Payload, Instigator, IntParam,
//! FloatParam, CallbackCustomEventName)`** (`NATIVE_CLASS_ROUTE_GAPS.md` §2):
//! 1. Bare path (no `.`): matches only live top-level objects (`Outer` is `None`) in reverse allocation order; on a
//!    miss, exact no-op returning `None` (zero loads, zero callbacks).
//! 2. Dotted path: looks up in memory via [`super::pawn_data::lookup`]; on a miss (or `NotYet`), refuses with
//!    `NotYet { NotPorted }` (asynchronous background package streaming via `LoadPackageAsync` is not ported).
//! 3. Found in memory (synchronous report): when `PlayerContext` is absent returns `None`; otherwise resolves
//!    `GearboxFramework.IStreamingDataEvent` and calls `Vm::query_interface(PlayerContext, IStreamingDataEvent)`
//!    (returning `None` cleanly when `QueryInterface` declines). Checks target residency, looks up
//!    `RunStreamingDataEvent`, validates scalar (`array_dim == 1`) parameter kinds `(name, object/interface,
//!    object/interface, int, float)` (`VmError::Script` on mismatch), and invokes `RunStreamingDataEvent(event,
//!    payload, found, int_param, float_param)` (`Instigator` is kind-checked and not passed).
//!
//! **Reference: unbound.** The C++ reference has no stand-in for either native (architecture R3).

use std::rc::Rc;

use ow_core::{NotYet, ObjectPath, ParityMode};
use ow_object::heap::{Object, Origin};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::reflect::{ClassKey, ReflectError};
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_vm::path_name::path_name;

/// The original player-class analyst note.
pub const RECORD: &str = "docs/verification/NATIVE_PLAYER_CLASS.md";
/// The follow-up gaps record closing all 11 `NotRead` stops in this module (decision `2026-12-05-65`).
pub const GAPS_RECORD: &str = "docs/verification/NATIVE_CLASS_ROUTE_GAPS.md";
/// The natives this module binds, by registry key.
pub const GET_DEFINITION: &str = "GBXDefinition.GetDefinition(class,string)";
pub const LOAD_ASYNC: &str =
    "WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync(string,object,object,object,int,float,name)";
/// Where the report goes: the interface as the installed `GearboxFramework` package declares it (with its one
/// function `RunStreamingDataEvent`; read from the package, not from native code).
pub const STREAMING_INTERFACE: &str = "GearboxFramework.IStreamingDataEvent";
const REPORT: &str = "RunStreamingDataEvent";

/// Binds both natives (the caller binds them outside Reference only).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    vm.register_native(GET_DEFINITION, Rc::new(get_definition))?;
    vm.register_native(LOAD_ASYNC, Rc::new(load_async))
}

fn not_ported(what: impl Into<String>) -> VmError {
    NotYet::not_ported(what.into(), GAPS_RECORD).into()
}

fn bad(native: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: native.to_string(),
        message: message.into(),
    }
}

/// Whether `o` is resident on the heap (not unloaded, not failed, and its class slots are built).
fn is_resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short))
}

/// Whether `o` is marked pending-kill (`destroyed` or scalar `bDeleteMe == true`; `NATIVE_CLASS_ROUTE_GAPS.md` §1.1).
/// Refuses with typed `NotRead` in `ParityMode::Off` when `bDeleteMe` was skipped (directly or inherited) on decode.
fn is_pending_kill(vm: &Vm, o: ObjRef, what: &str) -> Result<bool, VmError> {
    if !is_resident(vm, o)? {
        return Ok(false);
    }
    if vm.parity == ParityMode::Off {
        let class = vm.space.heap.get(o)?.class;
        if let Some(p) = vm.space.prop(class, "bDeleteMe")
            && vm.defs.is_skipped_or_inherited(&vm.space, o, p)
        {
            return Err(NotYet::not_read(
                format!("{what}: bDeleteMe on {} was skipped when decoded", ow_attr::eval::class_path(&vm.space, o)),
                GAPS_RECORD,
            )
            .into());
        }
    }
    Ok(crate::actors::is_destroyed(&vm.space, o)?)
}

/// Strips an optional UE3 `Class'...'` wrapper around an object path.
fn strip_class_wrapper(name: &str) -> &str {
    if let Some(rest) = name.strip_suffix('\'')
        && let Some((_, inner)) = rest.split_once('\'')
        && !inner.is_empty()
    {
        return inner;
    }
    name
}

fn text_arg(c: &NativeCall<'_>, i: usize, native: &str) -> Result<String, VmError> {
    match c.arg(i)? {
        Value::Str(s) => Ok(s.to_string()),
        other => Err(bad(
            native,
            format!("argument {i}: expected a string, got {}", other.kind_name()),
        )),
    }
}

fn object_arg(c: &NativeCall<'_>, i: usize) -> Result<Option<ObjRef>, VmError> {
    if !c.has(i) {
        return Ok(None);
    }
    match c.arg(i)? {
        Value::Object(o) | Value::Interface(o) => Ok(*o),
        other => Err(bad(
            LOAD_ASYNC,
            format!("argument {i}: expected an object, got {}", other.kind_name()),
        )),
    }
}

/// Whether `held` (a package class key from `DefStore::holder_class`) derives from `wanted_class` (`IsA`),
/// without loading any export or class code.
fn holder_is_a(vm: &Vm, held: ClassKey, wanted_class: ClassId) -> bool {
    let code = vm.defs.code();
    if let Some(wanted_key) = code.key_of(wanted_class) {
        return code.is_child_of(held, wanted_key);
    }
    let wanted_path = vm
        .space
        .classes
        .get_layout(wanted_class)
        .map(|l| l.path().as_str());
    code.super_chain(held).any(|k| {
        code.layout_id(k)
            .is_some_and(|id| vm.space.classes.is_child_of(id, wanted_class))
            || wanted_path.is_some_and(|wp| code.class(k).path.eq_ignore_ascii_case(wp))
    })
}

// GBXDefinition.GetDefinition(DefinitionClass, DefinitionName) (module documentation).
fn get_definition(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let class = match c.arg(0)? {
        Value::Class(k) => *k,
        other => {
            return Err(bad(
                GET_DEFINITION,
                format!("expected a class, got {}", other.kind_name()),
            ));
        }
    };
    let raw_name = text_arg(c, 1, GET_DEFINITION)?;
    let Some(class) = class else {
        return Ok(Value::Object(None));
    };
    if raw_name.is_empty() {
        return Ok(Value::Object(None));
    }
    let name = strip_class_wrapper(&raw_name);
    if !name.contains('.') {
        // Bare object name: in-memory ANY_PACKAGE scan of live IsA(class) objects (newest wins);
        // neither Step 2 nor Step 3 can load a bare-name GBXDefinition from disk.
        return Ok(Value::Object(in_memory_bare(c.vm, name, class)?));
    }
    // Step 1: live IsA(class) object already in memory at that qualified path.
    if let Some(o) = in_memory_qualified(c.vm, name, class)? {
        return Ok(Value::Object(Some(o)));
    }
    // Steps 2 & 3: definition-store load (pre-checking IsA via holder_class before loading any export).
    // DefStore already indexes all installed packages, so a miss or non-IsA holder returns None cleanly.
    let Ok(path) = ObjectPath::parse(name) else {
        return Ok(Value::Object(None));
    };
    let held = c.vm.defs.holder_class(&mut c.vm.space, &path);
    let log = c.vm.defs.take_log();
    c.vm.log.extend(log);
    let Some(held) = held? else {
        return Ok(Value::Object(None));
    };
    if !holder_is_a(c.vm, held, class) {
        return Ok(Value::Object(None));
    }
    let found = c.vm.defs.find(&mut c.vm.space, &path);
    let log = c.vm.defs.take_log();
    c.vm.log.extend(log);
    let Some(o) = found? else {
        return Ok(Value::Object(None));
    };
    let found_class = c.vm.space.heap.get(o)?.class;
    if c.vm.space.classes.is_child_of(found_class, class) {
        Ok(Value::Object(Some(o)))
    } else {
        Ok(Value::Object(None))
    }
}

/// Bare-name in-memory lookup (`StaticFindObject` with `ANY_PACKAGE`, `ExactClass=false`):
/// scans live, non-pending-kill `IsA(class)` instances in reverse allocation order (newest wins), skipping
/// unloaded/failed handles.
fn in_memory_bare(vm: &Vm, bare_name: &str, class: ClassId) -> Result<Option<ObjRef>, VmError> {
    let candidates: Vec<ObjRef> = vm
        .space
        .live(class)
        .filter(|&o| {
            !vm.defs.is_unloaded(&vm.space, o)
                && !vm.defs.is_failed(&vm.space, o)
                && vm
                    .space
                    .heap
                    .get(o)
                    .is_ok_and(|x| vm.space.names.text(x.name).eq_ignore_ascii_case(bare_name))
        })
        .collect();
    for o in candidates.into_iter().rev() {
        if !is_pending_kill(vm, o, GET_DEFINITION)? {
            return Ok(Some(o));
        }
    }
    Ok(None)
}

/// Whether `x` is a top-level object with no `Outer` (not a packaged export/resource or class default, which have
/// their package as their `Outer` even when `x.outer` is `None` in the heap).
fn is_top_level(x: &Object) -> bool {
    x.outer.is_none()
        && !matches!(
            x.origin,
            Origin::Export { .. } | Origin::Resource { .. } | Origin::Default { .. }
        )
}

/// Qualified-path in-memory lookup (`StaticFindObject` with `ExactClass=false`):
/// scans live, non-pending-kill `IsA(class)` instances that are not top-level (skipping top-level objects with absent
/// `Outer`, which have no `.` in their path) in reverse allocation order. A non-top-level name match whose
/// `path_name` is unnameable refuses with `NotYet { NotPorted }` before any load.
fn in_memory_qualified(vm: &mut Vm, path: &str, class: ClassId) -> Result<Option<ObjRef>, VmError> {
    let leaf = path.rsplit(['.', ':']).next().unwrap_or_default();
    let candidates: Vec<ObjRef> = vm
        .space
        .live(class)
        .filter(|&o| {
            !vm.defs.is_unloaded(&vm.space, o)
                && !vm.defs.is_failed(&vm.space, o)
                && vm.space.heap.get(o).is_ok_and(|x| {
                    !is_top_level(x) && vm.space.names.text(x.name).eq_ignore_ascii_case(leaf)
                })
        })
        .collect();
    let mut unnamed = false;
    for o in candidates.into_iter().rev() {
        if is_pending_kill(vm, o, GET_DEFINITION)? {
            continue;
        }
        match path_name(vm, o) {
            Ok(full) if full.eq_ignore_ascii_case(path) => return Ok(Some(o)),
            Ok(_) => continue,
            Err(VmError::NotYet(_)) => unnamed = true,
            Err(e) => return Err(e),
        }
    }
    if unnamed {
        return Err(not_ported(format!(
            "GBXDefinition.GetDefinition of {path}: a non-top-level object named {leaf} has an unnameable outer chain"
        )));
    }
    Ok(None)
}

/// Top-level bare-name lookup for `LoadPlayerPawnDataAsync` (`StaticFindObject` with null `InOuter`, `bAnyPackage`
/// false): matches only live, non-pending-kill top-level objects whose `Outer` is `None` (newest first), never
/// packaged objects.
fn in_memory_top_level(vm: &Vm, me: ObjRef, bare_name: &str) -> Result<Option<ObjRef>, VmError> {
    let root = if let Some(core_obj) = vm.space.classes.by_path("Core.Object") {
        core_obj
    } else {
        let mut cur = vm.space.heap.get(me)?.class;
        for _ in 0..256 {
            let Some(up) = vm.space.classes.get_layout(cur).and_then(|l| l.super_class()) else {
                break;
            };
            cur = up;
        }
        cur
    };
    let candidates: Vec<ObjRef> = vm
        .space
        .live(root)
        .filter(|&o| {
            !vm.defs.is_unloaded(&vm.space, o)
                && !vm.defs.is_failed(&vm.space, o)
                && vm.space.heap.get(o).is_ok_and(|x| {
                    is_top_level(x) && vm.space.names.text(x.name).eq_ignore_ascii_case(bare_name)
                })
        })
        .collect();
    for o in candidates.into_iter().rev() {
        if !is_pending_kill(vm, o, LOAD_ASYNC)? {
            return Ok(Some(o));
        }
    }
    Ok(None)
}

/// Resolves `GearboxFramework.IStreamingDataEvent` into a defined `ClassId` without loading class code (so a cold
/// context that does not implement it triggers zero `class_code_loads`). Tolerates a missing `GearboxFramework.upk`
/// only as undeclared (`VmError::Script`) while propagating real package load/corruption errors.
fn resolve_streaming_interface(vm: &mut Vm) -> Result<ClassId, VmError> {
    if let Some(id) = vm.space.classes.by_path(STREAMING_INTERFACE)
        && vm
            .space
            .classes
            .get_layout(id)
            .is_some_and(|l| l.is_defined())
    {
        return Ok(id);
    }
    if vm.defs.packages().root().as_os_str().is_empty() {
        return Err(bad(
            LOAD_ASYNC,
            format!("the report's interface {STREAMING_INTERFACE} is not declared"),
        ));
    }
    let (code, store) = vm.defs.code_mut();
    let key = match code.find_class(store, STREAMING_INTERFACE) {
        Ok(k) => k,
        Err(ReflectError::ClassNotFound(_))
        | Err(ReflectError::Store(ow_package::store::StoreError::PackageNotFound(_))) => {
            return Err(bad(
                LOAD_ASYNC,
                format!("the report's interface {STREAMING_INTERFACE} is not declared"),
            ));
        }
        Err(e) => {
            return Err(bad(
                LOAD_ASYNC,
                format!("loading {STREAMING_INTERFACE}: {e}"),
            ));
        }
    };
    code.define_layout(store, &mut vm.space.names, &mut vm.space.classes, key)
        .map_err(|e| bad(LOAD_ASYNC, format!("defining {STREAMING_INTERFACE}: {e}")))
}

// WillowPlayerPawnDataManager.LoadPlayerPawnDataAsync(...) (module documentation).
fn load_async(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let path = text_arg(c, 0, LOAD_ASYNC)?;
    let context = object_arg(c, 1)?;
    let payload = object_arg(c, 2)?;
    // Instigator is checked for its kind like the others, and not passed to the report (section 2.1 step 3).
    object_arg(c, 3)?;
    let int_param = match c.arg(4)? {
        Value::Int(i) => *i,
        other => {
            return Err(bad(
                LOAD_ASYNC,
                format!("IntParam holds {}", other.kind_name()),
            ));
        }
    };
    let float_param = match c.arg(5)? {
        Value::Float(f) => *f,
        other => {
            return Err(bad(
                LOAD_ASYNC,
                format!("FloatParam holds {}", other.kind_name()),
            ));
        }
    };
    let event = match c.arg(6)? {
        Value::Name(n) => *n,
        other => {
            return Err(bad(
                LOAD_ASYNC,
                format!("CallbackCustomEventName holds {}", other.kind_name()),
            ));
        }
    };
    let Some(me) = c.this else {
        return Err(bad(LOAD_ASYNC, "called without a manager"));
    };

    // Steps 1 & 2: in-memory lookup (bare path matches only top-level Outer==None objects; else no-op).
    let found = if !path.contains('.') {
        match in_memory_top_level(c.vm, me, &path)? {
            Some(o) => o,
            None => return Ok(Value::None),
        }
    } else {
        let in_mem = match super::pawn_data::lookup(c.vm, me, &path) {
            Ok(found) => found,
            Err(VmError::NotYet(_)) => None,
            Err(e) => return Err(e),
        };
        let Some(found) = in_mem else {
            return Err(not_ported(format!(
                "LoadPlayerPawnDataAsync of {path}: asynchronous background package loading (LoadPackageAsync) is not ported"
            )));
        };
        found
    };

    // Step 3: found in memory — synchronous report via QueryInterface(IStreamingDataEvent).
    let Some(context) = context else {
        return Ok(Value::None);
    };
    let streaming_iface = resolve_streaming_interface(c.vm)?;
    let Some(target) = c.vm.query_interface(context, streaming_iface)? else {
        return Ok(Value::None);
    };
    if !is_resident(c.vm, target)? {
        return Err(not_ported(
            "LoadPlayerPawnDataAsync: IStreamingDataEvent target is not resident (a load is a write)",
        ));
    }
    let (target_class, target_state) = {
        let obj = c.vm.space.heap.get(target)?;
        (obj.class, obj.state)
    };
    let loads_before = c.vm.class_code_loads();
    let writes_before = c.vm.space.heap.committed_writes();
    let f = match c.vm.find_loaded_method(target_class, REPORT, target_state) {
        Some(found) => found,
        None => match c.vm.find_method(target_class, REPORT, target_state) {
            Ok(found) => found,
            Err(VmError::NotYet(n)) if c.vm.class_code_loads() != loads_before => {
                return Err(n.after_partial_writes().into());
            }
            Err(e) => return Err(e),
        },
    };
    let Some(f) = f else {
        return Err(bad(
            LOAD_ASYNC,
            "the IStreamingDataEvent target has no RunStreamingDataEvent",
        ));
    };
    let params = c
        .vm
        .function(f)
        .map(|d| d.params.clone())
        .unwrap_or_default();
    let shape_ok = params.len() >= 5
        && params[..5].iter().all(|p| p.array_dim == 1)
        && matches!(params[0].kind, PropKind::Name)
        && matches!(
            params[1].kind,
            PropKind::Object { .. } | PropKind::Interface { .. }
        )
        && matches!(
            params[2].kind,
            PropKind::Object { .. } | PropKind::Interface { .. }
        )
        && matches!(params[3].kind, PropKind::Int)
        && matches!(params[4].kind, PropKind::Float);
    if !shape_ok {
        let kinds: Vec<(&PropKind, i32)> = params.iter().map(|p| (&p.kind, p.array_dim)).collect();
        return Err(bad(
            LOAD_ASYNC,
            format!(
                "RunStreamingDataEvent declares {kinds:?}, expected scalar (name, object/interface, object/interface, int, float)"
            ),
        ));
    }
    let obj_or_iface = |kind: &PropKind, o: Option<ObjRef>| match kind {
        PropKind::Interface { .. } => Value::Interface(o),
        _ => Value::Object(o),
    };
    let mut args = vec![
        Value::Name(event),
        obj_or_iface(&params[1].kind, payload),
        obj_or_iface(&params[2].kind, Some(found)),
        Value::Int(int_param),
        Value::Float(float_param),
    ];
    for p in &params[5..] {
        if p.array_dim != 1 {
            return Err(bad(
                LOAD_ASYNC,
                format!(
                    "RunStreamingDataEvent trailing parameter has non-scalar array_dim {}",
                    p.array_dim
                ),
            ));
        }
        args.push(checked_zero_value(c.vm, &p.kind, LOAD_ASYNC)?);
    }
    if let Err(e) = c.vm.check_call(f, args.clone()) {
        return match e {
            VmError::NotYet(n) if c.vm.class_code_loads() != loads_before => {
                Err(n.after_partial_writes().into())
            }
            other => Err(other),
        };
    }
    match c.vm.call(f, Some(target), args) {
        Ok(_) => Ok(Value::None),
        Err(VmError::NotYet(n))
            if c.vm.class_code_loads() != loads_before
                || c.vm.space.heap.committed_writes() != writes_before =>
        {
            Err(n.after_partial_writes().into())
        }
        Err(e) => Err(e),
    }
}

fn check_struct_defined(
    classes: &ow_object::layout::ClassTable,
    sid: ow_object::ids::StructId,
    seen: &mut Vec<ow_object::ids::StructId>,
) -> Result<(), String> {
    if seen.contains(&sid) {
        return Err("cyclic struct layout".to_string());
    }
    let Some(layout) = classes.struct_layout(sid) else {
        return Err("struct layout is not defined".to_string());
    };
    seen.push(sid);
    for (_, decl) in layout.fields() {
        if let PropKind::Struct(nested) = decl.kind {
            check_struct_defined(classes, nested, seen)?;
        }
    }
    seen.pop();
    Ok(())
}

fn checked_zero_value(vm: &Vm, kind: &PropKind, what: &str) -> Result<Value, VmError> {
    if let PropKind::Struct(sid) = kind {
        let mut seen = Vec::new();
        check_struct_defined(&vm.space.classes, *sid, &mut seen)
            .map_err(|e| bad(what, format!("RunStreamingDataEvent trailing parameter: {e}")))?;
    }
    Ok(vm.space.classes.zero_value(kind))
}

#[cfg(test)]
mod tests;
