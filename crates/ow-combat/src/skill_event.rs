//! Owner: lane IMPL-NOTIFY-SKILL-EVENT-OFF (decision 2026-12-04-06). `SkillEffectManager.NotifySkillEvent` in
//! `ParityMode::Off`. AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` (#823) section 5
//! alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED
//! in the running game.** Reference binds nothing.
//!
//! **Preflight** (write-free, load-free, RNG-free; every refusal happens before any write so `bAllowSkillActivation`
//! stays unchanged and no refusal carries the partial-writes prefix):
//! - receiver (`this`) present (`VmError::Script`) and resident (typed `NotRead`);
//! - argument 0 (`EventType`) byte, argument 1 (`EventInstigator`) object or None, argument 4 (`Pipeline`) omitted /
//!   `Value::None` / `Value::Object(None)` (no damage data) or `Value::Object(Some(_))` (damage data), else
//!   `VmError::Script`;
//! - scalar `bAllowSkillActivation` bool declaration + stored `Value::Bool` + `Heap::check_write_in` dry-run;
//! - `ActiveSkills` dynamic array of objects + stored `Value::Array` of `Value::Object`; `None` entry is
//!   `VmError::Script`; non-resident entry is typed `NotRead` ([`SKILL_NOT_LOADED`]); each entry declares scalar
//!   `SkillInstigator` and `Definition` objects with stored `Value::Object` slots;
//! - `DeferredSkillActivationList` dynamic array of `WillowGame.SkillEffectManager.DeferredSkillActivationData`
//!   structs (matched by canonical `StructId` via `ClassTable::struct_by_path`) + stored `Value::Array` of matching
//!   `Value::Struct`;
//! - any matching skill (`SkillInstigator == EventInstigator`, including both `None`, and `Definition` set): unread
//!   event (`11, 14, 17..=22, 27..=29, 33, 35, 36, 40..=42`) or non-None `Pipeline` -> typed `NotRead`;
//!   read/no-handler event (`0..=10, 12, 13, 15, 16, 23..=26, 30..=32, 34, 37..=39, 43..=255`) with no damage data ->
//!   typed `NotPorted` ([`SKILL_HANDLER`]);
//! - non-empty `DeferredSkillActivationList` -> typed `NotPorted` ([`DEFERRED_ACTIVATIONS`]);
//! - supported path (no matching skill and empty deferred queue): writes `bAllowSkillActivation = true` and returns
//!   nothing.

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, NativeFn, Vm};
use ow_vm::error::VmError;

use crate::combat_music::bad;
use crate::hit::bind;

/// VM service recording the exact `FuncId` when THIS module installed `notify_skill_event_native`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InstalledSkillEvent(pub FuncId);

/// The record of the rule.
pub const RECORD: &str = "docs/verification/NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md (section 5)";
/// The script function path bound in Off.
pub const NOTIFY_SKILL_EVENT: &str = "WillowGame.SkillEffectManager.NotifySkillEvent";
/// Canonical struct path of `DeferredSkillActivationList`'s element.
pub const DEFERRED_ACTIVATION_STRUCT: &str = "WillowGame.SkillEffectManager.DeferredSkillActivationData";

pub const MANAGER_NOT_LOADED: &str = "NotifySkillEvent: the skill effect manager is not loaded";
pub const SKILL_NOT_LOADED: &str = "NotifySkillEvent: an active skill that is not loaded";
pub const SKILL_HANDLER: &str = "NotifySkillEvent: the skill's handler";
pub const DAMAGE_DATA_WRITE: &str = "NotifySkillEvent: the skill handler's damage-data write";
pub const DEFERRED_ACTIVATIONS: &str = "NotifySkillEvent: the deferred activations";

const WHAT: &str = "SkillEffectManager.NotifySkillEvent";

/// Whether `event` is one whose skill handler is unread or has an open response filter
/// (`NATIVE_CONTROLLER_LIST_AND_SKILL_EVENT.md` section 5.1; events 30, 34, 38, and 39 were read in
/// `NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` section 5.2, review r1 of #828; events 10, 31, and 32 were read in
/// `NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` section 3.2/3.3, #840).
pub fn is_unread_event(event: u8) -> bool {
    matches!(event, 11 | 14 | 17..=22 | 27..=29 | 33 | 35 | 36 | 40..=42)
}

fn resident_with(vm: &Vm, o: ObjRef, what: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm.space.classes.get_layout(x.class).is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::not_read(what, RECORD).into());
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(WHAT, format!("declares no {name}")))?;
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(format!("{WHAT}: {name} was skipped when decoded"), RECORD).into());
    }
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(WHAT, format!("{name} is declared as {other:?}, not {want}"))),
    }
}

fn scalar_object_slot(vm: &Vm, o: ObjRef, name: &str) -> Result<Option<ObjRef>, VmError> {
    let p = scalar_prop(vm, o, name, "a scalar object", |k| matches!(k, PropKind::Object { .. }))?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(WHAT, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

/// Read-only, write-free, load-free, RNG-free preflight matching [`notify_skill_event`]: validates `manager`,
/// `bAllowSkillActivation` writability, `ActiveSkills` residency/slots, `DeferredSkillActivationList`, and every
/// `NotRead` / `NotPorted` / `Script` refusal gate before any caller writes state. Returns the validated
/// `bAllowSkillActivation` property id.
pub fn preflight_notify_skill_event(
    vm: &Vm,
    manager: ObjRef,
    event_type: u8,
    instigator: Option<ObjRef>,
    has_pipeline: bool,
) -> Result<PropId, VmError> {
    resident_with(vm, manager, MANAGER_NOT_LOADED)?;

    // 1. Validate `bAllowSkillActivation` declaration, stored slot kind, and dry-run writability.
    let allow_prop = scalar_prop(vm, manager, "bAllowSkillActivation", "a scalar bool", |k| matches!(k, PropKind::Bool))?;
    match vm.space.read(manager, PropAddr::scalar(allow_prop))? {
        Value::Bool(_) => {}
        other => return Err(bad(WHAT, format!("bAllowSkillActivation holds {}, not a bool", other.kind_name()))),
    }
    vm.space
        .heap
        .check_write_in(&vm.space.classes, manager, PropAddr::scalar(allow_prop), &[], &Value::Bool(true))?;

    // 2. Validate `ActiveSkills` declaration and stored array elements.
    let skills_prop = scalar_prop(vm, manager, "ActiveSkills", "a dynamic array of objects", |k| {
        matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. }))
    })?;
    let skill_refs: Vec<ObjRef> = match vm.space.read(manager, PropAddr::scalar(skills_prop))? {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items.iter() {
                match item {
                    Value::Object(Some(o)) => out.push(*o),
                    Value::Object(None) => return Err(bad(WHAT, "ActiveSkills contains a None entry")),
                    other => {
                        return Err(bad(WHAT, format!("ActiveSkills contains {}, not an object", other.kind_name())));
                    }
                }
            }
            out
        }
        other => return Err(bad(WHAT, format!("ActiveSkills holds {}, not an array", other.kind_name()))),
    };

    // 3. Validate `DeferredSkillActivationList` declaration and stored array elements.
    let deferred_prop = scalar_prop(vm, manager, "DeferredSkillActivationList", "a dynamic array of structs", |k| {
        matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_)))
    })?;
    let expected_struct = match vm.space.classes.decl(deferred_prop).map(|d| &d.kind) {
        Some(PropKind::Array(inner)) => match **inner {
            PropKind::Struct(ty) => ty,
            _ => {
                return Err(bad(
                    WHAT,
                    "DeferredSkillActivationList element type is not a struct",
                ));
            }
        },
        _ => {
            return Err(bad(
                WHAT,
                "DeferredSkillActivationList is not declared as a dynamic array of structs",
            ));
        }
    };
    // Review r2 of #828 (finding 1): compare declared `StructId` against the canonical `StructId` resolved via
    // `ClassTable::struct_by_path` (handles `:` separator and casing while rejecting foreign same-name structs).
    let canonical_struct = vm
        .space
        .classes
        .struct_by_path(DEFERRED_ACTIVATION_STRUCT)
        .ok_or_else(|| bad(WHAT, format!("{DEFERRED_ACTIVATION_STRUCT} is not declared")))?;
    if expected_struct != canonical_struct {
        let got = vm
            .space
            .classes
            .struct_layout(expected_struct)
            .map_or_else(|| format!("{expected_struct:?}"), |l| l.path().to_string());
        return Err(bad(
            WHAT,
            format!("DeferredSkillActivationList element struct is {got}, expected {DEFERRED_ACTIVATION_STRUCT}"),
        ));
    }
    let deferred_non_empty = match vm.space.read(manager, PropAddr::scalar(deferred_prop))? {
        Value::Array(items) => {
            for item in items.iter() {
                match item {
                    Value::Struct(s) if s.ty == expected_struct => {}
                    Value::Struct(_) => {
                        return Err(bad(WHAT, "DeferredSkillActivationList contains a struct of the wrong type"));
                    }
                    other => {
                        return Err(bad(
                            WHAT,
                            format!("DeferredSkillActivationList contains {}, not a struct", other.kind_name()),
                        ));
                    }
                }
            }
            !items.is_empty()
        }
        other => {
            return Err(bad(WHAT, format!("DeferredSkillActivationList holds {}, not an array", other.kind_name())));
        }
    };

    // 4. Validate every `ActiveSkills` entry (residency + declared slots) and detect any match.
    let mut matched = false;
    for skill in skill_refs {
        resident_with(vm, skill, SKILL_NOT_LOADED)?;
        let skill_inst = scalar_object_slot(vm, skill, "SkillInstigator")?;
        let skill_def = scalar_object_slot(vm, skill, "Definition")?;
        if skill_inst == instigator && skill_def.is_some() {
            matched = true;
        }
    }

    // 5. Decide refusals before writing `bAllowSkillActivation`.
    if matched {
        if has_pipeline {
            return Err(NotYet::not_read(DAMAGE_DATA_WRITE, RECORD).into());
        }
        if is_unread_event(event_type) {
            return Err(NotYet::not_read(format!("NotifySkillEvent: the skill handler for event {event_type}"), RECORD).into());
        }
        return Err(NotYet::not_ported(SKILL_HANDLER, RECORD).into());
    }
    if deferred_non_empty {
        return Err(NotYet::not_ported(DEFERRED_ACTIVATIONS, RECORD).into());
    }

    Ok(allow_prop)
}

/// Core Off rule of `SkillEffectManager.NotifySkillEvent` after argument extraction (module documentation).
pub fn notify_skill_event(
    vm: &mut Vm,
    manager: ObjRef,
    event_type: u8,
    instigator: Option<ObjRef>,
    has_pipeline: bool,
) -> Result<(), VmError> {
    let allow_prop = preflight_notify_skill_event(vm, manager, event_type, instigator, has_pipeline)?;
    // 6. Supported path: no matching skill and empty deferred queue -> `bAllowSkillActivation = true`.
    vm.space.write(manager, PropAddr::scalar(allow_prop), Value::Bool(true))?;
    Ok(())
}

/// Native call entry point for `WillowGame.SkillEffectManager.NotifySkillEvent`.
pub fn notify_skill_event_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let manager = c.this.ok_or_else(|| bad(WHAT, "called without a receiver"))?;
    resident_with(c.vm, manager, MANAGER_NOT_LOADED)?;
    if c.arg_count() < 2 || !c.has(0) || !c.has(1) {
        return Err(bad(WHAT, format!("expected required EventType and EventInstigator arguments (got {})", c.arg_count())));
    }
    let event_type = match c.arg(0)? {
        Value::Byte(b) => *b,
        other => return Err(bad(WHAT, format!("EventType holds {}, not a byte", other.kind_name()))),
    };
    let instigator = match c.arg(1)? {
        Value::Object(o) => *o,
        Value::None => None,
        other => return Err(bad(WHAT, format!("EventInstigator holds {}, not an object or None", other.kind_name()))),
    };
    let has_pipeline = if c.arg_count() <= 4 || !c.has(4) {
        if c.arg_count() > 4 {
            match c.arg(4)? {
                Value::None | Value::Object(None) => false,
                other => return Err(bad(WHAT, format!("Pipeline holds {}, not an object or None", other.kind_name()))),
            }
        } else {
            false
        }
    } else {
        match c.arg(4)? {
            Value::None | Value::Object(None) => false,
            Value::Object(Some(_)) => true,
            other => return Err(bad(WHAT, format!("Pipeline holds {}, not an object or None", other.kind_name()))),
        }
    };
    notify_skill_event(c.vm, manager, event_type, instigator, has_pipeline)?;
    Ok(Value::None)
}

/// Marker service storing the canonical [`notify_skill_event_native`] `Rc` installed by [`register`] so callers
/// (such as `ClearAllStatusEffects`) can run [`preflight_notify_skill_event`] write-free whenever `f` dispatches
/// to this production body, without triggering the native shadow audit.
struct NotifySkillEventBinding(NativeFn);

/// Returns `true` when `f` is currently bound to the production [`notify_skill_event_native`] installed by
/// [`register`] (unaudited, read-only).
pub fn is_production_notify_skill_event(vm: &Vm, f: FuncId) -> Result<bool, VmError> {
    let Some(svc) = vm.service::<NotifySkillEventBinding>() else {
        return Ok(false);
    };
    let expected = svc
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("NotifySkillEventBinding"))?;
    let Some(d) = vm.function(f) else {
        return Ok(false);
    };
    let Some(key) = d.native_key.as_deref() else {
        return Ok(false);
    };
    let pkg = d.path.as_str().split('.').next().unwrap_or("");
    let Some(bound) = vm.native_in(pkg, key) else {
        return Ok(false);
    };
    Ok(Rc::ptr_eq(&bound, &expected.0))
}

/// Binds `WillowGame.SkillEffectManager.NotifySkillEvent` in Off (keep-existing). Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let was_bound = vm
        .find_function(NOTIFY_SKILL_EVENT)
        .ok()
        .is_some_and(|id| vm.is_bound_unaudited(id));
    let imp: NativeFn = Rc::new(notify_skill_event_native);
    bind(vm, NOTIFY_SKILL_EVENT, Rc::clone(&imp))?;
    if !was_bound
        && let Ok(id) = vm.find_function(NOTIFY_SKILL_EVENT)
        && vm.is_bound_unaudited(id)
    {
        if vm.service::<InstalledSkillEvent>().is_none() {
            vm.add_service(InstalledSkillEvent(id))?;
        }
        if vm.service::<NotifySkillEventBinding>().is_none() {
            vm.add_service(NotifySkillEventBinding(imp))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "skill_event_tests.rs"]
mod tests;
