//! Owner: lane FIX-AIHOLD-NATIVES (decision 2026-11-16-83), completed by lane IMPL-HOLDS-AND-FUNC-NAME-GAPS
//! (decision 2026-12-05-62). The AI component's hold natives, `GearboxMind.GetAIComponent`, and `apply_hold_behavior`
//! in `ParityMode::Off`. AI-assisted (Antigravity).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` (PR `#932`, decision
//! `2026-12-05-60`), `docs/verification/NATIVE_AI_HOLDS.md`, `docs/verification/NATIVE_GEARBOXMIND_GETAICOMPONENT.md`,
//! and `docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md` alone; this lane did not read the executable.
//! **Every behavioral rule here is UNVERIFIED in the running game.**
//!
//! Zero `NotRead` stops remain in this module:
//! - **Hold kinds (`Movement`, `Demigod`, `God`, `Dialog`, `PhaseLock`, `HeadLook`):**
//!   - Class-hierarchy admission: `GearboxFramework.AIComponent` and all subclasses for the base hold natives and
//!     `typed_hold_query_off`; `WillowGame.WillowAIComponent` and all subclasses for `PhaseLock` and `HeadLook`.
//!     Non-descendant receivers fail with `VmError::Script`.
//!   - `Hold<Kind>(HoldName, Tag)`: `None` tag or duplicate `(HoldName, Tag)` pair is an exact no-op (zero writes);
//!     otherwise appends `(HoldName, Tag)`. For `HoldMovement` on a new pair, when `Owner` derives from
//!     `Engine.Controller` and base `Controller.Pawn` is set, writes `(0.0, 0.0, 0.0)` to `Pawn.Velocity` and then
//!     `Pawn.Acceleration`, with full write-free preflight before committing `MovementHolds`.
//!   - `Release<Kind>(HoldName, Tag)`: `None` tag or absent pair is an exact no-op (zero writes); otherwise removes
//!     every matching `(HoldName, Tag)` entry while preserving the exact relative order of all remaining entries.
//!   - `<Kind>OnHold()`: load-free, write-free check returning whether the scalar dynamic hold array is non-empty.
//! - **`GearboxMind.GetAIComponent`:** returns the mind's `AIComponent` as-is (write-free, load-free); unloaded mind
//!   handles and class-default template components refuse with `NotYet { NotPorted }`.
//! - **`apply_hold_behavior`:** in `Off`, preflights every context through `QueryInterface(IAIInterface)` (covering
//!   `Pawn`, `Controller`, `ActorComponent`, `ActionSkill`, and plain-answer classes) and `mind_ai_component` before
//!   running any script; direct `Reference` calls on pawns or linked non-pawns refuse with `NotYet { NotPorted }`.
//! - **`ParityMode::Reference`:** [`register`] binds nothing under `Reference`.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId, StructId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::hit::access::{class_name, is_a, object};
use crate::hit::{bind, call_method};
use crate::pawn_interface::{class_derives_from, is_unloaded_obj};

/// The analyst note of the hold kinds and of the pawn question.
pub const RECORD_HOLDS: &str = "docs/verification/NATIVE_AI_HOLDS.md";
/// The analyst note closing the remaining `holds` and `GetFuncName` gaps (`PR #932`, decision `2026-12-05-60`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md";

/// The four kinds: the natives' kind word and the component's list of `AIHoldData` pairs.
pub const KINDS: [(&str, &str); 4] = [
    ("Movement", "MovementHolds"),
    ("Demigod", "DemigodHolds"),
    ("God", "GodHolds"),
    ("Dialog", "DialogHolds"),
];

/// The class whose script natives these are.
pub const COMPONENT: &str = "GearboxFramework.AIComponent";

/// The Willow subclass of `AIComponent`.
pub const WILLOW_COMPONENT: &str = "WillowGame.WillowAIComponent";

/// The three cooked-package subclasses of `WillowAIComponent` (retained for downstream callers/tests; admission now
/// uses full class-hierarchy derivation from `AIComponent` / `WillowAIComponent`).
pub const WILLOW_COMPONENT_SUBCLASSES: [&str; 3] = [
    "WillowGame.WillowAIBlackboardComponent",
    "WillowGame.WillowAIDenComponent",
    "WillowGame.WillowAIEncounterComponent",
];

/// `Engine.Controller`, tested via `class_derives_from` for `HoldMovement`'s `GetAController` check.
const CONTROLLER: &str = "Engine.Controller";

/// The mind's script native, answered in Off by [`get_ai_component`].
pub const GET_AI_COMPONENT: &str = "GearboxFramework.GearboxMind.GetAIComponent";

/// The analyst note of [`get_ai_component`].
pub const RECORD_GET_AI_COMPONENT: &str = "docs/verification/NATIVE_GEARBOXMIND_GETAICOMPONENT.md";

/// The class the native belongs to.
pub const MIND: &str = "GearboxFramework.GearboxMind";

/// The refusal for a mind whose `AIComponent` is a class default's template component (the note's text).
pub const TEMPLATE_COMPONENT: &str =
    "GearboxMind.GetAIComponent: the mind's AIComponent is its class default's template, not an instance";

/// `WillowAIComponent.PhaseLockOnHold()`.
pub const PHASE_LOCK_ON_HOLD: &str = "WillowGame.WillowAIComponent.PhaseLockOnHold";
/// `WillowAIComponent.HoldPhaseLock(name HoldName, Object Tag)`.
pub const HOLD_PHASE_LOCK: &str = "WillowGame.WillowAIComponent.HoldPhaseLock";
/// `WillowAIComponent.ReleasePhaseLock(name HoldName, Object Tag)`.
pub const RELEASE_PHASE_LOCK: &str = "WillowGame.WillowAIComponent.ReleasePhaseLock";
/// `WillowAIComponent.HeadLookOnHold()`.
pub const HEAD_LOOK_ON_HOLD: &str = "WillowGame.WillowAIComponent.HeadLookOnHold";

fn error(message: String) -> VmError {
    VmError::Script {
        function: "ai holds".to_string(),
        message,
    }
}

/// Binds the four kinds' twelve natives, [`PHASE_LOCK_ON_HOLD`], [`HOLD_PHASE_LOCK`], [`RELEASE_PHASE_LOCK`],
/// [`HEAD_LOOK_ON_HOLD`], [`GET_AI_COMPONENT`] ([`get_ai_component`]), and the `QueryInterface` rules
/// ([`crate::pawn_interface::register`]) in `ParityMode::Off`; nothing under `Reference`. First-wins.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    crate::pawn_interface::register(vm)?;
    for (kind, list) in KINDS {
        bind(vm, &format!("{COMPONENT}.Hold{kind}"), hold(kind, list, kind == "Movement"))?;
        bind(vm, &format!("{COMPONENT}.Release{kind}"), release(kind, list))?;
        bind(vm, &format!("{COMPONENT}.{kind}OnHold"), on_hold(list))?;
    }
    bind(vm, PHASE_LOCK_ON_HOLD, Rc::new(phase_lock_on_hold))?;
    bind(vm, HOLD_PHASE_LOCK, Rc::new(hold_phase_lock))?;
    bind(vm, RELEASE_PHASE_LOCK, Rc::new(release_phase_lock))?;
    bind(vm, HEAD_LOOK_ON_HOLD, Rc::new(head_look_on_hold))?;
    bind(vm, GET_AI_COMPONENT, Rc::new(get_ai_component))
}

/// `GearboxMind.GetAIComponent()` in Off: [`mind_ai_component`] on the receiver. No receiver is a `VmError::Script`.
pub fn get_ai_component(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let this = c.this.ok_or_else(|| VmError::Script {
        function: GET_AI_COMPONENT.to_string(),
        message: "called with no mind".to_string(),
    })?;
    Ok(Value::Object(mind_ai_component(c.vm, this)?))
}

/// The mind's own `AIComponent`, as it is (component handle or None). Writes, loads, and draws nothing; the returned
/// handle is not loaded either.
/// 1. The receiver's class must derive from `GearboxMind` (else `VmError::Script`).
/// 2. An unloaded, failed, or short-slot receiver is `NotYet { NotPorted }`, never loaded.
/// 3. `AIComponent` must be declared as a scalar object reference and hold an object (else `VmError::Script`).
/// 4. A class-default template component ([`is_template_component`]) is `NotYet { NotPorted }` ([`TEMPLATE_COMPONENT`]).
pub fn mind_ai_component(vm: &Vm, mind: ObjRef) -> Result<Option<ObjRef>, VmError> {
    let fail = |message: String| VmError::Script {
        function: GET_AI_COMPONENT.to_string(),
        message,
    };
    let class = vm.space.heap.get(mind)?.class;
    if !class_derives_from(vm, class, MIND) {
        return Err(fail(format!("{} is not a GearboxMind", ow_attr::eval::class_path(&vm.space, mind))));
    }
    if is_unloaded_obj(vm, mind)? {
        return Err(NotYet::not_ported(
            format!(
                "GearboxMind.GetAIComponent: the mind {} is an unloaded definition handle (reading its AIComponent \
                 would load it)",
                ow_behavior::provider::object_name(vm, mind).unwrap_or_default()
            ),
            RECORD_GET_AI_COMPONENT,
        )
        .into());
    }
    let Some(p) = vm.space.prop(class, "AIComponent") else {
        return Err(fail(format!("{} declares no AIComponent", ow_attr::eval::class_path(&vm.space, mind))));
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. } | PropKind::Interface { .. }) => {}
        _ => {
            return Err(fail(format!(
                "{}.AIComponent is not an object (must be declared as a scalar object reference)",
                ow_attr::eval::class_path(&vm.space, mind)
            )));
        }
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, mind, p) {
        return Err(NotYet::not_read(
            format!("GetAIComponent: {}.AIComponent was skipped when decoded", ow_attr::eval::class_path(&vm.space, mind)),
            RECORD_GAPS,
        )
        .into());
    }
    let component = match vm.space.read(mind, PropAddr::scalar(p))? {
        Value::Object(r) | Value::Interface(r) => *r,
        Value::None => None,
        other => return Err(fail(format!("AIComponent holds {}, not an object", other.kind_name()))),
    };
    if let Some(comp) = component
        && is_template_component(vm, comp)?
    {
        return Err(NotYet::not_ported(TEMPLATE_COMPONENT, RECORD_GET_AI_COMPONENT).into());
    }
    Ok(component)
}

/// Whether `component` is a class default's template component (reads only the heap, never the definition store).
pub fn is_template_component(vm: &Vm, component: ObjRef) -> Result<bool, VmError> {
    let Some(outer) = vm.space.heap.get(component)?.outer else {
        return Ok(false);
    };
    let o = vm.space.heap.get(outer)?;
    Ok(matches!(o.origin, ow_object::heap::Origin::Default { .. })
        || vm.space.names.text(o.name).starts_with("Default__"))
}

/// The text a hold refusal carries once a context's script has run (review r1 of #456, item 2), the kernel's
/// `PARTIAL_WRITES` wording.
pub const PARTIAL_WRITES: &str = "stopped after partial writes";

/// Runs the hold behavior `behavior`'s installed script (`ApplyBehaviorToContext`) on each of `contexts`, with the
/// context itself as `ContextObject`.
/// - In `ParityMode::Off`, every context is judged first ([`preflight_hold_contexts`]) via `QueryInterface(IAIInterface)`
///   and `mind_ai_component` before any script runs. A `NotYet` raised after an earlier context's script ran is
///   prefixed with [`PARTIAL_WRITES`].
/// - Under `ParityMode::Reference`, each context is judged before its own script; pawns and non-pawns with
///   `Controller` / `MyWillowMind` set refuse with `NotYet { NotPorted }` because Off `QueryInterface` rules are not
///   registered under `Reference`.
pub fn apply_hold_behavior(
    vm: &mut Vm,
    behavior: ObjRef,
    contexts: &[ObjRef],
) -> Result<(), VmError> {
    let off = vm.parity == ParityMode::Off;
    if off {
        preflight_hold_contexts(vm, contexts)?;
    }
    let mut ran = false;
    for &context in contexts {
        if !off {
            judge_context(vm, context)?;
        }
        let answer = match call_method(
            vm,
            behavior,
            "ApplyBehaviorToContext",
            vec![Value::Object(Some(context))],
        ) {
            Err(e) if off && ran => return Err(after_partial_writes(e)),
            other => other?,
        };
        if answer.is_none() {
            return Err(error(format!(
                "the hold behavior {} has no ApplyBehaviorToContext",
                class_name(vm, behavior)
            )));
        }
        ran = true;
    }
    Ok(())
}

/// The refusals [`apply_hold_behavior`] checks before any script runs, for each of `contexts` in turn; writes nothing.
pub fn preflight_hold_contexts(vm: &mut Vm, contexts: &[ObjRef]) -> Result<(), VmError> {
    for &context in contexts {
        judge_context(vm, context)?;
    }
    Ok(())
}

/// A refusal after an earlier context's script ran ([`apply_hold_behavior`]): a `NotYet` is prefixed
/// [`PARTIAL_WRITES`] once, its kind kept; any other error is returned unchanged.
pub fn after_partial_writes(e: VmError) -> VmError {
    match e {
        VmError::NotYet(n) if !n.what.starts_with(PARTIAL_WRITES) => {
            NotYet::new(format!("{PARTIAL_WRITES}: {}", n.what), n.missing, n.record).into()
        }
        other => other,
    }
}

/// Whether the hold behavior may run on `context` ([`apply_hold_behavior`]); writes nothing.
fn judge_context(vm: &mut Vm, context: ObjRef) -> Result<(), VmError> {
    if is_a(vm, context, crate::pawn_interface::PAWN)? {
        if vm.parity != ParityMode::Off {
            return Err(
                NotYet::not_ported("Pawn IAIInterface routing is Off-only (not ported under Reference)", RECORD_HOLDS)
                    .into(),
            );
        }
        let class = vm.space.heap.get(context)?.class;
        if vm.interface_rule_for(class).is_none() {
            return Err(error(format!(
                "the pawn {} has no QueryInterface rule registered (ow_combat::pawn_interface::register)",
                class_name(vm, context)
            )));
        }
        let iface = vm.find_class(crate::pawn_interface::AI_INTERFACE)?;
        let answer = vm.query_interface(context, iface)?;
        return judge_mind(vm, answer);
    }
    if vm.parity == ParityMode::Off {
        if let Some(iface) = vm.find_class_if_present(crate::pawn_interface::AI_INTERFACE)? {
            let answer = vm.query_interface(context, iface)?;
            judge_mind(vm, answer)?;
        }
        return Ok(());
    }
    // Under Reference, Off QueryInterface rules (including ActionSkill) are not registered.
    for link in ["Controller", "MyWillowMind"] {
        if object(vm, context, link)?.is_some() {
            return Err(NotYet::not_ported(
                format!(
                    "Behavior_AIHold on {}, which is not a pawn and whose {link} is set: Off QueryInterface routing \
                     is not ported under Reference",
                    class_name(vm, context)
                ),
                RECORD_HOLDS,
            )
            .into());
        }
    }
    Ok(())
}

/// The Off preflight's mind checks: when a context's `IAIInterface` answer is a `GearboxMind`, run `mind_ai_component`
/// ahead of any script so unloaded-mind and template-component refusals land before writes.
fn judge_mind(vm: &Vm, answer: Option<ObjRef>) -> Result<(), VmError> {
    let Some(mind) = answer else {
        return Ok(());
    };
    let class = vm.space.heap.get(mind)?.class;
    if class_derives_from(vm, class, MIND) {
        mind_ai_component(vm, mind)?;
    }
    Ok(())
}

/// The hold name and tag of a base hold native's call (arguments 0 and 1; omitted arguments use VM defaults so a null
/// tag is a no-op).
fn pair(c: &NativeCall<'_>) -> Result<(Value, Option<ObjRef>), VmError> {
    let name = c.arg(0)?.clone();
    let tag = if c.arg_count() > 1 {
        match c.arg(1)? {
            Value::Object(o) => *o,
            _ => None,
        }
    } else {
        None
    };
    Ok((name, tag))
}

/// Validates scalar object property `field` on resident `o` and reads it (load-free: unloaded `o` is `NotPorted`;
/// undeclared, non-scalar, non-object declaration, or wrong runtime value is `VmError::Script`).
fn object_field_read_only(vm: &Vm, o: ObjRef, field: &str, unit: &str) -> Result<Option<ObjRef>, VmError> {
    if is_unloaded_obj(vm, o)? {
        return Err(NotYet::not_ported(
            format!("{unit}: reading {field} of an unloaded definition handle (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    let class = vm.space.heap.get(o)?.class;
    let Some(p) = vm.space.prop(class, field) else {
        return Err(error(format!("{unit}: {} declares no {field}", vm.space.classes.layout(class).path())));
    };
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. } | PropKind::Interface { .. }) => {}
        _ => {
            return Err(error(format!(
                "{unit}: {}.{field} is not declared as a scalar object reference",
                vm.space.classes.layout(class).path()
            )));
        }
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{unit}: {}.{field} was skipped when decoded", vm.space.classes.layout(class).path()),
            RECORD_GAPS,
        )
        .into());
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(x) | Value::Interface(x) => Ok(*x),
        Value::None => Ok(None),
        other => Err(error(format!(
            "{unit}: {}.{field} holds {}, not an object",
            vm.space.classes.layout(class).path(),
            other.kind_name()
        ))),
    }
}

/// Validates scalar vector struct property `field` (with scalar float `X`, `Y`, `Z` fields) on `pawn`, builds the zero
/// vector `(0.0, 0.0, 0.0)`, and verifies write permission before any heap mutation.
fn zero_vector_plan(vm: &Vm, pawn: ObjRef, field: &str, unit: &str) -> Result<(PropId, Value), VmError> {
    let class = vm.space.heap.get(pawn)?.class;
    let class_path = vm.space.classes.layout(class).path().to_string();
    let Some(p) = vm.space.prop(class, field) else {
        return Err(error(format!("{unit}: {class_path} declares no {field}")));
    };
    let ty = match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 => match d.kind {
            PropKind::Struct(ty) => ty,
            _ => return Err(error(format!("{unit}: {class_path}.{field} is not a scalar vector struct"))),
        },
        _ => return Err(error(format!("{unit}: {class_path}.{field} is not a scalar vector struct"))),
    };
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| error(format!("{unit}: {class_path}.{field}'s struct has no layout")))?;
    let mut axis_slots = [0usize; 3];
    for (idx, axis) in ["X", "Y", "Z"].iter().enumerate() {
        let name_id = vm
            .space
            .names
            .find(axis)
            .ok_or_else(|| error(format!("{unit}: {class_path}.{field} struct declares no {axis}")))?;
        let (slot, decl) = layout
            .field(name_id)
            .ok_or_else(|| error(format!("{unit}: {class_path}.{field} struct declares no {axis}")))?;
        if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float) {
            return Err(error(format!(
                "{unit}: {class_path}.{field}.{axis} is {:?}[{}], not a scalar float",
                decl.kind, decl.array_dim
            )));
        }
        axis_slots[idx] = slot as usize;
    }
    let mut zero = vm
        .space
        .classes
        .struct_defaults(ty)
        .map_err(ow_object::heap::HeapError::from)?;
    if let Some(s) = zero.struct_mut() {
        for slot in axis_slots {
            s.fields[slot] = Value::Float(0.0);
        }
    }
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(p), &[], &zero)
        .map_err(|e| error(format!("{unit}: {e}")))?;
    Ok((p, zero))
}

/// Preflights `HoldMovement`'s post-append motion zeroing (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §2.2) without writing
/// anything: reads `Owner`, checks `Owner` residency (`NotPorted` if unloaded), checks whether `Owner` derives from
/// `Engine.Controller`, reads base `Controller.Pawn` (NOT `MyWillowPawn`), checks `Pawn` residency (`NotPorted` if
/// unloaded), and validates/preflights `(0.0, 0.0, 0.0)` writes to `Pawn.Velocity` and `Pawn.Acceleration`.
fn plan_movement_zero(vm: &Vm, me: ObjRef, unit: &str) -> Result<Option<(ObjRef, PropId, Value, PropId, Value)>, VmError> {
    let Some(owner) = object_field_read_only(vm, me, "Owner", unit)? else {
        return Ok(None);
    };
    let owner_class = vm.space.heap.get(owner)?.class;
    if !class_derives_from(vm, owner_class, CONTROLLER) {
        return Ok(None);
    }
    if is_unloaded_obj(vm, owner)? {
        return Err(NotYet::not_ported(
            format!("{unit}: Owner is an unloaded definition handle (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    let Some(pawn) = object_field_read_only(vm, owner, "Pawn", unit)? else {
        return Ok(None);
    };
    if is_unloaded_obj(vm, pawn)? {
        return Err(NotYet::not_ported(
            format!("{unit}: Controller.Pawn is an unloaded definition handle (a load is a write)"),
            RECORD_GAPS,
        )
        .into());
    }
    let (vel_p, vel_zero) = zero_vector_plan(vm, pawn, "Velocity", unit)?;
    let (acc_p, acc_zero) = zero_vector_plan(vm, pawn, "Acceleration", unit)?;
    Ok(Some((pawn, vel_p, vel_zero, acc_p, acc_zero)))
}

/// Validates that `ty` is a struct declaring scalar `HoldName` (`Name`) and scalar `Tag` (`Object`) (`AIHoldData`),
/// returning their field entry indices. Write-free and load-free.
fn ai_hold_data_slots(vm: &Vm, ty: StructId, owner_label: &str, unit: &str, field: &str) -> Result<(usize, usize), VmError> {
    let layout = vm
        .space
        .classes
        .struct_layout(ty)
        .ok_or_else(|| error(format!("{unit}: {owner_label}.{field}'s struct has no layout")))?;
    let hold_name_id = vm
        .space
        .names
        .find("HoldName")
        .ok_or_else(|| error(format!("{unit}: {owner_label}.{field} struct declares no HoldName")))?;
    let tag_id = vm
        .space
        .names
        .find("Tag")
        .ok_or_else(|| error(format!("{unit}: {owner_label}.{field} struct declares no Tag")))?;
    let (name_slot, name_decl) = layout
        .field(hold_name_id)
        .ok_or_else(|| error(format!("{unit}: {owner_label}.{field} struct declares no HoldName")))?;
    if name_decl.array_dim != 1 || !matches!(name_decl.kind, PropKind::Name) {
        return Err(error(format!(
            "{unit}: {owner_label}.{field} struct HoldName is {:?}[{}], not a scalar Name",
            name_decl.kind, name_decl.array_dim
        )));
    }
    let (tag_slot, tag_decl) = layout
        .field(tag_id)
        .ok_or_else(|| error(format!("{unit}: {owner_label}.{field} struct declares no Tag")))?;
    if tag_decl.array_dim != 1 || !matches!(tag_decl.kind, PropKind::Object { .. }) {
        return Err(error(format!(
            "{unit}: {owner_label}.{field} struct Tag is {:?}[{}], not a scalar Object",
            tag_decl.kind, tag_decl.array_dim
        )));
    }
    Ok((name_slot as usize, tag_slot as usize))
}

/// Shared load-free, write-free preflight for hold list natives and queries:
/// 1. receiver present (`VmError::Script`);
/// 2. receiver class derives from `base_class` (`VmError::Script`);
/// 3. `field` is declared as a scalar dynamic array (`array_dim == 1`, `PropKind::Array(_)`, and `AIHoldData` struct
///    when `require_ai_hold_data`; else `VmError::Script`);
/// 4. receiver is resident (unloaded, failed, or short-slot handle returns `NotYet { NotPorted }`, never loaded).
fn hold_list_prop(
    vm: &Vm,
    this_obj: Option<ObjRef>,
    base_class: &str,
    unit: &str,
    field: &str,
    require_ai_hold_data: bool,
    record: &'static str,
) -> Result<(ObjRef, PropId, Option<(StructId, usize, usize)>), VmError> {
    let me = this_obj.ok_or_else(|| error(format!("{unit} called without an object")))?;
    let x = vm.space.heap.get(me)?;
    let class = x.class;
    if !class_derives_from(vm, class, base_class) {
        return Err(error(format!(
            "{unit}: {} is not a {base_class}",
            vm.space.classes.layout(class).path()
        )));
    }
    let Some(p) = vm.space.prop(class, field) else {
        if base_class == COMPONENT {
            return Err(error(format!("AIComponent has no {field} array")));
        }
        return Err(error(format!("{unit}: {base_class} declares no {field}")));
    };
    let struct_info = match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 => match &d.kind {
            PropKind::Array(inner) => {
                if require_ai_hold_data {
                    let PropKind::Struct(ty) = **inner else {
                        return Err(error(format!("{unit}: {base_class}.{field} is not an array of AIHoldData structs")));
                    };
                    let (name_slot, tag_slot) = ai_hold_data_slots(vm, ty, base_class, unit, field)?;
                    Some((ty, name_slot, tag_slot))
                } else {
                    None
                }
            }
            _ => return Err(error(format!("{unit}: {base_class}.{field} is not an array"))),
        },
        _ => return Err(error(format!("{unit}: {base_class}.{field} is not an array"))),
    };
    if is_unloaded_obj(vm, me)? {
        return Err(NotYet::not_ported(
            format!("{unit}: the component is an unloaded definition handle (a load is a write)"),
            record,
        )
        .into());
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, me, p) {
        return Err(NotYet::not_read(
            format!("{unit}: {}.{field} was skipped when decoded", vm.space.classes.layout(class).path()),
            RECORD_GAPS,
        )
        .into());
    }
    Ok((me, p, struct_info))
}

fn read_hold_entries(
    vm: &Vm,
    me: ObjRef,
    p: PropId,
    hold_ty: StructId,
    owner_label: &str,
    unit: &str,
    field: &str,
) -> Result<Vec<Value>, VmError> {
    let items = match vm.space.read(me, PropAddr::scalar(p))? {
        Value::Array(items) => (**items).clone(),
        other => {
            return Err(error(format!(
                "{unit}: {owner_label}.{field} holds {}, not an array",
                other.kind_name()
            )));
        }
    };
    for item in &items {
        match item {
            Value::Struct(s) if s.ty == hold_ty => {}
            Value::Struct(_) => {
                return Err(error(format!(
                    "{unit}: {owner_label}.{field} contains a struct of the wrong type"
                )));
            }
            other => {
                return Err(error(format!(
                    "{unit}: {owner_label}.{field} contains {}, not an AIHoldData struct",
                    other.kind_name()
                )));
            }
        }
    }
    Ok(items)
}

/// `Hold<Kind>` on `list`; with `movement`, preflights and executes the `Pawn.Velocity` / `Pawn.Acceleration` zeroing
/// side effect on new-pair append (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §2.2, UNVERIFIED in game).
fn hold(kind: &'static str, list: &'static str, movement: bool) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| {
        let unit = format!("Hold{kind}");
        let (me, p, struct_info) = hold_list_prop(c.vm, c.this, COMPONENT, &unit, list, true, RECORD_HOLDS)?;
        let Some((hold_ty, name_slot, tag_slot)) = struct_info else {
            return Err(error(format!("{unit}: {COMPONENT}.{list} is missing AIHoldData layout metadata")));
        };
        let (name, tag) = pair(c)?;
        let Some(tag) = tag else {
            return Ok(Value::None);
        };
        let mut items = read_hold_entries(c.vm, me, p, hold_ty, COMPONENT, &unit, list)?;
        let tag_val = Value::Object(Some(tag));
        let exists = items.iter().any(|v| {
            let Value::Struct(s) = v else { return false };
            s.fields.get(name_slot) == Some(&name) && s.fields.get(tag_slot) == Some(&tag_val)
        });
        if exists {
            return Ok(Value::None);
        }
        let mut entry = c
            .vm
            .space
            .classes
            .struct_defaults(hold_ty)
            .map_err(ow_object::heap::HeapError::from)?;
        if let Some(s) = entry.struct_mut() {
            s.fields[name_slot] = name;
            s.fields[tag_slot] = tag_val;
        }
        items.push(entry);
        let updated = Value::Array(Rc::new(items));
        c.vm.space
            .heap
            .check_write_in(&c.vm.space.classes, me, PropAddr::scalar(p), &[], &updated)
            .map_err(|e| error(format!("{unit}: {e}")))?;
        let motion_plan = if movement {
            plan_movement_zero(c.vm, me, &unit)?
        } else {
            None
        };
        // All preflight checks passed: commit writes in native order (MovementHolds, Velocity, Acceleration).
        c.vm.space.write(me, PropAddr::scalar(p), updated)?;
        if let Some((pawn, vel_p, vel_zero, acc_p, acc_zero)) = motion_plan {
            c.vm.space.write(pawn, PropAddr::scalar(vel_p), vel_zero)?;
            c.vm.space.write(pawn, PropAddr::scalar(acc_p), acc_zero)?;
        }
        Ok(Value::None)
    })
}

/// `Release<Kind>` on `list` (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §2.1, UNVERIFIED in game): removes every entry
/// matching `(HoldName, Tag)` while preserving the exact relative order of all remaining entries.
fn release(kind: &'static str, list: &'static str) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| {
        let unit = format!("Release{kind}");
        let (me, p, struct_info) = hold_list_prop(c.vm, c.this, COMPONENT, &unit, list, true, RECORD_HOLDS)?;
        let Some((hold_ty, name_slot, tag_slot)) = struct_info else {
            return Err(error(format!("{unit}: {COMPONENT}.{list} is missing AIHoldData layout metadata")));
        };
        let (name, tag) = pair(c)?;
        let Some(tag) = tag else {
            return Ok(Value::None);
        };
        let mut items = read_hold_entries(c.vm, me, p, hold_ty, COMPONENT, &unit, list)?;
        let tag_val = Value::Object(Some(tag));
        let before_len = items.len();
        items.retain(|v| {
            let Value::Struct(s) = v else { return true };
            !(s.fields.get(name_slot) == Some(&name) && s.fields.get(tag_slot) == Some(&tag_val))
        });
        if items.len() == before_len {
            return Ok(Value::None);
        }
        let updated = Value::Array(Rc::new(items));
        c.vm.space
            .heap
            .check_write_in(&c.vm.space.classes, me, PropAddr::scalar(p), &[], &updated)
            .map_err(|e| error(format!("{unit}: {e}")))?;
        c.vm.space.write(me, PropAddr::scalar(p), updated)?;
        Ok(Value::None)
    })
}

/// The record of `PhaseLockOnHold` and of the AI components' `QueryInterface`.
pub const RECORD_PHASE_LOCK: &str = "docs/verification/NATIVE_WILLOWAICOMPONENT_QUERYINTERFACE.md";

/// Load-free, write-free Off check shared by `AIComponent`'s five typed hold queries (`MovementOnHold`,
/// `DemigodOnHold`, `GodOnHold`, `DialogOnHold`, and `TargetOnHold` in `ow-ai`):
/// 1. receiver present (`VmError::Script`);
/// 2. receiver class derives from `GearboxFramework.AIComponent` (`VmError::Script` otherwise);
/// 3. `list` is declared as a scalar dynamic array (`array_dim == 1`, `PropKind::Array(_)`, else `VmError::Script`);
/// 4. receiver is resident (unloaded, failed, or short-slot returns `NotYet { NotPorted }`, never loaded);
/// 5. stored slot holds `Value::Array` (else `VmError::Script`), returning `!items.is_empty()`.
pub fn typed_hold_query_off(vm: &Vm, this_obj: Option<ObjRef>, list: &str) -> Result<bool, VmError> {
    let (me, p, _) = hold_list_prop(vm, this_obj, COMPONENT, list, list, false, RECORD_HOLDS)?;
    match vm.space.read(me, PropAddr::scalar(p))? {
        Value::Array(items) => Ok(!items.is_empty()),
        other => Err(error(format!("AIComponent.{list} holds {}, not an array", other.kind_name()))),
    }
}

/// `WillowAIComponent.PhaseLockOnHold()` in Off (UNVERIFIED in game): whether `PhaseLockHolds` has an entry.
fn phase_lock_on_hold(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "PhaseLockOnHold";
    let (me, p, _) = hold_list_prop(c.vm, c.this, WILLOW_COMPONENT, UNIT, "PhaseLockHolds", false, RECORD_PHASE_LOCK)?;
    match c.vm.space.read(me, PropAddr::scalar(p))? {
        Value::Array(items) => Ok(Value::Bool(!items.is_empty())),
        other => Err(error(format!("{UNIT}: {WILLOW_COMPONENT}.PhaseLockHolds holds {}, not an array", other.kind_name()))),
    }
}

/// `WillowAIComponent.HeadLookOnHold()` in Off (UNVERIFIED in game): whether `HeadLookHolds` has an entry.
fn head_look_on_hold(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "HeadLookOnHold";
    let (me, p, _) = hold_list_prop(c.vm, c.this, WILLOW_COMPONENT, UNIT, "HeadLookHolds", false, RECORD_PHASE_LOCK)?;
    match c.vm.space.read(me, PropAddr::scalar(p))? {
        Value::Array(items) => Ok(Value::Bool(!items.is_empty())),
        other => Err(error(format!("{UNIT}: {WILLOW_COMPONENT}.HeadLookHolds holds {}, not an array", other.kind_name()))),
    }
}

/// Parses `(name HoldName, Object Tag)` for `HoldPhaseLock` / `ReleasePhaseLock` using `c.has(...)` so an omitted
/// argument is rejected as `VmError::Script` rather than silently treated as an explicit `None` tag.
fn phase_lock_pair_arg(c: &NativeCall<'_>, unit: &str) -> Result<(Value, Option<ObjRef>), VmError> {
    if c.arg_count() < 2 || !c.has(0) || !c.has(1) {
        return Err(error(format!("{unit}: expected HoldName and Tag arguments")));
    }
    let name = match c.arg(0)? {
        v @ Value::Name(_) => v.clone(),
        other => return Err(error(format!("{unit}: HoldName argument holds {}, not a name", other.kind_name()))),
    };
    let tag = match c.arg(1)? {
        Value::None | Value::Object(None) => None,
        Value::Object(Some(o)) => Some(*o),
        other => return Err(error(format!("{unit}: Tag argument holds {}, not an object", other.kind_name()))),
    };
    Ok((name, tag))
}

/// `WillowAIComponent.HoldPhaseLock(name HoldName, Object Tag)` in Off (UNVERIFIED in game): deduped append of
/// `(HoldName, Tag)` to `PhaseLockHolds` (`array<AIHoldData>`), ignoring explicit `None` tag.
fn hold_phase_lock(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "HoldPhaseLock";
    let (me, p, struct_info) =
        hold_list_prop(c.vm, c.this, WILLOW_COMPONENT, UNIT, "PhaseLockHolds", true, RECORD_PHASE_LOCK)?;
    let Some((hold_ty, name_slot, tag_slot)) = struct_info else {
        return Err(error(format!("{UNIT}: {WILLOW_COMPONENT}.PhaseLockHolds is missing AIHoldData layout metadata")));
    };
    let (name, tag) = phase_lock_pair_arg(c, UNIT)?;
    let Some(tag) = tag else {
        return Ok(Value::None);
    };
    let mut items = read_hold_entries(c.vm, me, p, hold_ty, WILLOW_COMPONENT, UNIT, "PhaseLockHolds")?;
    let tag_val = Value::Object(Some(tag));
    let exists = items.iter().any(|v| {
        let Value::Struct(s) = v else { return false };
        s.fields.get(name_slot) == Some(&name) && s.fields.get(tag_slot) == Some(&tag_val)
    });
    if exists {
        return Ok(Value::None);
    }
    let mut entry = c
        .vm
        .space
        .classes
        .struct_defaults(hold_ty)
        .map_err(ow_object::heap::HeapError::from)?;
    if let Some(s) = entry.struct_mut() {
        s.fields[name_slot] = name;
        s.fields[tag_slot] = tag_val;
    }
    items.push(entry);
    let updated = Value::Array(Rc::new(items));
    c.vm.space
        .heap
        .check_write_in(&c.vm.space.classes, me, PropAddr::scalar(p), &[], &updated)
        .map_err(|e| error(format!("{UNIT}: {e}")))?;
    c.vm.space.write(me, PropAddr::scalar(p), updated)?;
    Ok(Value::None)
}

/// `WillowAIComponent.ReleasePhaseLock(name HoldName, Object Tag)` in Off (`NATIVE_HOLDS_AND_FUNC_NAME_GAPS.md` §2.1,
/// UNVERIFIED in game): removes every matching `(HoldName, Tag)` pair from `PhaseLockHolds` (`array<AIHoldData>`)
/// while preserving the exact relative order of all remaining entries, ignoring explicit `None` tag.
fn release_phase_lock(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    const UNIT: &str = "ReleasePhaseLock";
    let (me, p, struct_info) =
        hold_list_prop(c.vm, c.this, WILLOW_COMPONENT, UNIT, "PhaseLockHolds", true, RECORD_PHASE_LOCK)?;
    let Some((hold_ty, name_slot, tag_slot)) = struct_info else {
        return Err(error(format!("{UNIT}: {WILLOW_COMPONENT}.PhaseLockHolds is missing AIHoldData layout metadata")));
    };
    let (name, tag) = phase_lock_pair_arg(c, UNIT)?;
    let Some(tag) = tag else {
        return Ok(Value::None);
    };
    let mut items = read_hold_entries(c.vm, me, p, hold_ty, WILLOW_COMPONENT, UNIT, "PhaseLockHolds")?;
    let tag_val = Value::Object(Some(tag));
    let before_len = items.len();
    items.retain(|v| {
        let Value::Struct(s) = v else { return true };
        !(s.fields.get(name_slot) == Some(&name) && s.fields.get(tag_slot) == Some(&tag_val))
    });
    if items.len() == before_len {
        return Ok(Value::None);
    }
    let updated = Value::Array(Rc::new(items));
    c.vm.space
        .heap
        .check_write_in(&c.vm.space.classes, me, PropAddr::scalar(p), &[], &updated)
        .map_err(|e| error(format!("{UNIT}: {e}")))?;
    c.vm.space.write(me, PropAddr::scalar(p), updated)?;
    Ok(Value::None)
}

/// `<Kind>OnHold` on `list` (load-free, write-free, resident, scalar dynamic array, `AIComponent` hierarchy admission).
fn on_hold(list: &'static str) -> NativeFn {
    Rc::new(move |c: &mut NativeCall<'_>| Ok(Value::Bool(typed_hold_query_off(c.vm, c.this, list)?)))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "holds/spawn_attach_tests.rs"]
mod spawn_attach_tests;
