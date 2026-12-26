//! Owner: lane FIX-RUN-BEHAVIORS (decision 2026-11-19-54; updated from
//! `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md`, decision `2026-12-04-48`). Running behavior lists outside the
//! kernel, in `ParityMode::Off`: `BehaviorBase.RunBehaviors`, the context resolvers its default `ApplyBehavior` and
//! `Behavior_RunBehaviorCollection` reach, `Engine.InstanceDataHelper` (`GetFirstInstanceDataObject`,
//! `GetAllInstanceDataObjects`, `GetInstanceDataState`), `GearboxFramework.GearboxAnimDefinition.OnStart` /
//! `OnServerStart`, and `SpecialMoveComponent.RunBehaviors` with its `CanPlayBehaviorData` test. AI-assisted.
//!
//! Coded from `NATIVE_RUN_BEHAVIORS.md`, `NATIVE_BEHAVIOR_CONTEXT.md`, and
//! `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` alone. No native code or analysis output was opened. **Every
//! rule is UNVERIFIED in the running game.** [`register`] binds them from [`super::natives::Pack`], in Off only:
//! under Reference the C++ has no such rule (its level-up stand-in is `ow-mission`'s, R3), so nothing changes there.
//!
//! **`BehaviorBase.RunBehaviors(out Behaviors, SelfObject, optional MyInstigatorObject, OtherEventParticipantObject,
//! EventData)`** (`NATIVE_RUN_BEHAVIORS.md` §1; `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.1):
//! - one kernel-info record for the whole call: the plain zero value of the record parameter of `ApplyBehavior`
//!   (struct defaults not applied), with only `bIsInitialRunOfThisBehavior` set; each behavior gets the record the
//!   previous one left (its `out` value);
//! - the list is walked in index order, its length read again at each step (the caller's storage, through the `out`
//!   alias); `None` entries are skipped; an empty or None list does nothing;
//! - each behavior's script `ApplyBehavior` runs with the self object, the record, the instigator, the other
//!   participant and a copy of the event data; nothing is returned.
//! - **Not a kernel thread.** An output link a behavior selects leads nowhere: each `ApplyBehavior` runs inside its own
//!   frame of the output-link collector ([`super::natives::collect`]) and the ids are dropped, so they never reach an
//!   outer behavior's list. The local `BehaviorKernelInfo` (including any `NextExecutionDelayTime` written by a
//!   behavior) is discarded after the loop returns; no wait is scheduled (`UNVERIFIED`).
//! - **Before any dispatch** (review r1 of #439): every entry the list holds is resolved and checked (its
//!   `ApplyBehavior`, that function's form, and the VM's own call-entry check with the arguments the dispatch will
//!   give, `Vm::check_call`), and the record is made. A failure there changes nothing.
//! - **After a dispatch** a failure is marked [`PARTIAL_WRITES`]: the behaviors that ran may have written state and
//!   nothing is rolled back, so the caller stops its run at that step and does not reuse the VM (the mission bridge
//!   does, `MissionScript::partial_stop`).
//! - A port error inside a behavior (a `NotYet`, an unbound native) stops the walk with that error. The game's "a
//!   behavior that fails inside its script does not stop the walk" is a script runtime warning, which the VM logs and
//!   goes past.
//!
//! **`StaticGetBehaviorContext` / `StaticGetAllBehaviorContexts`** (`NATIVE_BEHAVIOR_CONTEXT.md`;
//! `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2, §3.3): the selector picks the base object (0 self, 1
//! instigator, 2 other participant, 4 the struct's own `ContextObject`; 3 and anything else None). With no
//! `InstancedDataContextName` the base object is the one result. With a name, a base object that does not implement
//! `Engine.IInstanceData` gives nothing; one that does invokes script `GetInstanceData(DataName, out InstanceData)`
//! and, only when `GetInstanceData` returns true, scans every entry in order and appends `entry.Object` for
//! `IDT_Object`/`IDT_Actor` or `entry.ComponentData.Component` for `IDT_ActorComponent` (even when the extracted
//! reference is `None`, marking the result true once any object-bearing entry is seen; enum values resolved by name
//! from `Engine.IInstanceData.EInstanceDataType`). `StaticGetAllBehaviorContexts` appends resolved objects onto the
//! caller's existing `out array<Object> Contexts` (index 1) without clearing it first, and returns whether any entry
//! was appended. `StaticGetBehaviorContext` returns the first produced entry (which may be `None`) or `None`.
//! "Does not implement" must be proven (review r1 of #439): the interface class absent from the package set, or the
//! VM's checked query (`Vm::implements_checked`) answering no; any other lookup failure is kept.
//!
//! **`Engine.InstanceDataHelper`** (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2, `UNVERIFIED`):
//! - `GetFirstInstanceDataObject(ContextObj, DataName, optional DefaultValue)`: returns `DefaultValue` when `DataName`
//!   or `ContextObj` is missing, or `ContextObj` does not implement `Engine.IInstanceData`; otherwise invokes
//!   `GetInstanceData` and, only when it returns true and `InstanceData` is non-empty, inspects **index 0 only** and
//!   returns `Object` (`IDT_Object`/`IDT_Actor`) or `ComponentData.Component` (`IDT_ActorComponent`) even if `None`,
//!   otherwise `DefaultValue`.
//! - `GetAllInstanceDataObjects(ContextObj, DataName, out array<Object> InstanceDataObjects)`: returns false when
//!   `DataName` or `ContextObj` is missing or `ContextObj` does not implement `Engine.IInstanceData`; otherwise invokes
//!   `GetInstanceData` (ignoring its bool return), scans every entry, skips `None` references, appends non-None objects
//!   to `InstanceDataObjects` without clearing it, and returns whether any non-None object was appended.
//! - `GetInstanceDataState(InstanceDataState, DataName, out array<InstanceDataUnion> InstanceData)`: walks
//!   `InstanceDataState.Data` in index order, appends copies whose `Name == DataName` onto `InstanceData` without
//!   clearing it, and returns whether at least one matched.
//!
//! **`GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart`**
//! (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.4, `UNVERIFIED`): checks receiver's
//! `BehaviorProviderDefinition`, kernel presence, and live consumer process from `ConsumerHandle` (no-op if any is
//! absent). Preflights the consumer actor's `Actor.GeneratedEvents` (base `Engine.SequenceEvent` and
//! `GearboxFramework.SeqEvent_PopulatedActor` are no-ops; a `WillowGame.WillowSeqEvent_CustomEvent` whose `EventName`
//! matches refuses with `NotYet::LayerAbsent` for Kismet sequence activation before mutating state; any other unread
//! `SequenceEvent` subclass refuses with `NotYet::NotRead`). Then activates `OnStart` / `OnServerStart` (link id `-1`,
//! no payload) on `BehaviorProviderDefinition` for that consumer.
//!
//! **`SpecialMoveComponent.RunBehaviors(SMBehaviors)`** (`NATIVE_RUN_BEHAVIORS.md` §4;
//! `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.5, `UNVERIFIED`): nothing without an owner interface (`SMI`);
//! otherwise each entry, in order, that passes `CanPlayBehaviorData` has its `Behaviors` run by the loop above, with
//! the owner actor as self and the other arguments empty. The entries are read once at the start. Every entry's side
//! test runs, and every behavior that will run is resolved, before the first dispatch. **`CanPlayBehaviorData(Data)`**:
//! false without an owner interface; else
//! - `PlayServer` when the owner's world is not a network client (`NetMode != NM_Client`, resolved by enum name);
//! - `PlayClient` when it is;
//! - `PlayLocal` via the direct read-only native check (`Actor.GetAPawn()` + `Controller.IsLocalPlayerController()`,
//!   never invoking UnrealScript `IsLocalController`): false if the owner is not an `Engine.Pawn` subclass, false if
//!   `Pawn.Controller` is `None` or not an `Engine.PlayerController` subclass (so AI controllers like `WillowMind` are
//!   false even on authority), true iff `PlayerController.Player` is non-None and an `Engine.LocalPlayer` subclass.
//! - **What the preflight cannot know** (hub ruling, review r3 of #439): it refuses what is cheap and certain up front
//!   (the dispatch shape, the VM's call-entry check including an unbound native in Off and the body's decoding). A
//!   refusal the VM finds only inside a behavior that runs after an earlier one wrote state is the terminal
//!   [`PARTIAL_WRITES`] stop; that is the rule, not a gap.
//!
//! The flags are tried in that order.

use std::rc::Rc;

use ow_core::{DetMap, NotYet};
use ow_object::ids::{ClassId, FuncId, NameId, ObjRef, PropAddr, PropId};
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::{StructValue, Value};
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use super::natives::{INVALID_PID, Kernel, Owner, bind as bind_one, collect, consumer_pid, owner_of, process_of, provider_paths, with_provider};
use crate::provider::{BehaviorError, stock_path};

/// The record these rules come from.
pub const RECORD: &str = "NATIVE_RUN_BEHAVIORS.md";
/// The record of the context resolver.
pub const RECORD_CONTEXT: &str = "NATIVE_BEHAVIOR_CONTEXT.md";
/// The pass-2 / instance-data / anim-event / `CanPlayBehaviorData` record.
pub const RECORD_PASS2: &str = "docs/verification/NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md";

/// `BehaviorBase.RunBehaviors`.
pub const RUN_BEHAVIORS: &str = "Engine.BehaviorBase.RunBehaviors";
/// `BehaviorBase.GetBehaviorContext`.
pub const GET_CONTEXT: &str = "Engine.BehaviorBase.GetBehaviorContext";
/// `BehaviorBase.StaticGetBehaviorContext`.
pub const STATIC_CONTEXT: &str = "Engine.BehaviorBase.StaticGetBehaviorContext";
/// `BehaviorBase.StaticGetAllBehaviorContexts`.
pub const STATIC_ALL_CONTEXTS: &str = "Engine.BehaviorBase.StaticGetAllBehaviorContexts";
/// `Engine.InstanceDataHelper.GetFirstInstanceDataObject` (exact package confirmed in `Engine.upk`).
pub const FIRST_INSTANCE_DATA: [&str; 1] = [
    "Engine.InstanceDataHelper.GetFirstInstanceDataObject",
];
/// `Engine.InstanceDataHelper.GetAllInstanceDataObjects`.
pub const ALL_INSTANCE_DATA: &str = "Engine.InstanceDataHelper.GetAllInstanceDataObjects";
/// `Engine.InstanceDataHelper.GetInstanceDataState`.
pub const INSTANCE_DATA_STATE: &str = "Engine.InstanceDataHelper.GetInstanceDataState";
/// `SpecialMoveComponent.RunBehaviors`.
pub const SM_RUN_BEHAVIORS: &str = "GearboxFramework.SpecialMoveComponent.RunBehaviors";
/// `SpecialMoveComponent.CanPlayBehaviorData`.
pub const SM_CAN_PLAY: &str = "GearboxFramework.SpecialMoveComponent.CanPlayBehaviorData";
/// `GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart` (exact package confirmed in
/// `GearboxFramework.upk`).
pub const ANIM_EVENTS: [&str; 2] = [
    "GearboxFramework.GearboxAnimDefinition.OnStart",
    "GearboxFramework.GearboxAnimDefinition.OnServerStart",
];
/// Read-only `IsLocalController` query paths (`ow_combat::bleed_natives`, `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md`
/// §5.5). Retained for downstream callers/tests; `SpecialMoveComponent.CanPlayBehaviorData` no longer calls
/// `IsLocalController` and instead performs the direct read-only `PlayerController.Player is Engine.LocalPlayer` check.
pub const READ_ONLY_QUERIES: [&str; 2] = [
    "Engine.Controller.IsLocalController",
    "Engine.PlayerController.IsLocalController",
];
/// The instance-data interface (`NATIVE_BEHAVIOR_CONTEXT.md`: the Engine `IInstanceData` interface).
pub const INSTANCE_DATA_INTERFACE: &str = "Engine.IInstanceData";

/// Binds this module's natives (Off only; module documentation).
pub(crate) fn register(vm: &mut Vm) -> Result<(), VmError> {
    let binds: [(&str, NativeFn); 10] = [
        (RUN_BEHAVIORS, Rc::new(run_behaviors)),
        (STATIC_CONTEXT, Rc::new(static_context)),
        (STATIC_ALL_CONTEXTS, Rc::new(static_all_contexts)),
        (FIRST_INSTANCE_DATA[0], Rc::new(first_instance_data)),
        (ALL_INSTANCE_DATA, Rc::new(all_instance_data)),
        (INSTANCE_DATA_STATE, Rc::new(instance_data_state)),
        (SM_RUN_BEHAVIORS, Rc::new(sm_run_behaviors)),
        (SM_CAN_PLAY, Rc::new(sm_can_play)),
        (ANIM_EVENTS[0], Rc::new(anim_on_start)),
        (ANIM_EVENTS[1], Rc::new(anim_on_server_start)),
    ];
    for (path, f) in binds {
        bind_one(vm, path, f)?;
    }
    Ok(())
}

fn script(function: &str, message: impl Into<String>) -> VmError {
    VmError::Script {
        function: function.to_string(),
        message: message.into(),
    }
}

fn object_of(v: &Value) -> Option<ObjRef> {
    match v {
        Value::Object(o) | Value::Interface(o) => *o,
        _ => None,
    }
}

/// Argument `i` as an object; an omitted or absent one is None.
fn arg_object(c: &NativeCall<'_>, i: usize) -> Result<Option<ObjRef>, VmError> {
    if i >= c.arg_count() {
        return Ok(None);
    }
    Ok(object_of(c.arg(i)?))
}

/// The field `name` of struct value `v` with its declaration, or None when it is not a struct, has no such field, or
/// is a fixed-size array.
fn struct_field_with_decl<'v>(vm: &'v Vm, v: &'v Value, name: &str) -> Option<(&'v Value, &'v PropertyDecl)> {
    let s = v.as_struct()?;
    let layout = vm.space.classes.struct_layout(s.ty)?;
    let (entry, decl) = layout.field(vm.space.names.find(name)?)?;
    if decl.array_dim != 1 {
        return None;
    }
    Some((s.fields.get(usize::try_from(entry).ok()?)?, decl))
}

/// The field `name` of struct value `v`, or None when it is not a struct, has no such field, or is a fixed-size array.
fn struct_field<'v>(vm: &'v Vm, v: &'v Value, name: &str) -> Option<&'v Value> {
    struct_field_with_decl(vm, v, name).map(|(value, _)| value)
}

/// Whether `o` is resident (not an unloaded or failed store handle, defined class layout, and its slots are built).
/// Load-free.
fn is_resident(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_none_or(|l| !l.is_defined() || x.slots.len() < l.slot_count() as usize);
    Ok(!(vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short))
}

/// Refuses with `NotYet::NotRead` when `o` is not resident, without loading it.
fn require_resident(vm: &Vm, o: ObjRef, function: &str, what: &str) -> Result<(), VmError> {
    if !is_resident(vm, o)? {
        return Err(NotYet::not_read(
            format!("{function}: {what} is not loaded (a load is a write)"),
            RECORD_PASS2,
        )
        .into());
    }
    Ok(())
}

/// In `ParityMode::Off`, refuses write-free with typed `NotYet::NotRead` when property `p` on `o` (or inherited from
/// its CDO/archetype chain) was skipped during decode.
fn check_not_skipped(vm: &Vm, o: ObjRef, p: PropId, field: &str, function: &str) -> Result<(), VmError> {
    if vm.parity == ow_core::ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{function}: {}.{field} was skipped when decoded", ow_attr::eval::class_path(&vm.space, o)),
            RECORD_PASS2,
        )
        .into());
    }
    Ok(())
}

/// Whether `class` is `target_path` or a subclass, by the paths of its own layout chain (load-free). Refuses with
/// typed `NotYet::NotRead` if an unloaded or undefined class stub is reached, a cycle is detected, or the hierarchy
/// exceeds 256 steps before matching `target_path` (UNVERIFIED).
fn is_a_path_checked(vm: &Vm, class: ClassId, target_path: &str, function: &str) -> Result<bool, VmError> {
    const MAX_CLASS_DEPTH: usize = 256;
    let mut cursor = Some(class);
    let mut visited = Vec::new();
    while let Some(c) = cursor {
        if visited.contains(&c) {
            return Err(NotYet::not_read(
                format!("{function}: class hierarchy contains a cycle"),
                RECORD_PASS2,
            )
            .into());
        }
        if visited.len() >= MAX_CLASS_DEPTH {
            return Err(NotYet::not_read(
                format!("{function}: class hierarchy exceeds {MAX_CLASS_DEPTH} steps"),
                RECORD_PASS2,
            )
            .into());
        }
        visited.push(c);
        let Some(layout) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(
                format!("{function}: class hierarchy contains an unloaded class stub"),
                RECORD_PASS2,
            )
            .into());
        };
        if layout.path().as_str().eq_ignore_ascii_case(target_path) {
            return Ok(true);
        }
        if !layout.is_defined() {
            return Err(NotYet::not_read(
                format!(
                    "{function}: class {} is an undefined stub (cannot prove ancestry)",
                    layout.path().as_str()
                ),
                RECORD_PASS2,
            )
            .into());
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Looks up a scalar (`array_dim == 1`) property on `class`, returning its id and kind.
fn scalar_prop(vm: &Vm, class: ClassId, name: &str, function: &str) -> Result<Option<(PropId, PropKind)>, VmError> {
    let Some(p) = vm.space.prop(class, name) else {
        return Ok(None);
    };
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| script(function, format!("property {name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(script(function, format!("property {name} is a fixed-size array of {}", decl.array_dim)));
    }
    Ok(Some((p, decl.kind.clone())))
}

/// Reads a required scalar object or interface property on resident object `o`.
fn read_scalar_object(vm: &Vm, o: ObjRef, name: &str, function: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some((p, kind)) = scalar_prop(vm, class, name, function)? else {
        return Err(script(function, format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o))));
    };
    if !matches!(kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
        return Err(script(
            function,
            format!("{}'s {name} is {}, not an object or interface property", ow_attr::eval::class_path(&vm.space, o), kind.kind_name()),
        ));
    }
    check_not_skipped(vm, o, p, name, function)?;
    let val = vm.space.read(o, PropAddr::scalar(p))?;
    match val {
        Value::Object(r) | Value::Interface(r) => Ok(*r),
        other => Err(script(function, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn set_flag(vm: &Vm, v: &mut Value, name: &str) -> Result<(), VmError> {
    let Value::Struct(s) = v else {
        return Err(script(RUN_BEHAVIORS, "the kernel-info record is not a struct"));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| script(RUN_BEHAVIORS, "the kernel-info record has no layout"))?;
    let (entry, _) = vm
        .space
        .names
        .find(name)
        .and_then(|n| layout.field(n))
        .ok_or_else(|| script(RUN_BEHAVIORS, format!("the kernel-info record declares no {name}")))?;
    let mut fields = StructValue::clone(s);
    let at = usize::try_from(entry).map_err(|_| script(RUN_BEHAVIORS, "a field entry out of range"))?;
    let slot = fields
        .fields
        .get_mut(at)
        .ok_or_else(|| script(RUN_BEHAVIORS, "a field entry out of range"))?;
    *slot = Value::Bool(true);
    *v = Value::Struct(Rc::new(fields));
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// BehaviorBase.RunBehaviors
// ---------------------------------------------------------------------------------------------------------------

/// The text a refusal carries once a walk has dispatched a behavior (review r1 of #439, item 2): the behaviors that
/// ran may have written state, so the caller must stop the run there and not reuse its VM.
pub const PARTIAL_WRITES: &str = "stopped after partial writes";

/// What dispatching one behavior needs, resolved before anything runs: its `ApplyBehavior` and that function's
/// parameters.
struct Prepared {
    f: FuncId,
    params: Vec<PropertyDecl>,
}

/// Resolves `behavior`'s `ApplyBehavior` and checks its form (uses `find_loaded_method` fast path before loading).
fn prepare(vm: &mut Vm, behavior: ObjRef) -> Result<Prepared, VmError> {
    let (class, state) = {
        let o = vm.space.heap.get(behavior)?;
        (o.class, o.state)
    };
    let found = match vm.find_loaded_method(class, "ApplyBehavior", state) {
        Some(f) => f,
        None => vm.find_method(class, "ApplyBehavior", state)?,
    };
    let f = found.ok_or_else(|| {
        script(
            RUN_BEHAVIORS,
            format!("{} has no ApplyBehavior", ow_attr::eval::class_path(&vm.space, behavior)),
        )
    })?;
    prepared(vm, behavior, f)
}

/// [`prepare`] read-only, for the counted walk's preflight (review r2 of #808, item 2): the method found in loaded code
/// only; a class whose code is not loaded is `NotYet { NotRead }` (a load is a write), with nothing loaded.
fn prepare_read_only(vm: &Vm, behavior: ObjRef) -> Result<Prepared, VmError> {
    let (class, state) = {
        let o = vm.space.heap.get(behavior)?;
        (o.class, o.state)
    };
    let f = match vm.find_loaded_method(class, "ApplyBehavior", state) {
        None => {
            return Err(NotYet::not_read(
                format!(
                    "BehaviorBase.RunBehaviors: the code of ApplyBehavior on {} is not loaded (a load is a write)",
                    ow_attr::eval::class_path(&vm.space, behavior)
                ),
                RECORD,
            )
            .into());
        }
        Some(f) => f.ok_or_else(|| {
            script(RUN_BEHAVIORS, format!("{} has no ApplyBehavior", ow_attr::eval::class_path(&vm.space, behavior)))
        })?,
    };
    prepared(vm, behavior, f)
}

/// Recursively verifies that `struct_id` and every by-value nested `PropKind::Struct` field it contains has a defined
/// layout (with cycle and depth guards), preventing `zero_value` / `default_value` failures or panics during dispatch.
fn check_struct_defined(
    classes: &ow_object::layout::ClassTable,
    struct_id: ow_object::ids::StructId,
    visited: &mut Vec<ow_object::ids::StructId>,
) -> bool {
    check_struct_defined_inner(classes, struct_id, visited, 0)
}

fn check_struct_defined_inner(
    classes: &ow_object::layout::ClassTable,
    struct_id: ow_object::ids::StructId,
    visited: &mut Vec<ow_object::ids::StructId>,
    depth: usize,
) -> bool {
    const MAX_STRUCT_CHECK_DEPTH: usize = 64;
    if depth > MAX_STRUCT_CHECK_DEPTH {
        return false;
    }
    if visited.contains(&struct_id) {
        return true;
    }
    let Some(layout) = classes.struct_layout(struct_id) else {
        return false;
    };
    visited.push(struct_id);
    for (_, decl) in layout.fields() {
        if let PropKind::Struct(nested) = &decl.kind
            && !check_struct_defined_inner(classes, *nested, visited, depth + 1)
        {
            return false;
        }
    }
    true
}

/// The checks of `f`'s declaration shared by [`prepare`] and [`prepare_read_only`].
fn prepared(vm: &Vm, _behavior: ObjRef, f: FuncId) -> Result<Prepared, VmError> {
    let params = vm
        .function(f)
        .map(|d| d.params.clone())
        .ok_or_else(|| script(RUN_BEHAVIORS, "ApplyBehavior is not in this VM"))?;
    if params.len() < 5 {
        return Err(script(
            RUN_BEHAVIORS,
            format!("ApplyBehavior has {} parameters, the note's form has 5", params.len()),
        ));
    }
    let PropKind::Struct(record_ty) = &params[1].kind else {
        return Err(script(RUN_BEHAVIORS, "ApplyBehavior's record parameter is not a struct"));
    };
    let mut visited = Vec::new();
    if !check_struct_defined(&vm.space.classes, *record_ty, &mut visited) {
        return Err(script(RUN_BEHAVIORS, "ApplyBehavior's record parameter struct has no defined layout"));
    }
    if let PropKind::Struct(event_ty) = &params[4].kind
        && !check_struct_defined(&vm.space.classes, *event_ty, &mut visited)
    {
        return Err(script(RUN_BEHAVIORS, "ApplyBehavior's event data parameter struct has no defined layout"));
    }
    for (idx, p) in params.iter().enumerate() {
        if idx == 1 || idx == 4 {
            continue;
        }
        if let PropKind::Struct(ty) = &p.kind
            && !check_struct_defined(&vm.space.classes, *ty, &mut visited)
        {
            return Err(script(
                RUN_BEHAVIORS,
                format!("ApplyBehavior's parameter {idx} struct has no defined layout"),
            ));
        }
    }
    Ok(Prepared { f, params })
}

/// `e` without the partial-writes mark at its start (the counted walk's policy when nothing was written).
fn unmark(e: VmError) -> VmError {
    let strip = |text: &str| text.strip_prefix(ow_core::notyet::PARTIAL_WRITES_PREFIX).map(str::to_string);
    match e {
        VmError::NotYet(n) => match strip(&n.what) {
            Some(what) => NotYet::new(what, n.missing, n.record).into(),
            None => VmError::NotYet(n),
        },
        VmError::Script { function, message } => {
            let message = strip(&message).unwrap_or(message);
            VmError::Script { function, message }
        }
        other => other,
    }
}

/// A failure after a walk dispatched its first behavior, marked [`PARTIAL_WRITES`] (once, however deep the walks
/// nest).
fn partial(e: VmError) -> VmError {
    match e {
        VmError::NotYet(n) => n.after_partial_writes().into(),
        VmError::Script { function, message } => VmError::Script {
            function,
            message: ow_core::notyet::mark_partial_writes(&message),
        },
        other => other,
    }
}

/// The arguments every behavior of one walk gets.
struct Walk {
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
    other: Option<ObjRef>,
    /// The event data, or None when the caller gave none (the parameter's zero value is used).
    event_data: Option<Value>,
    /// The shared record, made before the first dispatch ([`Walk::start`]).
    record: Option<Value>,
    /// Whether a behavior has been dispatched: from then on a failure is [`partial`].
    begun: bool,
    /// The write-aware policy ([`run_behaviors_counted`]): the counters (heap writes, random draws, load transitions)
    /// at the walk's start; a failure is then [`partial`] only when one of them moved. None: the native's own policy,
    /// partial from the first dispatch.
    counted: Option<(u64, u64, u64, u64)>,
}

fn counters(vm: &Vm) -> (u64, u64, u64, u64) {
    (vm.space.heap.committed_writes(), vm.rng.draws(), vm.defs.load_transitions(), vm.class_code_loads())
}

impl Walk {
    fn new(self_object: Option<ObjRef>, instigator: Option<ObjRef>, other: Option<ObjRef>, event_data: Option<Value>) -> Self {
        Walk { self_object, instigator, other, event_data, record: None, begun: false, counted: None }
    }

    /// `e` as this walk's policy marks it after a dispatch began: [`partial`] under the native's policy; under the
    /// write-aware one only when a counted write happened since the walk's start.
    fn fail(&self, vm: &Vm, e: VmError) -> VmError {
        match self.counted {
            // Recomputed from the real counters (review r2 of #808, item 3): with none moved, a prefix a nested walk
            // added is removed.
            Some(start) if counters(vm) == start => unmark(e),
            Some(_) => partial(e),
            None if self.begun => partial(e),
            None => e,
        }
    }

    /// The shared record, from `first`'s record parameter: its plain zero value (every field zero, struct defaults
    /// not applied: review r1 of #439, item 5) with only `bIsInitialRunOfThisBehavior` set.
    fn start(&mut self, vm: &Vm, first: &Prepared) -> Result<(), VmError> {
        let mut record = vm.space.classes.zero_value(&first.params[1].kind);
        set_flag(vm, &mut record, "bIsInitialRunOfThisBehavior")?;
        self.record = Some(record);
        Ok(())
    }

    /// Runs `behavior`'s script `ApplyBehavior` with this walk's arguments and keeps the record it leaves. A failure
    /// from here on is [`partial`].
    fn dispatch(&mut self, vm: &mut Vm, behavior: ObjRef, p: &Prepared) -> Result<(), VmError> {
        if self.record.is_none() {
            self.start(vm, p).map_err(|e| self.fail(vm, e))?;
        }
        self.begun = true;
        self.run(vm, behavior, p).map_err(|e| self.fail(vm, e))
    }

    /// The arguments of `p`'s `ApplyBehavior` for this walk now.
    fn args(&self, vm: &Vm, p: &Prepared) -> Vec<Value> {
        let event = match &self.event_data {
            Some(v) => v.clone(),
            None => vm.space.classes.zero_value(&p.params[4].kind),
        };
        vec![
            Value::Object(self.self_object),
            self.record.clone().unwrap_or(Value::None),
            Value::Object(self.instigator),
            Value::Object(self.other),
            event,
        ]
    }

    fn run(&mut self, vm: &mut Vm, behavior: ObjRef, p: &Prepared) -> Result<(), VmError> {
        let args = self.args(vm, p);
        // A frame of its own: the output links the behavior selects lead nowhere (module documentation).
        let f = p.f;
        let (ran, _dropped) = collect(vm, |vm| vm.call(f, Some(behavior), args))?;
        let ran = ran?;
        if let Some(record) = ran.outs.get(1) {
            self.record = Some(record.clone());
        }
        // Native BehaviorBase.RunBehaviors passes the updated BehaviorKernelInfo to subsequent behaviors in the same
        // list and discards it after the loop; NextExecutionDelayTime is never read or scheduled (UNVERIFIED,
        // NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md §3.1).
        Ok(())
    }

    /// Read-only, write-free, load-free preflight over `behaviors` before any dispatch (review r1 of #439, item 2a;
    /// review r2 of #808, item 2): verifies the behavior kernel service is installed/unborrowed when `behaviors` is
    /// non-empty, resolves each behavior's `ApplyBehavior` from loaded code only, builds the kernel-info record, and
    /// runs `Vm::check_call` with the exact arguments the walk will pass.
    fn preflight_read_only(&mut self, vm: &Vm, behaviors: &[ObjRef]) -> Result<(), VmError> {
        if !behaviors.is_empty() {
            super::natives::check_kernel(vm)?;
        }
        for (i, &b) in behaviors.iter().enumerate() {
            let p = prepare_read_only(vm, b)?;
            if i == 0 && self.record.is_none() {
                self.start(vm, &p)?;
            }
            let args = self.args(vm, &p);
            vm.check_call(p.f, args)?;
        }
        Ok(())
    }

    /// Preflight over `behaviors` before any dispatch (review r1 of #439, item 2a): every one's `ApplyBehavior` is
    /// resolved and checked, and the record is made.
    fn preflight(&mut self, vm: &mut Vm, behaviors: &[ObjRef]) -> Result<(), VmError> {
        if self.counted.is_some() {
            return self.preflight_read_only(vm, behaviors);
        }
        if !behaviors.is_empty() {
            super::natives::check_kernel(vm)?;
        }
        for (i, &b) in behaviors.iter().enumerate() {
            let p = prepare(vm, b)?;
            if i == 0 && self.record.is_none() {
                self.start(vm, &p)?;
            }
            // The VM's own call-entry check, with the arguments the dispatch will give (review r2 of #439, item 3):
            // a call the entry would refuse is refused here, before any behavior ran.
            let args = self.args(vm, &p);
            vm.check_call(p.f, args)?;
        }
        Ok(())
    }
}

/// The behaviors `list` holds now (None entries left out).
fn entries_of(list: &Value, function: &str) -> Result<Vec<ObjRef>, VmError> {
    match list {
        Value::Array(items) => Ok(items.iter().filter_map(object_of).collect()),
        Value::None => Ok(Vec::new()),
        other => Err(script(function, format!("Behaviors holds {}, not an array", other.kind_name()))),
    }
}

/// Strictly write-free, load-free, dispatch-free preflight matching [`run_behaviors_counted`]: validates `behaviors`,
/// resolves each non-None behavior's `ApplyBehavior` from loaded code only (`NotRead` if unloaded), checks its
/// 5-parameter form and kernel-info record (`bIsInitialRunOfThisBehavior`, `NextExecutionDelayTime`), and runs
/// `Vm::check_call` with the exact dispatch arguments before any caller writes state.
pub fn preflight_run_behaviors_counted(
    vm: &Vm,
    behaviors: &Value,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
) -> Result<(), VmError> {
    let mut walk = Walk::new(self_object, instigator, None, None);
    walk.counted = Some(counters(vm));
    let now = entries_of(behaviors, RUN_BEHAVIORS)?;
    walk.preflight_read_only(vm, &now)
}

/// `BehaviorBase.RunBehaviors(behaviors, self_object, instigator)` for a native caller that must not report a refusal
/// as a partial write unless one happened (lane IMPL-COMBAT-MUSIC-AND-AFTER, review of #808, item 1:
/// `ApplyGradeCustomizations`' spawn customisations): the native's preflight and walk over a copy of the list, with
/// the write-aware policy (a refusal is prefixed only after a counted write: a heap write, a random draw or a load
/// transition since the walk began). The list is a copy, so a behaviour that changes the source array does not change
/// this walk (the native rereads its argument).
pub fn run_behaviors_counted(
    vm: &mut Vm,
    behaviors: &Value,
    self_object: Option<ObjRef>,
    instigator: Option<ObjRef>,
) -> Result<(), VmError> {
    let mut walk = Walk::new(self_object, instigator, None, None);
    walk.counted = Some(counters(vm));
    let now = entries_of(behaviors, RUN_BEHAVIORS)?;
    walk.preflight(vm, &now)?;
    for behavior in now {
        let p = prepare(vm, behavior).map_err(|e| walk.fail(vm, e))?;
        walk.dispatch(vm, behavior, &p)?;
    }
    Ok(())
}

fn run_behaviors(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    // An omitted event data arrives as no value: the parameter's zero value is used instead.
    let event_data = if c.arg_count() > 4 { Some(c.arg(4)?.clone()).filter(|v| matches!(v, Value::Struct(_))) } else { None };
    let mut walk = Walk::new(arg_object(c, 1)?, arg_object(c, 2)?, arg_object(c, 3)?, event_data);
    let now = entries_of(c.arg(0)?, RUN_BEHAVIORS)?;
    walk.preflight(c.vm, &now)?;
    let mut i = 0usize;
    loop {
        // The length is read again at every step: a behavior that changes the list changes the walk.
        let entry = match c.arg(0)? {
            Value::Array(items) => match items.get(i) {
                Some(v) => object_of(v),
                None => break,
            },
            Value::None => break,
            other => {
                let e = script(RUN_BEHAVIORS, format!("Behaviors holds {}, not an array", other.kind_name()));
                return Err(if walk.begun { partial(e) } else { e });
            }
        };
        i += 1;
        if let Some(behavior) = entry {
            let p = prepare(c.vm, behavior).map_err(|e| if walk.begun { partial(e) } else { e })?;
            walk.dispatch(c.vm, behavior, &p)?;
        }
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// The context resolvers and Engine.InstanceDataHelper
// ---------------------------------------------------------------------------------------------------------------

/// Result of extracting an object reference from one `Engine.IInstanceData.InstanceDataUnion` entry.
enum ExtractedObject {
    /// Entry `Type` is `IDT_Object`, `IDT_Actor`, or `IDT_ActorComponent`; holds the extracted reference (may be None).
    Object(Option<ObjRef>),
    /// Entry `Type` is another `EInstanceDataType` value (or outside the enum): not an object-bearing entry.
    NonObject,
}

/// Extracts an object reference from one `InstanceDataUnion` entry (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md`
/// §3.2, UNVERIFIED). Resolves `IDT_Object`, `IDT_ActorComponent`, and `IDT_Actor` by name from the `Type` field's
/// `EInstanceDataType` enum (never hardcoded constants).
fn extract_instance_data_object(vm: &Vm, function: &str, entry: &Value) -> Result<ExtractedObject, VmError> {
    let Some((type_val, type_decl)) = struct_field_with_decl(vm, entry, "Type") else {
        return Err(script(function, "InstanceDataUnion has no scalar Type field"));
    };
    let Value::Byte(type_byte) = *type_val else {
        return Err(script(function, format!("InstanceDataUnion.Type holds {}, not a byte", type_val.kind_name())));
    };
    let PropKind::Byte { enum_: Some(enum_id) } = type_decl.kind else {
        return Err(NotYet::not_read(
            format!("{function}: InstanceDataUnion.Type is not declared with its EInstanceDataType enum"),
            RECORD_PASS2,
        )
        .into());
    };
    let Some(layout) = vm.space.classes.enum_layout(enum_id) else {
        return Err(NotYet::not_read(
            format!("{function}: InstanceDataUnion.Type enum has no layout"),
            RECORD_PASS2,
        )
        .into());
    };
    let has_name = |wanted: &str| {
        layout.values().iter().any(|v| vm.space.names.text(*v).eq_ignore_ascii_case(wanted))
    };
    if !has_name("IDT_Object") || !has_name("IDT_ActorComponent") || !has_name("IDT_Actor") {
        return Err(NotYet::not_read(
            format!("{function}: EInstanceDataType enum is missing IDT_Object, IDT_ActorComponent, or IDT_Actor"),
            RECORD_PASS2,
        )
        .into());
    }
    let Some(variant_id) = layout.values().get(usize::from(type_byte)) else {
        return Ok(ExtractedObject::NonObject);
    };
    let variant = vm.space.names.text(*variant_id);
    if variant.eq_ignore_ascii_case("IDT_Object") || variant.eq_ignore_ascii_case("IDT_Actor") {
        let Some((obj_val, obj_decl)) = struct_field_with_decl(vm, entry, "Object") else {
            return Err(script(function, "InstanceDataUnion has no scalar Object field"));
        };
        if !matches!(obj_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
            return Err(script(
                function,
                format!("InstanceDataUnion.Object is {}, not an object property", obj_decl.kind.kind_name()),
            ));
        }
        return match obj_val {
            Value::Object(o) | Value::Interface(o) => Ok(ExtractedObject::Object(*o)),
            other => Err(script(function, format!("InstanceDataUnion.Object holds {}, not an object", other.kind_name()))),
        };
    }
    if variant.eq_ignore_ascii_case("IDT_ActorComponent") {
        let Some((comp_data_val, comp_data_decl)) = struct_field_with_decl(vm, entry, "ComponentData") else {
            return Err(script(function, "InstanceDataUnion has no scalar ComponentData field"));
        };
        if !matches!(comp_data_decl.kind, PropKind::Struct(_)) {
            return Err(script(
                function,
                format!(
                    "InstanceDataUnion.ComponentData is {}, not a struct property",
                    comp_data_decl.kind.kind_name()
                ),
            ));
        }
        let Some((comp_val, comp_decl)) = struct_field_with_decl(vm, comp_data_val, "Component") else {
            return Err(script(function, "ComponentData has no scalar Component field"));
        };
        if !matches!(comp_decl.kind, PropKind::Object { .. } | PropKind::Interface { .. }) {
            return Err(script(
                function,
                format!("ComponentData.Component is {}, not an object property", comp_decl.kind.kind_name()),
            ));
        }
        return match comp_val {
            Value::Object(o) | Value::Interface(o) => Ok(ExtractedObject::Object(*o)),
            other => Err(script(function, format!("ComponentData.Component holds {}, not an object", other.kind_name()))),
        };
    }
    Ok(ExtractedObject::NonObject)
}

/// Returns `Some(name_id)` when `v` is a non-None, non-empty `Value::Name`.
fn non_empty_name(vm: &Vm, v: &Value) -> Option<NameId> {
    let Value::Name(n) = *v else {
        return None;
    };
    let t = vm.space.names.text(n);
    if t.is_empty() || t.eq_ignore_ascii_case("None") { None } else { Some(n) }
}

/// Calls `Engine.IInstanceData.GetInstanceData(DataName, out InstanceData)` on resident `target` and returns
/// `(bool_return, out_entries, mutated)` (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2, UNVERIFIED).
/// Preflights residency, method signature (using `find_loaded_method` before cold load), and `vm.check_call` before
/// invoking; marks any post-write or post-load failure as partial relative to `before`.
fn query_instance_data(
    vm: &mut Vm,
    function: &str,
    target: ObjRef,
    data_name: NameId,
    before: (u64, u64, u64, u64),
) -> Result<(bool, Vec<Value>, bool), VmError> {
    let mark = |vm: &Vm, e: VmError| if counters(vm) != before { partial(e) } else { e };
    require_resident(vm, target, function, "instance-data target").map_err(|e| mark(vm, e))?;
    let (class, state) = {
        let o = vm.space.heap.get(target).map_err(|e| mark(vm, e.into()))?;
        (o.class, o.state)
    };
    let found = match vm.find_loaded_method(class, "GetInstanceData", state) {
        Some(f) => f,
        None => vm.find_method(class, "GetInstanceData", state).map_err(|e| mark(vm, e))?,
    };
    let f = found.ok_or_else(|| {
        mark(
            vm,
            script(
                function,
                format!(
                    "{} implements Engine.IInstanceData but has no GetInstanceData",
                    ow_attr::eval::class_path(&vm.space, target)
                ),
            ),
        )
    })?;
    let params = vm
        .function(f)
        .map(|d| d.params.clone())
        .ok_or_else(|| mark(vm, script(function, "GetInstanceData is not in this VM")))?;
    if params.len() < 2
        || params[0].array_dim != 1
        || !matches!(params[0].kind, PropKind::Name)
        || params[1].array_dim != 1
        || !matches!(params[1].kind, PropKind::Array(_))
        || !params[1].is_out()
    {
        return Err(mark(
            vm,
            script(
                function,
                "GetInstanceData must take (name DataName, out array<InstanceDataUnion> InstanceData)",
            ),
        ));
    }
    let args = vec![Value::Name(data_name), Value::Array(Rc::new(Vec::new()))];
    vm.check_call(f, args.clone()).map_err(|e| mark(vm, e))?;
    let ran = vm.call(f, Some(target), args).map_err(|e| mark(vm, e))?;
    let mutated = counters(vm) != before;
    let ok = matches!(ran.ret, Value::Bool(true));
    let entries = match ran.outs.get(1) {
        Some(Value::Array(items)) => items.as_ref().clone(),
        Some(Value::None) | None => Vec::new(),
        Some(other) => {
            let e = script(function, format!("GetInstanceData out InstanceData holds {}, not an array", other.kind_name()));
            return Err(if mutated { partial(e) } else { e });
        }
    };
    Ok((ok, entries, mutated))
}

/// What the resolver gives for `data` and the three objects (`NATIVE_BEHAVIOR_CONTEXT.md`,
/// `NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2, UNVERIFIED). Returns `(results, mutated)` where each entry
/// in `results` is an `Option<ObjRef>` (named `IInstanceData` entries with `IDT_Object`/`IDT_Actor`/`IDT_ActorComponent`
/// keep `None` references per §3.2).
fn resolve(
    vm: &mut Vm,
    function: &str,
    data: &Value,
    objects: [Option<ObjRef>; 3],
) -> Result<(Vec<Option<ObjRef>>, bool), VmError> {
    let selector = match struct_field(vm, data, "BehaviorContext") {
        Some(Value::Byte(b)) => i32::from(*b),
        Some(Value::Int(i)) => *i,
        _ => return Err(script(function, "the context data has no BehaviorContext byte")),
    };
    let base = match selector {
        0 => objects[0],
        1 => objects[1],
        2 => objects[2],
        4 => struct_field(vm, data, "ContextObject").and_then(object_of),
        _ => None,
    };
    let data_name = struct_field(vm, data, "InstancedDataContextName").and_then(|v| non_empty_name(vm, v));
    let Some(base) = base else {
        return Ok((Vec::new(), false));
    };
    vm.space.heap.get(base)?;
    let Some(data_name) = data_name else {
        return Ok((vec![Some(base)], false));
    };
    let before = counters(vm);
    if !implements_instance_data(vm, base).map_err(|e| if counters(vm) != before { partial(e) } else { e })? {
        return Ok((Vec::new(), counters(vm) != before));
    }
    let (ok, entries, mutated) = query_instance_data(vm, function, base, data_name, before)?;
    if !ok {
        return Ok((Vec::new(), mutated));
    }
    let mut out = Vec::new();
    for entry in &entries {
        let extracted = extract_instance_data_object(vm, function, entry)
            .map_err(|e| if mutated { partial(e) } else { e })?;
        if let ExtractedObject::Object(obj) = extracted {
            out.push(obj);
        }
    }
    Ok((out, mutated))
}

/// Whether `o` implements `Engine.IInstanceData` (review r1 of #439, item 3): false only when the interface class is
/// absent from the package set, or when the checked query proves the "no"; any other lookup failure is kept.
fn implements_instance_data(vm: &mut Vm, o: ObjRef) -> Result<bool, VmError> {
    let Some(iface) = vm.find_class_if_present(INSTANCE_DATA_INTERFACE)? else {
        return Ok(false);
    };
    let class = vm.space.heap.get(o)?.class;
    vm.implements_checked(class, iface)
}

fn get_context(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let data = c.arg(0)?.clone();
    let objects = [arg_object(c, 1)?, arg_object(c, 2)?, arg_object(c, 3)?];
    let (found, _mutated) = resolve(c.vm, GET_CONTEXT, &data, objects)?;
    Ok(Value::Object(found.first().copied().flatten()))
}

/// Marker service noting [`register_get_behavior_context`] already bound `Engine.BehaviorBase.GetBehaviorContext` on
/// this Off VM, keeping repeated calls from combat setup and `ow-mission`'s `bind_use` idempotent with zero native
/// shadows while leaving `ParityMode::Reference` untouched.
#[derive(Debug, Clone, Copy, Default)]
struct GetContextBound;

/// Resolves `path` without masking real package load/corruption errors (matching `ow-combat/src/dialog_templates.rs`):
/// - empty package root: `find_function_if_any(path)?`;
/// - non-empty root: check `store.load(<pkg>)` first — if `PackageNotFound`, still find manually declared in-memory
///   functions and cleanly return `Ok(None)` when absent; if present, `find_function_if_any(path)?`; any other
///   `StoreError` (e.g. corrupt package) propagates verbatim.
fn find_optional_function_if_any(vm: &mut Vm, path: &str) -> Result<Option<ow_object::ids::FuncId>, VmError> {
    if vm.defs.packages().root().as_os_str().is_empty() {
        return vm.find_function_if_any(path);
    }
    let pkg_name = path.split('.').next().unwrap_or("");
    let pkg = ow_core::PackageName::parse(pkg_name).map_err(|e| VmError::Script {
        function: path.to_string(),
        message: format!("invalid package name: {e}"),
    })?;
    let pkg_present = {
        let (_, store) = vm.defs.code_mut();
        match store.load(&pkg) {
            Ok(_) => true,
            Err(ow_package::store::StoreError::PackageNotFound(_)) => false,
            Err(e) => {
                return Err(VmError::Script {
                    function: path.to_string(),
                    message: format!("{e}"),
                });
            }
        }
    };
    if pkg_present {
        vm.find_function_if_any(path)
    } else {
        match vm.find_function_if_any(path) {
            Ok(found) => Ok(found),
            Err(_) => Ok(None),
        }
    }
}

/// Binds `Engine.BehaviorBase.GetBehaviorContext` in `ParityMode::Off` to the kernel resolver [`get_context`]
/// (keep-existing for optional combat callers, idempotent via [`GetContextBound`] installed ONLY when this function
/// actually binds [`get_context`], zero native shadows; no-op in `ParityMode::Reference`).
pub fn register_get_behavior_context(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off || vm.service::<GetContextBound>().is_some() {
        return Ok(());
    }
    let Some(id) = find_optional_function_if_any(vm, GET_CONTEXT)? else {
        return Ok(());
    };
    if !vm.function(id).is_some_and(|d| d.is_native()) {
        return Ok(());
    }
    if !vm.is_bound(id) {
        vm.register_native_for(id, Rc::new(get_context))?;
        vm.add_service(GetContextBound)?;
    }
    Ok(())
}

/// Requires `Engine.BehaviorBase.GetBehaviorContext` to be bound to the kernel resolver [`get_context`] in
/// `ParityMode::Off` (used by `ow-mission`'s `bind_use`): succeeds idempotently when [`GetContextBound`] is already
/// installed by the kernel; otherwise binds via `Vm::register_native_for` so a foreign prebinding or missing function
/// returns a registration/lookup error instead of silently accepting a foreign implementation.
pub fn require_get_behavior_context(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Err(VmError::Registration {
            key: GET_CONTEXT.to_string(),
            reason: "require_get_behavior_context is Off-only",
        });
    }
    if vm.service::<GetContextBound>().is_some() {
        return Ok(());
    }
    let id = vm.find_function(GET_CONTEXT)?;
    vm.register_native_for(id, Rc::new(get_context))?;
    vm.add_service(GetContextBound)?;
    Ok(())
}

fn static_context(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let data = c.arg(1)?.clone();
    let objects = [arg_object(c, 2)?, arg_object(c, 3)?, arg_object(c, 4)?];
    let (found, _mutated) = resolve(c.vm, STATIC_CONTEXT, &data, objects)?;
    Ok(Value::Object(found.first().copied().flatten()))
}

fn static_all_contexts(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    // Engine.upk parameter order (BehaviorBase.StaticGetAllBehaviorContexts and BehaviorBase.ApplyBehavior):
    // 0: DebugCaller, 1: out array<Object> Contexts, 2: ContextData,
    // 3: SelfObject, 4: MyInstigatorObject, 5: OtherEventParticipantObject, 6: optional EventData.
    const CONTEXTS: usize = 1;
    const CONTEXT_DATA: usize = 2;
    if c.arg_count() <= CONTEXTS {
        return Err(script(STATIC_ALL_CONTEXTS, "no Contexts out parameter"));
    }
    let existing = match c.arg(CONTEXTS)? {
        Value::Array(a) => a.as_ref().clone(),
        other => {
            return Err(script(
                STATIC_ALL_CONTEXTS,
                format!("Contexts holds {}, not an array", other.kind_name()),
            ));
        }
    };
    // Preflight out-parameter writability before resolve (which may query Engine.IInstanceData).
    let preflight_val = Value::Array(Rc::new(existing.clone()));
    c.check_out(CONTEXTS, &preflight_val)?;
    let data = c.arg(CONTEXT_DATA)?.clone();
    let objects = [arg_object(c, 3)?, arg_object(c, 4)?, arg_object(c, 5)?];
    let (found, mutated) = resolve(c.vm, STATIC_ALL_CONTEXTS, &data, objects)?;
    let any = !found.is_empty();
    let mut out = existing;
    out.extend(found.into_iter().map(Value::Object));
    let array = Value::Array(Rc::new(out));
    c.check_out(CONTEXTS, &array).map_err(|e| if mutated { partial(e) } else { e })?;
    c.set_out(CONTEXTS, array).map_err(|e| if mutated { partial(e) } else { e })?;
    Ok(Value::Bool(any))
}

fn first_instance_data(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let default = if c.arg_count() > 2 {
        match c.arg(2)? {
            Value::Object(o) | Value::Interface(o) => Value::Object(*o),
            Value::None => Value::Object(None),
            other => {
                return Err(script(
                    FIRST_INSTANCE_DATA[0],
                    format!("DefaultValue holds {}, not an object", other.kind_name()),
                ));
            }
        }
    } else {
        Value::Object(None)
    };
    let context = arg_object(c, 0)?;
    let data_name = non_empty_name(c.vm, c.arg(1)?);
    let (Some(context), Some(data_name)) = (context, data_name) else {
        return Ok(default);
    };
    let before = counters(c.vm);
    if !implements_instance_data(c.vm, context).map_err(|e| if counters(c.vm) != before { partial(e) } else { e })? {
        return Ok(default);
    }
    let (ok, entries, mutated) = query_instance_data(c.vm, FIRST_INSTANCE_DATA[0], context, data_name, before)?;
    if !ok {
        return Ok(default);
    }
    let Some(first) = entries.first() else {
        return Ok(default);
    };
    // Inspect index 0 only (NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md §3.2, UNVERIFIED): even a None object
    // reference on IDT_Object / IDT_Actor / IDT_ActorComponent replaces DefaultValue; a non-object entry returns
    // DefaultValue without scanning later entries.
    match extract_instance_data_object(c.vm, FIRST_INSTANCE_DATA[0], first)
        .map_err(|e| if mutated { partial(e) } else { e })?
    {
        ExtractedObject::Object(obj) => Ok(Value::Object(obj)),
        ExtractedObject::NonObject => Ok(default),
    }
}

/// `Engine.InstanceDataHelper.GetAllInstanceDataObjects(ContextObj, DataName, out array<Object> InstanceDataObjects)`
/// (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2, UNVERIFIED).
fn all_instance_data(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const OUT_OBJECTS: usize = 2;
    if c.arg_count() <= OUT_OBJECTS {
        return Err(script(ALL_INSTANCE_DATA, "no InstanceDataObjects out parameter"));
    }
    let existing = match c.arg(OUT_OBJECTS)? {
        Value::Array(a) => a.as_ref().clone(),
        other => {
            return Err(script(
                ALL_INSTANCE_DATA,
                format!("InstanceDataObjects holds {}, not an array", other.kind_name()),
            ));
        }
    };
    // Preflight out-parameter writability before invoking script GetInstanceData.
    let preflight_val = Value::Array(Rc::new(existing.clone()));
    c.check_out(OUT_OBJECTS, &preflight_val)?;
    let context = arg_object(c, 0)?;
    let data_name = non_empty_name(c.vm, c.arg(1)?);
    let (Some(context), Some(data_name)) = (context, data_name) else {
        return Ok(Value::Bool(false));
    };
    let before = counters(c.vm);
    if !implements_instance_data(c.vm, context).map_err(|e| if counters(c.vm) != before { partial(e) } else { e })? {
        return Ok(Value::Bool(false));
    }
    // Ignores GetInstanceData's bool return value, skips None references, and appends onto existing entries (§3.2).
    let (_ignored_ok, entries, mutated) = query_instance_data(c.vm, ALL_INSTANCE_DATA, context, data_name, before)?;
    let mut out = existing;
    let mut appended = false;
    for entry in &entries {
        let extracted = extract_instance_data_object(c.vm, ALL_INSTANCE_DATA, entry)
            .map_err(|e| if mutated { partial(e) } else { e })?;
        if let ExtractedObject::Object(Some(obj)) = extracted {
            out.push(Value::Object(Some(obj)));
            appended = true;
        }
    }
    if appended {
        let array = Value::Array(Rc::new(out));
        c.check_out(OUT_OBJECTS, &array).map_err(|e| if mutated { partial(e) } else { e })?;
        c.set_out(OUT_OBJECTS, array).map_err(|e| if mutated { partial(e) } else { e })?;
    }
    Ok(Value::Bool(appended))
}

/// `Engine.InstanceDataHelper.GetInstanceDataState(InstanceDataState, DataName, out array<InstanceDataUnion>
/// InstanceData)` (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.2, UNVERIFIED).
fn instance_data_state(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const OUT_DATA: usize = 2;
    if c.arg_count() <= OUT_DATA {
        return Err(script(INSTANCE_DATA_STATE, "no InstanceData out parameter"));
    }
    let existing = match c.arg(OUT_DATA)? {
        Value::Array(a) => a.as_ref().clone(),
        other => {
            return Err(script(
                INSTANCE_DATA_STATE,
                format!("InstanceData holds {}, not an array", other.kind_name()),
            ));
        }
    };
    let preflight_val = Value::Array(Rc::new(existing.clone()));
    c.check_out(OUT_DATA, &preflight_val)?;
    let state = c.arg(0)?.clone();
    let Some((data_val, data_decl)) = struct_field_with_decl(c.vm, &state, "Data") else {
        return Err(script(INSTANCE_DATA_STATE, "InstanceDataState has no scalar Data array field"));
    };
    if !matches!(data_decl.kind, PropKind::Array(_)) {
        return Err(script(
            INSTANCE_DATA_STATE,
            format!("InstanceDataState.Data is {}, not an array property", data_decl.kind.kind_name()),
        ));
    }
    let entries: &[Value] = match data_val {
        Value::Array(items) => items.as_ref(),
        Value::None => &[],
        other => {
            return Err(script(
                INSTANCE_DATA_STATE,
                format!("InstanceDataState.Data holds {}, not an array", other.kind_name()),
            ));
        }
    };
    let Value::Name(target_name) = *c.arg(1)? else {
        return Err(script(
            INSTANCE_DATA_STATE,
            format!("DataName holds {}, not a name", c.arg(1)?.kind_name()),
        ));
    };
    let mut out = existing;
    let mut matched = false;
    for entry in entries {
        let Some((name_val, name_decl)) = struct_field_with_decl(c.vm, entry, "Name") else {
            return Err(script(INSTANCE_DATA_STATE, "InstanceDataUnion has no scalar Name field"));
        };
        if !matches!(name_decl.kind, PropKind::Name) {
            return Err(script(
                INSTANCE_DATA_STATE,
                format!("InstanceDataUnion.Name is {}, not a name property", name_decl.kind.kind_name()),
            ));
        }
        let Value::Name(entry_name) = *name_val else {
            return Err(script(
                INSTANCE_DATA_STATE,
                format!("InstanceDataUnion.Name holds {}, not a name", name_val.kind_name()),
            ));
        };
        if entry_name == target_name {
            out.push(entry.clone());
            matched = true;
        }
    }
    if matched {
        let array = Value::Array(Rc::new(out));
        c.check_out(OUT_DATA, &array)?;
        c.set_out(OUT_DATA, array)?;
    }
    Ok(Value::Bool(matched))
}

// ---------------------------------------------------------------------------------------------------------------
// GearboxFramework.GearboxAnimDefinition.OnStart / OnServerStart
// ---------------------------------------------------------------------------------------------------------------

/// Finds the consumer object of a live kernel process `pid` without mutating state. Tries registered providers first
/// (O(1) via `with_provider`), falling back to scanning live heap handles via `process_of` when no provider is
/// registered or every registered provider is currently lent out.
fn kernel_consumer(vm: &mut Vm, pid: i32, paths: &[String]) -> Result<Option<ObjRef>, VmError> {
    for path in paths {
        match with_provider(vm, pid, path, |_, p| p.consumer()) {
            Ok(Some(Some(o))) => return Ok(Some(o)),
            Ok(Some(None)) | Ok(None) => continue,
            Err(VmError::NotYet(_)) => continue,
            Err(e) => return Err(e),
        }
    }
    for o in vm.space.heap.handles() {
        if process_of(vm, o)? == Some(pid) {
            return Ok(Some(o));
        }
    }
    Ok(None)
}

/// Preflights `Actor.GeneratedEvents` on `consumer` for `GearboxAnimDefinition.OnStart` / `OnServerStart`
/// (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.4, §5.2 item 4, UNVERIFIED). Read-only, load-free.
fn preflight_generated_events(vm: &Vm, consumer: ObjRef, event_name: &str, function: &str) -> Result<(), VmError> {
    let consumer_class = vm.space.heap.get(consumer)?.class;
    if !is_a_path_checked(vm, consumer_class, "Engine.Actor", function)? {
        return Ok(());
    }
    let Some((prop, kind)) = scalar_prop(vm, consumer_class, "GeneratedEvents", function)? else {
        return Ok(());
    };
    if !matches!(kind, PropKind::Array(_)) {
        return Err(script(
            function,
            format!("Actor.GeneratedEvents is {}, not an array property", kind.kind_name()),
        ));
    }
    require_resident(vm, consumer, function, "consumer actor")?;
    check_not_skipped(vm, consumer, prop, "GeneratedEvents", function)?;
    let events: &[Value] = match vm.space.read(consumer, PropAddr::scalar(prop))? {
        Value::Array(items) => items.as_ref(),
        Value::None => &[],
        other => {
            return Err(script(
                function,
                format!("Actor.GeneratedEvents holds {}, not an array", other.kind_name()),
            ));
        }
    };
    for item in events {
        let Some(ev) = object_of(item) else {
            continue;
        };
        let ev_class = vm.space.heap.get(ev)?.class;
        let ev_path = vm
            .space
            .classes
            .get_layout(ev_class)
            .map(|l| l.path().as_str())
            .unwrap_or("<unknown>");
        if ev_path.eq_ignore_ascii_case("WillowGame.WillowSeqEvent_CustomEvent") {
            require_resident(vm, ev, function, "GeneratedEvents entry")?;
            let Some((name_prop, name_kind)) = scalar_prop(vm, ev_class, "EventName", function)? else {
                return Err(script(function, "WillowSeqEvent_CustomEvent declares no EventName"));
            };
            if !matches!(name_kind, PropKind::Name) {
                return Err(script(
                    function,
                    format!("WillowSeqEvent_CustomEvent.EventName is {}, not a name property", name_kind.kind_name()),
                ));
            }
            check_not_skipped(vm, ev, name_prop, "EventName", function)?;
            let Value::Name(n) = *vm.space.read(ev, PropAddr::scalar(name_prop))? else {
                return Err(script(function, "WillowSeqEvent_CustomEvent.EventName does not hold a name"));
            };
            if vm.space.names.text(n).eq_ignore_ascii_case(event_name) {
                return Err(NotYet::layer_absent(
                    format!("{function}: Kismet sequence activation (WillowSeqEvent_CustomEvent '{event_name}')"),
                    "ow-mission (Kismet)",
                    RECORD_PASS2,
                )
                .into());
            }
        } else if ev_path.eq_ignore_ascii_case("Engine.SequenceEvent")
            || ev_path.eq_ignore_ascii_case("GearboxFramework.SeqEvent_PopulatedActor")
        {
            // Base SequenceEvent and subclasses known to inherit its empty virtual are no-ops (§3.4).
        } else {
            return Err(NotYet::not_read(
                format!("{function}: GeneratedEvents entry of class {ev_path} (behavior-event virtual not read)"),
                RECORD_PASS2,
            )
            .into());
        }
    }
    Ok(())
}

fn anim_on_start(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    anim_event(c, "OnStart", ANIM_EVENTS[0])
}

fn anim_on_server_start(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    anim_event(c, "OnServerStart", ANIM_EVENTS[1])
}

/// `GearboxFramework.GearboxAnimDefinition.OnStart` / `OnServerStart` (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md`
/// §3.4, §5.2 item 4, UNVERIFIED).
fn anim_event(c: &mut NativeCall<'_>, event_name: &str, function: &str) -> Result<Value, VmError> {
    let me = c.this.ok_or_else(|| script(function, "called without a GearboxAnimDefinition"))?;
    require_resident(c.vm, me, function, "GearboxAnimDefinition receiver")?;
    let Some(provider_obj) = read_scalar_object(c.vm, me, "BehaviorProviderDefinition", function)? else {
        return Ok(Value::None);
    };
    if c.vm.service::<Kernel>().is_none() || c.arg_count() == 0 {
        return Ok(Value::None);
    }
    let Some(pid) = consumer_pid(c.vm, c.arg(0)?).filter(|&p| p != INVALID_PID) else {
        return Ok(Value::None);
    };
    match owner_of(c.vm, pid)? {
        Some(Owner::Kernel) => {}
        Some(Owner::Crate(name)) => {
            return Err(NotYet::not_ported(
                format!("{function} on consumer PID {pid}, which {name} owns"),
                RECORD_PASS2,
            )
            .into());
        }
        None | Some(Owner::Released) => return Ok(Value::None),
    }
    let Some(paths) = provider_paths(c.vm, pid)? else {
        return Ok(Value::None);
    };
    let consumer = kernel_consumer(c.vm, pid, &paths)?;
    // Write-free preflight of Step 2 (Actor.GeneratedEvents) before Step 1 mutates kernel or heap state.
    if let Some(consumer) = consumer {
        preflight_generated_events(c.vm, consumer, event_name, function)?;
    }
    let path = stock_path(c.vm, provider_obj).map_err(|e| match e {
        BehaviorError::Vm(v) => v,
        other => script(function, other.to_string()),
    })?;
    let before = counters(c.vm);
    let fired = with_provider(c.vm, pid, &path, |vm, p| {
        p.fire_event(vm, event_name, &DetMap::new(), -1, &[])
    });
    match fired {
        Ok(Some(Ok(()))) | Ok(None) => {}
        Ok(Some(Err(e))) => {
            let err = match e {
                BehaviorError::Vm(v) => v,
                other => script(function, other.to_string()),
            };
            return Err(if counters(c.vm) != before { partial(err) } else { err });
        }
        Err(e) => {
            return Err(if counters(c.vm) != before { partial(e) } else { e });
        }
    }
    // Re-check GeneratedEvents after Step 1 in case fired behaviors dynamically added a matching custom event.
    if let Some(consumer) = consumer {
        preflight_generated_events(c.vm, consumer, event_name, function)
            .map_err(|e| if counters(c.vm) != before { partial(e) } else { e })?;
    }
    Ok(Value::None)
}

// ---------------------------------------------------------------------------------------------------------------
// SpecialMoveComponent.RunBehaviors and CanPlayBehaviorData
// ---------------------------------------------------------------------------------------------------------------

/// The component's owner actor, through its `SMI` field; None without one.
fn sm_owner(vm: &Vm, component: ObjRef, function: &str) -> Result<Option<ObjRef>, VmError> {
    require_resident(vm, component, function, "SpecialMoveComponent receiver")?;
    read_scalar_object(vm, component, "SMI", function)
}

fn flag(vm: &Vm, data: &Value, name: &str, function: &str) -> Result<bool, VmError> {
    match struct_field(vm, data, name) {
        Some(Value::Bool(b)) => Ok(*b),
        _ => Err(script(function, format!("the behavior data has no {name} flag"))),
    }
}

/// Whether `world`'s `NetMode` is `NM_Client`, by that value's position in the enum `NetMode` is declared with
/// (review r1 of #439, item 4), never a constant.
pub(crate) fn is_client(vm: &Vm, world: ObjRef, function: &str) -> Result<bool, VmError> {
    require_resident(vm, world, function, "WorldInfo")?;
    let class = vm.space.heap.get(world)?.class;
    let Some((p, kind)) = scalar_prop(vm, class, "NetMode", function)? else {
        return Err(script(function, format!("{} declares no NetMode", ow_attr::eval::class_path(&vm.space, world))));
    };
    let PropKind::Byte { enum_: Some(e) } = kind else {
        return Err(NotYet::not_read("CanPlayBehaviorData: a NetMode not declared with its enum", RECORD).into());
    };
    let client = vm
        .space
        .classes
        .enum_layout(e)
        .and_then(|l| l.values().iter().position(|v| vm.space.names.text(*v).eq_ignore_ascii_case("NM_Client")));
    let Some(client) = client.and_then(|i| u8::try_from(i).ok()) else {
        return Err(NotYet::not_read("CanPlayBehaviorData: a NetMode enum with no NM_Client", RECORD).into());
    };
    check_not_skipped(vm, world, p, "NetMode", function)?;
    match vm.space.read(world, PropAddr::scalar(p))? {
        Value::Byte(m) => Ok(*m == client),
        other => Err(script(function, format!("NetMode holds {}", other.kind_name()))),
    }
}

/// `CanPlayBehaviorData` for the owner `owner` (`NATIVE_BEHAVIOR_KERNEL_PASS2_AND_INSTANCEDATA.md` §3.5, UNVERIFIED).
/// Pure read-only, load-free: `PlayLocal` uses the native `Actor.GetAPawn()` + `Controller.IsLocalPlayerController()`
/// checks directly (non-`Engine.Pawn` -> false; non-`Engine.PlayerController` such as `WillowMind` -> false;
/// `PlayerController.Player` is `Engine.LocalPlayer` -> true).
fn can_play(vm: &Vm, owner: ObjRef, data: &Value, function: &str) -> Result<bool, VmError> {
    let client = |vm: &Vm| -> Result<bool, VmError> {
        require_resident(vm, owner, function, "special-move owner")?;
        let world = read_scalar_object(vm, owner, "WorldInfo", function)?
            .ok_or_else(|| script(function, "the owner has no WorldInfo"))?;
        is_client(vm, world, function)
    };
    if flag(vm, data, "PlayServer", function)? && !client(vm)? {
        return Ok(true);
    }
    if flag(vm, data, "PlayClient", function)? && client(vm)? {
        return Ok(true);
    }
    if flag(vm, data, "PlayLocal", function)? {
        if !is_a_path_checked(vm, vm.space.heap.get(owner)?.class, "Engine.Pawn", function)? {
            return Ok(false);
        }
        require_resident(vm, owner, function, "special-move owner")?;
        let Some(controller) = read_scalar_object(vm, owner, "Controller", function)? else {
            return Ok(false);
        };
        let ctrl_class = vm.space.heap.get(controller)?.class;
        if !is_a_path_checked(vm, ctrl_class, "Engine.PlayerController", function)? {
            return Ok(false);
        }
        require_resident(vm, controller, function, "pawn Controller")?;
        let Some(player) = read_scalar_object(vm, controller, "Player", function)? else {
            return Ok(false);
        };
        return is_a_path_checked(vm, vm.space.heap.get(player)?.class, "Engine.LocalPlayer", function);
    }
    Ok(false)
}

fn sm_can_play(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = c.this.ok_or_else(|| script(SM_CAN_PLAY, "no component"))?;
    let Some(owner) = sm_owner(c.vm, me, SM_CAN_PLAY)? else {
        return Ok(Value::Bool(false));
    };
    let data = c.arg(0)?.clone();
    Ok(Value::Bool(can_play(c.vm, owner, &data, SM_CAN_PLAY)?))
}

fn sm_run_behaviors(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let me = c.this.ok_or_else(|| script(SM_RUN_BEHAVIORS, "no component"))?;
    let Some(owner) = sm_owner(c.vm, me, SM_RUN_BEHAVIORS)? else {
        return Ok(Value::None);
    };
    // Read once: a change to the definition's list during the walk does not change it (UNVERIFIED).
    let entries: Vec<Value> = match c.arg(0)? {
        Value::Array(items) => items.as_ref().clone(),
        Value::None => Vec::new(),
        other => {
            return Err(script(SM_RUN_BEHAVIORS, format!("SMBehaviors holds {}, not an array", other.kind_name())));
        }
    };
    // Before any dispatch (review r1 of #439, item 2a): each entry's side test, and each behavior that will run
    // resolved and checked, with its walk's record made. The side tests are queries, run here in entry order before
    // the behaviors rather than between them (UNVERIFIED: the game may interleave them).
    let mut walks = Vec::new();
    for data in entries {
        if !can_play(c.vm, owner, &data, SM_RUN_BEHAVIORS)? {
            continue;
        }
        let behaviors = match struct_field(c.vm, &data, "Behaviors") {
            Some(list) => entries_of(list, SM_RUN_BEHAVIORS)?,
            None => Vec::new(),
        };
        let mut walk = Walk::new(Some(owner), None, None, None);
        walk.preflight(c.vm, &behaviors)?;
        walks.push((walk, behaviors));
    }
    let mut begun = false;
    for (mut walk, behaviors) in walks {
        for behavior in behaviors {
            let p = prepare(c.vm, behavior).map_err(|e| if begun { partial(e) } else { e })?;
            walk.begun |= begun;
            walk.dispatch(c.vm, behavior, &p)?;
            begun = true;
        }
    }
    Ok(Value::None)
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
