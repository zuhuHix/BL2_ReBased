//! Owner: lane IMPL-BEHAVIOR-KERNEL-PID-REUSE. `Skill.Refresh` and `Skill.ForceRefresh` with
//! `WillowActionSkill` / `ActionSkillArchetype` completion handshake in `ParityMode::Off`, coded from
//! `docs/verification/NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md` section 4, `NATIVE_ACTION_SKILL.md`
//! section 12a, and `NATIVE_SKILLS.md` section 4.5 (clean room; no executable or `local/analysis/` read).
//! AI-assisted (Antigravity). **UNVERIFIED in the running game.**
//!
//! `ParityMode::Reference` is unchanged (neither native is bound).

use std::rc::Rc;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{FuncId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;
use ow_world::world::mapload::game_info::WriteMark;

use super::{script_error, skill_state_of_byte};
use crate::skills::SkillState;

/// The native function path of `Skill.Refresh`.
pub const SKILL_REFRESH: &str = "WillowGame.Skill.Refresh";
/// The native function path of `Skill.ForceRefresh`.
pub const SKILL_FORCE_REFRESH: &str = "WillowGame.Skill.ForceRefresh";
/// The verification record for these bindings.
pub const RECORD: &str = "NATIVE_SKILL_EVENT_DISPATCH_AND_STATUS_CLEAR.md (section 4)";

/// Binds `WillowGame.Skill.Refresh` and `WillowGame.Skill.ForceRefresh` in `ParityMode::Off` only.
/// `ParityMode::Reference` stays unchanged.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    ow_combat::hit::bind(
        vm,
        SKILL_REFRESH,
        Rc::new(|c: &mut NativeCall<'_>| {
            let skill = c
                .this
                .ok_or_else(|| script_error(SKILL_REFRESH, "called without a receiver"))?;
            refresh_impl(c.vm, skill, false, SKILL_REFRESH)?;
            Ok(Value::None)
        }),
    )?;
    ow_combat::hit::bind(
        vm,
        SKILL_FORCE_REFRESH,
        Rc::new(|c: &mut NativeCall<'_>| {
            let skill = c
                .this
                .ok_or_else(|| script_error(SKILL_FORCE_REFRESH, "called without a receiver"))?;
            refresh_impl(c.vm, skill, true, SKILL_FORCE_REFRESH)?;
            Ok(Value::None)
        }),
    )
}

/// Runs `Skill.Refresh` on `skill` (in `Off`; callable directly from Rust callers and tests).
pub fn refresh(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    refresh_impl(vm, skill, false, SKILL_REFRESH)
}

/// Runs `Skill.ForceRefresh` on `skill` (sets `bForceRefreshModifiersNextTick` and refreshes immediately).
pub fn force_refresh(vm: &mut Vm, skill: ObjRef) -> Result<(), VmError> {
    refresh_impl(vm, skill, true, SKILL_FORCE_REFRESH)
}

// ---------------------------------------------------------------------------------------------------------------
// Preflight helpers (write-free, load-free, dispatch-free)
// ---------------------------------------------------------------------------------------------------------------

fn require_resident(vm: &Vm, obj: ObjRef, label: &str, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(obj)?;
    let short_slots = vm
        .space
        .classes
        .get_layout(entry.class)
        .is_some_and(|l| entry.slots.len() < l.slot_count() as usize);
    if short_slots || vm.defs.is_unloaded(&vm.space, obj) || vm.defs.is_failed(&vm.space, obj) {
        return Err(NotYet::not_read(format!("{what}: {label} is not resident (a load is a write)"), RECORD).into());
    }
    Ok(())
}

fn scalar_prop(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, PropKind), VmError> {
    let class = vm.space.heap.get(obj)?.class;
    let Some(prop) = vm.space.prop(class, name) else {
        return Err(script_error(what, format!("missing property {name}")));
    };
    let Some(decl) = vm.space.classes.decl(prop) else {
        return Err(script_error(what, format!("property {name} has no declaration")));
    };
    if decl.array_dim != 1 {
        return Err(script_error(
            what,
            format!("{name}: expected scalar (array_dim == 1), found {}", decl.array_dim),
        ));
    }
    Ok((prop, decl.kind.clone()))
}

fn read_byte(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, u8), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Byte { .. }) {
        return Err(script_error(what, format!("{name}: expected byte property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Byte(b) => Ok((prop, *b)),
        other => Err(script_error(
            what,
            format!("{name}: expected byte, found {}", other.kind_name()),
        )),
    }
}

fn read_bool(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, bool), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Bool) {
        return Err(script_error(what, format!("{name}: expected bool property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Bool(b) => Ok((prop, *b)),
        other => Err(script_error(
            what,
            format!("{name}: expected bool, found {}", other.kind_name()),
        )),
    }
}

fn read_finite_float(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Float) {
        return Err(script_error(what, format!("{name}: expected float property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok((prop, *f)),
        Value::Float(f) => Err(script_error(what, format!("{name}: non-finite float ({f})"))),
        other => Err(script_error(
            what,
            format!("{name}: expected float, found {}", other.kind_name()),
        )),
    }
}

/// Reads a scalar float-attribute property (`FloatAttributeProperty` -> `PropKind::FloatAttribute`) whose current
/// effective value is a finite `f32` (#835 §4.2: `Skill.Duration`).
fn read_finite_float_attr(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::FloatAttribute) {
        return Err(script_error(what, format!("{name}: expected float attribute property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Float(f) if f.is_finite() => Ok((prop, *f)),
        Value::Float(f) => Err(script_error(what, format!("{name}: non-finite float ({f})"))),
        other => Err(script_error(
            what,
            format!("{name}: expected float attribute value, found {}", other.kind_name()),
        )),
    }
}

fn find_loaded_method_or_not_read(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<FuncId, VmError> {
    let entry = vm.space.heap.get(obj)?;
    match vm.find_loaded_method(entry.class, name, entry.state) {
        Some(Some(f)) => Ok(f),
        Some(None) => Err(NotYet::not_read(
            format!("{what}: {} declares no {name}", ow_attr::eval::class_path(&vm.space, obj)),
            RECORD,
        )
        .into()),
        None => Err(NotYet::not_read(
            format!(
                "{what}: code of {name} on {} is not loaded (a load is a write)",
                ow_attr::eval::class_path(&vm.space, obj)
            ),
            RECORD,
        )
        .into()),
    }
}

fn read_obj(vm: &Vm, obj: ObjRef, name: &str, what: &str) -> Result<(PropId, Option<ObjRef>), VmError> {
    let (prop, kind) = scalar_prop(vm, obj, name, what)?;
    if !matches!(kind, PropKind::Object { .. }) {
        return Err(script_error(what, format!("{name}: expected object property")));
    }
    match vm.space.read(obj, PropAddr::scalar(prop))? {
        Value::Object(o) => Ok((prop, *o)),
        Value::None => Ok((prop, None)),
        other => Err(script_error(
            what,
            format!("{name}: expected object, found {}", other.kind_name()),
        )),
    }
}

fn world_info_resident(vm: &Vm, what: &str) -> Result<ObjRef, VmError> {
    let Some(actors) = vm.service::<Actors>() else {
        return Err(NotYet::not_read(format!("{what}: WorldInfo is not resident (no Actors service)"), RECORD).into());
    };
    let wi = actors
        .try_borrow()
        .map_err(|_| VmError::ServiceBorrowed("Actors"))?
        .world_info();
    let Some(wi) = wi else {
        return Err(NotYet::not_read(format!("{what}: WorldInfo is not resident"), RECORD).into());
    };
    require_resident(vm, wi, "WorldInfo", what)?;
    Ok(wi)
}

fn check_write(vm: &Vm, obj: ObjRef, prop: PropId, value: &Value) -> Result<(), VmError> {
    vm.space
        .heap
        .check_write_in(&vm.space.classes, obj, PropAddr::scalar(prop), &[], value)?;
    Ok(())
}

fn write_scalar(vm: &mut Vm, obj: ObjRef, prop: PropId, value: Value) -> Result<(), VmError> {
    vm.space.write(obj, PropAddr::scalar(prop), value)?;
    Ok(())
}

struct Plan {
    skill_state_prop: PropId,
    start_time_prop: PropId,
    start_time: f32,
    duration: f32,
    next_ctx_prop: PropId,
    next_ctx_time: f32,
    force_flag_prop: PropId,
    wants_deact_prop: PropId,
    wants_deact: bool,
    cached_as_prop: PropId,
    cached_as: Option<ObjRef>,
    resolved_as: Option<ObjRef>,
    now: f32,
    duration_type: u8,
    do_not_shift: bool,
    auto_update_contexts: bool,
    update_interval: f32,
    has_archetype: bool,
    skill_effects_prop: Option<PropId>,
}

/// Write-free, load-free, dispatch-free preflight (#835 §4.2). Takes `&Vm` so preflight can never write or load.
/// Returns `Ok(None)` when the skill is `Deactivated` or has `Definition == None` (exact no-op).
fn preflight(vm: &Vm, skill: ObjRef, what: &str) -> Result<Option<Plan>, VmError> {
    // 1. Receiver resident and a `WillowGame.Skill`.
    require_resident(vm, skill, "receiver Skill", what)?;
    if !crate::skills::is_a(&vm.space, skill, "WillowGame.Skill")? {
        return Err(script_error(what, "receiver is not a WillowGame.Skill"));
    }

    // 2. Scalar declarations on `Skill`.
    let (skill_state_prop, state_byte) = read_byte(vm, skill, "SkillState", what)?;
    let state = skill_state_of_byte(state_byte)
        .ok_or_else(|| script_error(what, format!("SkillState {state_byte} outside ESkillState")))?;
    let (_, definition) = read_obj(vm, skill, "Definition", what)?;
    let (start_time_prop, start_time) = read_finite_float(vm, skill, "StartTime", what)?;
    let (_, duration) = read_finite_float_attr(vm, skill, "Duration", what)?;
    let (next_ctx_prop, next_ctx_time) = read_finite_float(vm, skill, "NextContextUpdateTime", what)?;
    let (force_flag_prop, _) = read_bool(vm, skill, "bForceRefreshModifiersNextTick", what)?;
    let (wants_deact_prop, wants_deact) = read_bool(vm, skill, "bWantsToDeactivate", what)?;
    let (_, instigator) = read_obj(vm, skill, "SkillInstigator", what)?;
    let (cached_as_prop, cached_as) = read_obj(vm, skill, "CachedActionSkill", what)?;

    // Optional `SkillEffects` array declaration (for checking non-empty context refresh).
    let skill_effects_prop = {
        let class = vm.space.heap.get(skill)?.class;
        if let Some(p) = vm.space.prop(class, "SkillEffects") {
            let decl = vm
                .space
                .classes
                .decl(p)
                .ok_or_else(|| script_error(what, "SkillEffects has no declaration"))?;
            if !matches!(decl.kind, PropKind::Array(_)) {
                return Err(script_error(what, "SkillEffects: expected dynamic array"));
            }
            Some(p)
        } else {
            None
        }
    };

    // 3. Early no-op exit when Deactivated or Definition == None.
    let Some(definition) = definition else {
        return Ok(None);
    };
    if state == SkillState::Deactivated {
        return Ok(None);
    }

    // 4. Resident `Definition` and `WorldInfo`, plus definition scalar fields.
    require_resident(vm, definition, "Definition", what)?;
    let wi = world_info_resident(vm, what)?;
    let (_, now) = read_finite_float(vm, wi, "TimeSeconds", what)?;

    let (_, duration_type) = read_byte(vm, definition, "DurationType", what)?;
    let (_, do_not_shift) = read_bool(vm, definition, "bDoNotShiftPastCurrentTime", what)?;
    let (_, auto_update_contexts) = read_bool(vm, definition, "bAutoUpdateContexts", what)?;
    let (_, update_interval) = read_finite_float(vm, definition, "SkillEffectUpdateIterval", what)?;
    let (_, archetype) = read_obj(vm, definition, "ActionSkillArchetype", what)?;
    let has_archetype = archetype.is_some();

    let next_update = now + update_interval;
    if !next_update.is_finite() {
        return Err(script_error(
            what,
            format!("NextContextUpdateTime overflow ({now} + {update_interval})"),
        ));
    }

    // 5. Timed expiration preflight when ActionSkillArchetype != None.
    let effective_start = if now < start_time && do_not_shift {
        now
    } else {
        start_time
    };
    let effective_duration = duration.max(0.0);
    let timed_expired = duration_type != 0 && effective_start + effective_duration <= now;

    let mut resolved_as = cached_as;
    if timed_expired && has_archetype {
        if let Some(act) = cached_as {
            require_resident(vm, act, "CachedActionSkill", what)?;
        } else if let Some(inst) = instigator {
            require_resident(vm, inst, "SkillInstigator", what)?;
            if crate::skills::is_a(&vm.space, inst, "WillowGame.WillowPlayerController")? {
                let (_, pawn) = read_obj(vm, inst, "Pawn", what)?;
                if let Some(p) = pawn {
                    require_resident(vm, p, "Controller.Pawn", what)?;
                    if crate::skills::is_a(&vm.space, p, "WillowGame.WillowPawn")? {
                        let (_, my_as) = read_obj(vm, p, "MyActionSkill", what)?;
                        if let Some(act) = my_as {
                            require_resident(vm, act, "Pawn.MyActionSkill", what)?;
                        }
                        resolved_as = my_as;
                    }
                }
            }
        }
        if let Some(act) = resolved_as {
            check_write(vm, skill, cached_as_prop, &Value::Object(Some(act)))?;
            check_write(vm, skill, cached_as_prop, &Value::Object(None))?;
            check_write(vm, skill, wants_deact_prop, &Value::Bool(true))?;
            // Presence check only; `commit` re-resolves each method against the action skill's current state.
            if !wants_deact {
                let _ = find_loaded_method_or_not_read(vm, act, "OnActionSkillWantsToDeactivate", what)?;
            }
            let _ = find_loaded_method_or_not_read(vm, act, "IsDeactivateBlocked", what)?;
        }
    }

    // 6. Check that `Skill` state-transition script methods are loaded before any write.
    for method in ["Deactivate", "Resume", "Pause"] {
        let _ = find_loaded_method_or_not_read(vm, skill, method, what)?;
    }

    // 7. Dry-run writes to `StartTime`, `bForceRefreshModifiersNextTick`, and `NextContextUpdateTime`.
    check_write(vm, skill, start_time_prop, &Value::Float(effective_start))?;
    check_write(vm, skill, force_flag_prop, &Value::Bool(true))?;
    check_write(vm, skill, force_flag_prop, &Value::Bool(false))?;
    check_write(vm, skill, next_ctx_prop, &Value::Float(next_update))?;

    Ok(Some(Plan {
        skill_state_prop,
        start_time_prop,
        start_time,
        duration,
        next_ctx_prop,
        next_ctx_time,
        force_flag_prop,
        wants_deact_prop,
        wants_deact,
        cached_as_prop,
        cached_as,
        resolved_as,
        now,
        duration_type,
        do_not_shift,
        auto_update_contexts,
        update_interval,
        has_archetype,
        skill_effects_prop,
    }))
}

fn call_void(vm: &mut Vm, obj: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    let f = find_loaded_method_or_not_read(vm, obj, name, what)?;
    vm.call(f, Some(obj), Vec::new())?;
    Ok(())
}

fn call_bool_fn(vm: &mut Vm, obj: ObjRef, f: FuncId, name: &str, what: &str) -> Result<bool, VmError> {
    match vm.call(f, Some(obj), Vec::new())?.ret {
        Value::Bool(b) => Ok(b),
        other => Err(script_error(
            what,
            format!("{name} returned {}, expected bool", other.kind_name()),
        )),
    }
}

fn refresh_impl(vm: &mut Vm, skill: ObjRef, force: bool, what: &str) -> Result<(), VmError> {
    let Some(plan) = preflight(vm, skill, what)? else {
        return Ok(());
    };
    let mark = WriteMark::now(vm);
    match commit(vm, skill, force, plan, what) {
        Err(VmError::NotYet(n)) if mark.moved(vm) => Err(n.after_partial_writes().into()),
        other => other,
    }
}

fn commit(vm: &mut Vm, skill: ObjRef, force: bool, plan: Plan, what: &str) -> Result<(), VmError> {
    // ForceRefresh sets `bForceRefreshModifiersNextTick = true` BEFORE evaluating constraints (#835 §4.1),
    // so constraint callbacks see the updated flag and any post-write constraint refusal carries `after_partial_writes`.
    if force {
        write_scalar(vm, skill, plan.force_flag_prop, Value::Bool(true))?;
    }

    let mut new_state = super::calculate_state(vm, skill, false)?;

    // Timed expiration check (#835 §4.1 step 3).
    if plan.duration_type != 0 {
        let mut effective_start = plan.start_time;
        if plan.now < plan.start_time && plan.do_not_shift {
            write_scalar(vm, skill, plan.start_time_prop, Value::Float(plan.now))?;
            effective_start = plan.now;
        }
        let effective_duration = plan.duration.max(0.0);
        if effective_start + effective_duration <= plan.now {
            if !plan.has_archetype {
                new_state = SkillState::Deactivated;
            } else {
                if plan.cached_as.is_none()
                    && let Some(act) = plan.resolved_as
                {
                    write_scalar(vm, skill, plan.cached_as_prop, Value::Object(Some(act)))?;
                }
                // #835 §4.1 correction to NATIVE_ACTION_SKILL.md §12a: if CachedActionSkill is still None,
                // jump past expiration (do NOT deactivate on the timer alone).
                if let Some(act) = plan.resolved_as {
                    if !plan.wants_deact {
                        let f_wants =
                            find_loaded_method_or_not_read(vm, act, "OnActionSkillWantsToDeactivate", what)?;
                        vm.call(f_wants, Some(act), Vec::new())?;
                        write_scalar(vm, skill, plan.wants_deact_prop, Value::Bool(true))?;
                    }
                    let f_blocked = find_loaded_method_or_not_read(vm, act, "IsDeactivateBlocked", what)?;
                    let blocked = call_bool_fn(vm, act, f_blocked, "IsDeactivateBlocked", what)?;
                    if !blocked {
                        write_scalar(vm, skill, plan.cached_as_prop, Value::Object(None))?;
                        new_state = SkillState::Deactivated;
                    }
                }
            }
        }
    }

    // Dispatch state transition script when new_state differs from current SkillState.
    let cur_state = match vm.space.read(skill, PropAddr::scalar(plan.skill_state_prop))? {
        Value::Byte(b) => skill_state_of_byte(*b)
            .ok_or_else(|| script_error(what, format!("SkillState {b} outside ESkillState")))?,
        other => {
            return Err(script_error(
                what,
                format!("SkillState: expected byte, found {}", other.kind_name()),
            ));
        }
    };
    if new_state != cur_state {
        let method = match new_state {
            SkillState::Deactivated => "Deactivate",
            SkillState::Active => "Resume",
            SkillState::Paused => "Pause",
        };
        call_void(vm, skill, method, what)?;
    }

    // Context / modifier refresh tail (NATIVE_SKILLS.md §4.5).
    let final_state = match vm.space.read(skill, PropAddr::scalar(plan.skill_state_prop))? {
        Value::Byte(b) => skill_state_of_byte(*b)
            .ok_or_else(|| script_error(what, format!("SkillState {b} outside ESkillState")))?,
        other => {
            return Err(script_error(
                what,
                format!("SkillState: expected byte, found {}", other.kind_name()),
            ));
        }
    };
    let force_now = match vm.space.read(skill, PropAddr::scalar(plan.force_flag_prop))? {
        Value::Bool(b) => *b,
        other => {
            return Err(script_error(
                what,
                format!(
                    "bForceRefreshModifiersNextTick: expected bool, found {}",
                    other.kind_name()
                ),
            ));
        }
    };
    if final_state != SkillState::Deactivated
        && (force_now || (plan.auto_update_contexts && plan.now >= plan.next_ctx_time))
    {
        if let Some(effects_prop) = plan.skill_effects_prop {
            let effects = vm.space.read(skill, PropAddr::scalar(effects_prop))?;
            if let Some(items) = effects.elements()
                && !items.is_empty()
            {
                return Err(NotYet::not_read(
                    format!("{what}: non-empty SkillEffects modifier/context refresh (AdjustModifiers not ported)"),
                    RECORD,
                )
                .into());
            }
        }
        write_scalar(vm, skill, plan.force_flag_prop, Value::Bool(false))?;
        write_scalar(
            vm,
            skill,
            plan.next_ctx_prop,
            Value::Float(plan.now + plan.update_interval),
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "refresh_tests.rs"]
mod tests;
