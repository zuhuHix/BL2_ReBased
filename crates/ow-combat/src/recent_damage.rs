//! Owner: lane IMPL-RECENT-DAMAGE-SHIELD (decision 2026-12-04-12). `Engine.DamageTypeDefinition.RecordRecentDamage`
//! and the shield-stage `RecentDamage` / `Controller.NotifyRecentDamage` helpers in `ParityMode::Off`. AI-assisted
//! (Antigravity / Gemini 4 Neon).
//!
//! **Clean room.** Implemented from `docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md` (#827, section 3) and
//! decision `2026-12-04-05` alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output.
//! **Every rule is UNVERIFIED in the running game.** Reference keeps `hit.rs`'s existing behavior unchanged.
//!
//! - **`Engine.DamageTypeDefinition.RecordRecentDamage(out RecentDamage, Damage, DamageInstigator, DamageTypeDefinition,
//!   optional bWasShieldDamage)`** ([`record_recent_damage_off`]): write-free, load-free preflight verifying exact struct
//!   type `Engine.DamageTypeDefinition.RecentDamageTracker`, `array_dim == 1` on any aliased destination property and on
//!   all three float fields (`TotalDamage`, `HealthDamage`, `ShieldDamage`), finite `Damage`, stored floats and sums,
//!   and `NativeCall::check_out(0, &updated)` (mapping malformed out storage to `VmError::Script`) before committing
//!   `c.set_out(0, updated)`. Ignores `DamageInstigator` and `DamageTypeDefinition` without loading them.
//! - **`Pawn.RecentDamage` shield-stage update** ([`plan_pawn_recent_damage`]): validates scalar `RecentDamage` struct
//!   of exact type `Engine.DamageTypeDefinition.RecentDamageTracker`, finite sums (`TotalDamage += dealt`,
//!   `ShieldDamage += dealt`), and `Heap::check_write_in` before any write.
//! - **`Controller.NotifyRecentDamage` dispatch** ([`plan_notify_recent_damage`], [`commit_notify_recent_damage`]):
//!   None -> no-op; non-resident -> typed `NotRead` (never loaded); `WillowMind` checks `MyWillowPawn` (or `Pawn`) ->
//!   `WillowAIPawn.PlayerMaster` (None -> no-op, `WillowPlayerController` -> player case); non-player `Controller` ->
//!   no-op; `WillowPlayerController` -> logged no-op when [`HeadlessRecentDamageHudNoOp`] is explicitly enabled (hub
//!   ruling `2026-12-04-05`), else typed `NotRead` ([`HUD_FEEDBACK`]).

use ow_core::{NotYet, ObjectPath, ParityMode};
use ow_object::ids::{ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;

use crate::combat_music::{bad, is_a};
use crate::hit::bind_fn;
use crate::links34_tail::resident;

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md (section 3)";
/// The script native path for `RecordRecentDamage`.
pub const RECORD_RECENT_DAMAGE: &str = "Engine.DamageTypeDefinition.RecordRecentDamage";
/// Exact struct path of `RecentDamageTracker`.
pub const TRACKER_STRUCT: &str = "Engine.DamageTypeDefinition.RecentDamageTracker";
/// Refusal text for `WillowPlayerController.NotifyRecentDamage` when headless presentation is off.
pub const HUD_FEEDBACK: &str = "WillowPlayerController.NotifyRecentDamage: the HUD damage feedback";
/// Refusal text for `Controller.NotifyRecentDamage` on an unknown/unread controller class.
pub const NOTIFY_OTHER_CONTROLLER: &str =
    "Controller.NotifyRecentDamage: a controller class outside Controller, WillowMind and WillowPlayerController";
/// Harness log line per headless `WillowPlayerController.NotifyRecentDamage` resist-flag no-op (hub ruling `2026-12-04-05`).
pub const HEADLESS_RESIST_NOTIFY_LINE: &str = "harness input: WillowPlayerController.NotifyRecentDamage (resist): \
     headless Off presentation no-op (hub ruling 2026-12-04-05; UNVERIFIED)";
/// Harness log line per headless `WillowPlayerController.NotifyRecentDamage` post-absorption no-op (hub ruling `2026-12-04-05`).
pub const HEADLESS_NOTIFY_LINE: &str = "harness input: WillowPlayerController.NotifyRecentDamage: headless Off \
     presentation no-op (hub ruling 2026-12-04-05; UNVERIFIED)";
/// Harness set-up log line when [`enable_headless_recent_damage_hud_no_op`] turns the setting on.
pub const HEADLESS_NOTIFY_SETUP: &str = "harness input: the world turns on headless Off presentation no-op for \
     WillowPlayerController.NotifyRecentDamage (hub ruling 2026-12-04-05; UNVERIFIED)";

const WHAT_RECORD: &str = "DamageTypeDefinition.RecordRecentDamage";

/// Explicit headless Off presentation setting for `WillowPlayerController.NotifyRecentDamage` (hub ruling
/// `2026-12-04-05`). Off only; never bypasses an unresolved shield-penetration roll.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadlessRecentDamageHudNoOp;

/// Turns [`HeadlessRecentDamageHudNoOp`] on in Off, logging [`HEADLESS_NOTIFY_SETUP`] (Reference refuses).
pub fn enable_headless_recent_damage_hud_no_op(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessRecentDamageHudNoOp".to_string(),
            reason: "the headless NotifyRecentDamage presentation no-op is an Off harness setting; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessRecentDamageHudNoOp)?;
    vm.log.push(HEADLESS_NOTIFY_SETUP.to_string());
    Ok(())
}

/// Planned post-absorption / resist-flag action for `Controller.NotifyRecentDamage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyAction {
    /// Nothing to log or execute (None instigator, plain `Controller`, or `WillowMind` without a player master).
    None,
    /// `WillowPlayerController` (direct or via `WillowMind` player master) under [`HeadlessRecentDamageHudNoOp`].
    HeadlessHudNoOp,
}

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not scalar {want}"))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let p = scalar_prop(vm, o, name, "an object", |k| matches!(k, PropKind::Object { .. }), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

/// Validates a `RecentDamageTracker` struct value (exact struct path `Engine.DamageTypeDefinition.RecentDamageTracker`,
/// all three float fields declared with `array_dim == 1` and stored finite `Value::Float`, finite `damage` and finite
/// sums) and returns the updated `Value::Struct`. Write-free and load-free.
pub fn validate_and_update_tracker(
    vm: &Vm,
    tracker: &Value,
    damage: f32,
    was_shield: bool,
    what: &str,
) -> Result<Value, VmError> {
    if !damage.is_finite() {
        return Err(bad(what, format!("Damage is not finite ({damage})")));
    }
    let Value::Struct(s) = tracker else {
        return Err(bad(what, format!("RecentDamage holds {}, not a struct", tracker.kind_name())));
    };
    let layout = vm
        .space
        .classes
        .struct_layout(s.ty)
        .ok_or_else(|| bad(what, "RecentDamage's struct type has no layout"))?;
    let expected = ObjectPath::parse(TRACKER_STRUCT).expect("static tracker struct path");
    if layout.path() != &expected {
        return Err(bad(what, format!("RecentDamage has struct type {}, expected {TRACKER_STRUCT}", layout.path())));
    }
    let field_slot = |name: &str| -> Result<(usize, f32), VmError> {
        let (slot, d) = vm
            .space
            .names
            .find(name)
            .and_then(|n| layout.field(n))
            .ok_or_else(|| bad(what, format!("{TRACKER_STRUCT} declares no {name}")))?;
        if d.array_dim != 1 || !matches!(d.kind, PropKind::Float) {
            return Err(bad(what, format!("{name} is declared as {:?}[{}], not a scalar float", d.kind, d.array_dim)));
        }
        let idx = slot as usize;
        match s.fields.get(idx) {
            Some(Value::Float(v)) if v.is_finite() => Ok((idx, *v)),
            Some(Value::Float(v)) => Err(bad(what, format!("{name} is not finite ({v})"))),
            Some(other) => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
            None => Err(bad(what, format!("{name} slot {idx} out of bounds"))),
        }
    };
    let (total_idx, total) = field_slot("TotalDamage")?;
    let (health_idx, health) = field_slot("HealthDamage")?;
    let (shield_idx, shield) = field_slot("ShieldDamage")?;

    let new_total = total + damage;
    if !new_total.is_finite() {
        return Err(bad(what, format!("TotalDamage + Damage ({total} + {damage}) is not finite")));
    }
    let (part_idx, part_name, part_val) = if was_shield {
        (shield_idx, "ShieldDamage", shield)
    } else {
        (health_idx, "HealthDamage", health)
    };
    let new_part = part_val + damage;
    if !new_part.is_finite() {
        return Err(bad(what, format!("{part_name} + Damage ({part_val} + {damage}) is not finite")));
    }

    let mut updated = (**s).clone();
    updated.fields[total_idx] = Value::Float(new_total);
    updated.fields[part_idx] = Value::Float(new_part);
    Ok(Value::structure(updated.ty, updated.fields))
}

fn map_out_err(what: &str, e: VmError) -> VmError {
    match e {
        VmError::NotYet(n) => VmError::NotYet(n),
        VmError::Script { function, message } => VmError::Script { function, message },
        other => bad(what, other.to_string()),
    }
}

/// Off native body of `Engine.DamageTypeDefinition.RecordRecentDamage` (section 3.1).
pub fn record_recent_damage_off(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if c.arg_count() < 2 {
        return Err(bad(WHAT_RECORD, format!("expected at least 2 arguments, got {}", c.arg_count())));
    }
    // Reject fixed-array destinations (`array_dim > 1`), including nested `Place::In` aliases such as `Holder.Trackers[0]`
    // (review r1 of #834, finding 6).
    if let Some(dim) = c.arg_out_array_dim(0)
        && dim != 1
    {
        return Err(bad(
            WHAT_RECORD,
            format!("out RecentDamage aliases storage declared with array_dim == {dim}, not scalar (array_dim == 1)"),
        ));
    }
    let tracker = c.arg(0).map_err(|e| map_out_err(WHAT_RECORD, e))?;
    let damage = match c.arg(1).map_err(|e| map_out_err(WHAT_RECORD, e))? {
        Value::Float(f) if f.is_finite() => *f,
        Value::Float(f) => return Err(bad(WHAT_RECORD, format!("Damage is not finite ({f})"))),
        other => return Err(bad(WHAT_RECORD, format!("Damage holds {}, not a float", other.kind_name()))),
    };
    let was_shield = if c.arg_count() <= 4 || !c.has(4) {
        if c.arg_count() > 4 {
            match c.arg(4).map_err(|e| map_out_err(WHAT_RECORD, e))? {
                Value::None | Value::Bool(false) => false,
                Value::Bool(true) => true,
                other => return Err(bad(WHAT_RECORD, format!("bWasShieldDamage holds {}, not a bool", other.kind_name()))),
            }
        } else {
            false
        }
    } else {
        match c.arg(4).map_err(|e| map_out_err(WHAT_RECORD, e))? {
            Value::Bool(b) => *b,
            other => return Err(bad(WHAT_RECORD, format!("bWasShieldDamage holds {}, not a bool", other.kind_name()))),
        }
    };
    // Arguments 2 (DamageInstigator) and 3 (DamageTypeDefinition) are ignored and never loaded.
    let updated = validate_and_update_tracker(c.vm, tracker, damage, was_shield, WHAT_RECORD)?;
    c.check_out(0, &updated).map_err(|e| map_out_err(WHAT_RECORD, e))?;
    c.set_out(0, updated).map_err(|e| map_out_err(WHAT_RECORD, e))?;
    Ok(Value::None)
}

/// Validates `pawn.RecentDamage` (scalar struct of exact type `Engine.DamageTypeDefinition.RecentDamageTracker`),
/// computes the shield-damage update (`TotalDamage += dealt`, `ShieldDamage += dealt`), and dry-runs
/// `Heap::check_write_in`. Write-free and load-free.
pub fn plan_pawn_recent_damage(vm: &Vm, pawn: ObjRef, dealt: f32, what: &str) -> Result<(PropId, Value), VmError> {
    resident(vm, pawn)?;
    let expected = ObjectPath::parse(TRACKER_STRUCT).expect("static tracker struct path");
    let prop = scalar_prop(vm, pawn, "RecentDamage", "a RecentDamageTracker struct", |k| matches!(k, PropKind::Struct(_)), what)?;
    match vm.space.classes.decl(prop).map(|d| &d.kind) {
        Some(PropKind::Struct(ty)) => {
            let layout = vm
                .space
                .classes
                .struct_layout(*ty)
                .ok_or_else(|| bad(what, "RecentDamage's declared struct has no layout"))?;
            if layout.path() != &expected {
                return Err(bad(what, format!("RecentDamage is declared as {}, expected {TRACKER_STRUCT}", layout.path())));
            }
        }
        _ => unreachable!("checked above"),
    }
    let current = vm.space.read(pawn, PropAddr::scalar(prop))?;
    let updated = validate_and_update_tracker(vm, current, dealt, true, what)?;
    vm.space
        .heap
        .check_write_in(&vm.space.classes, pawn, PropAddr::scalar(prop), &[], &updated)
        .map_err(|e| bad(what, e.to_string()))?;
    Ok((prop, updated))
}

fn check_player_controller_notify(vm: &Vm) -> Result<NotifyAction, VmError> {
    if vm.service::<HeadlessRecentDamageHudNoOp>().is_some() {
        Ok(NotifyAction::HeadlessHudNoOp)
    } else {
        Err(NotYet::not_read(HUD_FEEDBACK, RECORD).into())
    }
}

/// Write-free, load-free preflight for `Controller.NotifyRecentDamage` (section 3.2).
pub fn plan_notify_recent_damage(vm: &Vm, instigator: Option<ObjRef>, what: &str) -> Result<NotifyAction, VmError> {
    let Some(inst) = instigator else {
        return Ok(NotifyAction::None);
    };
    resident(vm, inst)?;
    if is_a(vm, inst, "WillowGame.WillowPlayerController")? {
        return check_player_controller_notify(vm);
    }
    if is_a(vm, inst, "WillowGame.WillowMind")? {
        let class = vm.space.heap.get(inst)?.class;
        let has_my_pawn = vm.space.prop(class, "MyWillowPawn").is_some();
        let has_pawn = vm.space.prop(class, "Pawn").is_some();
        if !has_my_pawn && !has_pawn {
            return Err(bad(what, "WillowMind declares neither MyWillowPawn nor Pawn"));
        }
        let ai_pawn = if has_my_pawn {
            let p = scalar_object(vm, inst, "MyWillowPawn", what)?;
            if p.is_some() {
                p
            } else if has_pawn {
                scalar_object(vm, inst, "Pawn", what)?
            } else {
                None
            }
        } else {
            scalar_object(vm, inst, "Pawn", what)?
        };
        let Some(ai_pawn) = ai_pawn else {
            return Ok(NotifyAction::None);
        };
        resident(vm, ai_pawn)?;
        if !is_a(vm, ai_pawn, "WillowGame.WillowAIPawn")? {
            return Ok(NotifyAction::None);
        }
        let Some(master) = scalar_object(vm, ai_pawn, "PlayerMaster", what)? else {
            return Ok(NotifyAction::None);
        };
        resident(vm, master)?;
        if is_a(vm, master, "WillowGame.WillowPlayerController")? {
            return check_player_controller_notify(vm);
        }
        if is_a(vm, master, "Engine.PlayerController")? || is_a(vm, master, "WillowGame.WillowMind")? {
            return Err(NotYet::not_read(NOTIFY_OTHER_CONTROLLER, RECORD).into());
        }
        if is_a(vm, master, "Engine.Controller")? {
            return Ok(NotifyAction::None);
        }
        return Err(NotYet::not_read(NOTIFY_OTHER_CONTROLLER, RECORD).into());
    }
    if is_a(vm, inst, "Engine.PlayerController")? {
        return Err(NotYet::not_read(NOTIFY_OTHER_CONTROLLER, RECORD).into());
    }
    if is_a(vm, inst, "Engine.Controller")? {
        return Ok(NotifyAction::None);
    }
    Err(NotYet::not_read(NOTIFY_OTHER_CONTROLLER, RECORD).into())
}

/// Commits the resist-flag [`NotifyAction`]: logs [`HEADLESS_RESIST_NOTIFY_LINE`] when [`NotifyAction::HeadlessHudNoOp`].
pub fn commit_resist_notify_recent_damage(vm: &mut Vm, action: NotifyAction) {
    if action == NotifyAction::HeadlessHudNoOp {
        vm.log.push(HEADLESS_RESIST_NOTIFY_LINE.to_string());
    }
}

/// Commits the post-absorption [`NotifyAction`]: logs [`HEADLESS_NOTIFY_LINE`] when [`NotifyAction::HeadlessHudNoOp`].
pub fn commit_notify_recent_damage(vm: &mut Vm, action: NotifyAction) {
    if action == NotifyAction::HeadlessHudNoOp {
        vm.log.push(HEADLESS_NOTIFY_LINE.to_string());
    }
}

/// Binds `Engine.DamageTypeDefinition.RecordRecentDamage` in Off (keep-existing). Reference binds nothing here (kept
/// in `hit.rs`).
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, RECORD_RECENT_DAMAGE, record_recent_damage_off)
}

#[cfg(test)]
#[path = "recent_damage_tests.rs"]
mod tests;
