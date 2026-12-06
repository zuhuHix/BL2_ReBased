//! Owner: lane IMPL-LINKS-3-4-TAIL (decision 2026-11-26-NNN). `AdjustDamage`'s shield stage (10) and protection timer
//! (15), in `ParityMode::Off`. AI-assisted (Claude Code).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_LINKS_3_4_TAIL.md section 9 (#812 as landed),
//! docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md section 3 (#827, decision 2026-12-04-05),
//! NATIVE_DAMAGE_DEATH.md section 1 (stages 10 and 15), and NATIVE_DOWN_TIMERS.md (the protection timer's fields),
//! alone; this lane did not read the executable. **UNVERIFIED in the running game.**
//!
//! **Stage 10** ([`plan_shield`], reads only, loads nothing): a victim whose `ShieldArmor` (a pool reference, declared)
//! resolves to a resident pool with `CurrentValue` above 0, and a damage that is not healing. The resolve is the pools
//! rule's with the residency checks first ([`resolve_resident`]: the manager, then the slot's pool before its `PoolGUID`
//! is read). A reference that resolves to no pool falls back to the victim's `ShieldVar` (an int, declared): above 0 is
//! [`SHIELD_VAR`] (`NotRead`), else the stage does not apply. An unresolved shield-penetration roll on a player
//! instigator's bullet hit is refused up front ([`SHIELD_PENETRATION`], never bypassed by the headless HUD flag). The
//! effective shield damage is the damage times the damage type's `ShieldDamageModifier` times the pawn damage-type
//! modifier (`damage::resistance`, with its own Off refusal). The modifier is an initialization data value, taken here
//! only as a constant (`BaseValueConstant` × `BaseValueScaleConstant`, no attribute, no initialization definition);
//! anything else is [`SHIELD_FACTOR`] (`NotRead`), because evaluating it may load, write a resolver or draw. The shield
//! absorbs `min(effective, shield)`; `DamageDealtToShields` is that; the damage that carries on is
//! `(effective - absorbed) / factor` (0 for a factor not above 0); `ShieldReduction` is the difference. Every input and
//! computed number must be finite, else `VmError::Script`. With anything absorbed:
//! - the pool write is checked here too ([`commit_shield`]'s preflight: the slots it writes declared, the current-value
//!   hook, the resource definition and the world time readable without a load);
//! - a shield that would reach 0 is [`DEPLETED`] (`OnShieldDepleted`);
//! - for a positive non-depleting shield hit (`absorbed > 0` and `new_value > 0`): validates finite positive
//!   `max_shield` (`> 0`) and finite `DamageSeverityPercent = absorbed / max_shield`, validates and dry-runs
//!   `DamagedPawn.RecentDamage` (`TotalDamage += absorbed`, `ShieldDamage += absorbed`) when `WillowDamageTypeDef` is
//!   non-None, and preflights `Controller.NotifyRecentDamage` ([`crate::recent_damage::plan_notify_recent_damage`]).
//!
//! The pool's new value, `DamagedPawn.RecentDamage` (when `WillowDamageTypeDef` is non-None), and any headless HUD log
//! line are committed by [`commit_shield`] at the end of the pass, after stage 15's decision and after every pending
//! write has passed dry-run validation.
//!
//! **Stage 15** ([`protection`], reads only): a `WillowPlayerPawn` victim hit by an AI instigator. The globals
//! definition resident (else `NotRead`), its three protection-timer fields declared as floats. With the timer not active
//! (`bIsProtectionTimerActive`), a hit that would take health below `HealthMax` × `ProtectionTimerThreshold` is
//! [`TIMER_START`]; with it active, the damage cannot take health below `MinimumHealthMaintainedByProtectionTimer`, and
//! the summary's `ProtectionTimerReduction` is what that took.

use ow_core::NotYet;
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::PoolRef;

use crate::combat_music::{bad, is_a, object, read};
use crate::links34_tail::{boolean, finite, float, resident};
use crate::recent_damage::{
    NotifyAction, commit_notify_recent_damage, commit_resist_notify_recent_damage, plan_notify_recent_damage,
    plan_pawn_recent_damage,
};

/// The record of the rules.
pub const RECORD: &str = "docs/verification/NATIVE_LINKS_3_4_TAIL.md (section 9); NATIVE_DAMAGE_DEATH.md stages 10 and 15";
/// The interface stage 15 requires on the victim (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 2.1).
pub const PROTECTION_TIMER_INTERFACE: &str = "WillowGame.IProtectionTimer";
/// The player pawn class whose interface tables [`resolve_player_pawn_tables`] resolves at set-up.
pub const PLAYER_PAWN_CLASS: &str = "WillowGame.WillowPlayerPawn";
/// Harness log prefix for [`resolve_player_pawn_tables`].
pub const PLAYER_PAWN_TABLES_INPUT: &str = "harness input: stage 15 interface tables";
pub const PROTECTION_INTERFACE_UNRESOLVED: &str =
    "AdjustDamage stage 15: the victim's IProtectionTimer interface table is not resolved (resolving it is a load)";
pub const SHIELD_PENETRATION: &str =
    "AdjustDamage stage 10: a player instigator's bullet shield-penetration roll (ShouldDamageSourcePenetrateShields)";
pub const DEPLETED: &str = "AdjustDamage stage 10: the shield-depleted handler (OnShieldDepleted)";
pub const TIMER_START: &str = "AdjustDamage stage 15: the protection timer's start (EnableProtectionTimer)";
pub const SHIELD_FACTOR: &str = "AdjustDamage stage 10: the damage type's ShieldDamageModifier beyond a constant (an \
     attribute or initialization definition, whose evaluation may load, write a resolver or draw)";
pub const SHIELD_VAR: &str =
    "AdjustDamage stage 10: a shield held in ShieldVar with no pool (the stage's rule for it is not read)";
const WHAT: &str = "WillowDamagePipeline.AdjustDamage";

/// Stage 10's numbers and preflighted writes: the pool, its requested new value, nominal absorbed damage, actual
/// stored shield delta (`dealt = S_before - S_after`), carried damage, optional `DamageSeverityPercent`, optional
/// `DamagedPawn.RecentDamage` write, and planned resist-then-absorption `Controller.NotifyRecentDamage` actions.
#[derive(Debug)]
pub struct ShieldPlan {
    pub pool: ObjRef,
    pub new_value: f32,
    pub absorbed: f32,
    pub dealt: f32,
    pub carry: f32,
    /// Whether `commit_shield` will synchronously invoke `ShieldPostStampHookOff` (`ShieldPrimedStateChanged`).
    pub runs_post_stamp_hook: bool,
    pub severity_percent: Option<f32>,
    pub recent_damage: Option<(ObjRef, PropId, Value)>,
    pub resist_notify: NotifyAction,
    pub absorb_notify: NotifyAction,
}

/// The pool a reference names, resolved loading nothing (review r1 of #822, item 1): the pools rule's resolve
/// (`ow_world::pools::resolve`: the manager's slot holds a pool whose `PoolGUID` is the reference's), with the manager
/// resident before its slot is read and the slot's pool resident before its `PoolGUID` is read, else `NotRead`. Reads
/// only.
pub(crate) fn resolve_resident(vm: &Vm, r: PoolRef) -> Result<Option<ObjRef>, VmError> {
    let Some(manager) = r.manager else { return Ok(None) };
    if r.index >= ow_world::pools::POOL_SLOTS {
        return Ok(None);
    }
    resident(vm, manager)?;
    let Some(pool) = ow_world::pools::slot(&vm.space, manager, r.index)? else { return Ok(None) };
    resident(vm, pool)?;
    let guid = match read(vm, pool, "PoolGUID", WHAT)? {
        (Value::Byte(b), PropKind::Byte { .. }) => b,
        (_, kind) => return Err(bad(WHAT, format!("PoolGUID is declared as {kind:?}, not a byte"))),
    };
    Ok((guid == r.guid).then_some(pool))
}

/// The damage type's `ShieldDamageModifier` as a constant (module documentation): declared as a struct, else
/// `VmError::Script`; an attribute or initialization definition in it is [`SHIELD_FACTOR`]. Reads only, loads nothing.
fn shield_factor(vm: &Vm, t: ObjRef) -> Result<f32, VmError> {
    let (data, kind) = read(vm, t, "ShieldDamageModifier", WHAT)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(WHAT, "ShieldDamageModifier is not declared as a struct"));
    }
    let init = ow_attr::eval::init_data(&vm.space, &data)?;
    if init.base_value_attribute.is_some() || init.initialization_definition.is_some() {
        return Err(NotYet::not_read(SHIELD_FACTOR, RECORD).into());
    }
    finite(WHAT, "ShieldDamageModifier", init.base_value_constant * init.base_value_scale_constant)
}

/// What [`commit_shield`] needs, checked before anything is written (review r1 of #822, item 2; review r2, item 3):
/// the pool's slots it reads and writes declared with their kinds and finite; for an authoritative pool, its
/// current-value hook (`ow_world::pools::current_hook_refusal`), its resource definition and that definition's resource
/// resident (the setter reads `bIntegerOnlyUpdates` through them, loading what is cold), `RateRemainder` declared and
/// finite for an integer-only resource, and the world info resident with its `TimeSeconds` a finite float. Reads only.
fn scalar_float_or_attr(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float | PropKind::FloatAttribute) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar float"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar float"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn is_bullet_source(vm: &Vm, source: Option<ClassId>) -> bool {
    let Some(cls) = source else { return false };
    vm.space
        .classes
        .by_path("WillowGame.WillowDmgSource_Bullet")
        .is_some_and(|bullet| vm.space.classes.is_child_of(cls, bullet))
}

fn is_shield_pool(vm: &Vm, pool: ObjRef) -> Result<bool, VmError> {
    let mut cursor = Some(vm.space.heap.get(pool)?.class);
    while let Some(c) = cursor {
        let Some(layout) = vm.space.classes.get_layout(c) else {
            break;
        };
        if layout.path().name().eq_ignore_ascii_case("ShieldResourcePool") {
            return Ok(true);
        }
        cursor = layout.super_class();
    }
    Ok(false)
}

/// Validates [`commit_shield`]'s pool preconditions without writing or loading, and computes the exact `CurrentValue`
/// that `ow_world::pools::set_current(vm, pool, new_value)` will store (`None` when `!bIsAuthoritative`, else the
/// clamped / integer-truncated stored value matching `ow_world::pools::stored_value`; review r1 of #834, finding 4).
fn preflight_commit(vm: &Vm, pool: ObjRef, new_value: f32) -> Result<Option<f32>, VmError> {
    let _current = scalar_float_or_attr(vm, pool, "CurrentValue", WHAT)?;
    let mut maximum = scalar_float_or_attr(vm, pool, "MaxValue", WHAT)?;
    let minimum = scalar_float_or_attr(vm, pool, "MinValue", WHAT)?;
    let _idle = scalar_float_or_attr(vm, pool, "PoolIdleDelayStartTime", WHAT)?;
    if !boolean(vm, pool, "bIsAuthoritative", WHAT)? {
        return Ok(None);
    }
    let mut integer_only = false;
    if let Some(definition) = object(vm, pool, "Definition", WHAT)? {
        resident(vm, definition)?;
        if let Some(resource) = object(vm, definition, "Resource", WHAT)? {
            resident(vm, resource)?;
            if boolean(vm, resource, "bIntegerOnlyUpdates", WHAT)? {
                scalar_float_or_attr(vm, pool, "RateRemainder", WHAT)?;
                integer_only = true;
            }
        }
    }
    let info = match vm.service::<ow_world::actors::Actors>() {
        Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
        None => None,
    };
    if let Some(info) = info {
        resident(vm, info)?;
        finite(WHAT, "TimeSeconds", float(vm, info, "TimeSeconds", WHAT)?)?;
    }
    let mut val = new_value;
    if integer_only {
        maximum = maximum.trunc();
        val = val.trunc();
    }
    // Same C++ clamp order as `ow_world::pools::stored_value`: min wins when min > max.
    let low = if maximum < val { maximum } else { val };
    let stored_current = if minimum < low { low } else { minimum };
    let stored_current = finite(WHAT, "the stored shield value", stored_current)?;
    ow_world::pools::current_hook_refusal_for(vm, pool, Some(stored_current))?;
    Ok(Some(stored_current))
}

/// Dry-runs [`commit_shield`]'s preconditions before any stage commits (review r2 of #822, item 2; #827 section 3.2).
pub fn check_commit(vm: &Vm, plan: &ShieldPlan) -> Result<(), VmError> {
    if plan.absorbed != 0.0 {
        preflight_commit(vm, plan.pool, plan.new_value)?;
    }
    if let Some((victim, prop, ref updated)) = plan.recent_damage {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, victim, PropAddr::scalar(prop), &[], updated)
            .map_err(|e| bad(WHAT, e.to_string()))?;
    }
    Ok(())
}

/// Stage 10's plan (module documentation; review r1 of #834): `Ok(None)` when the stage does not apply. Reads only.
#[allow(clippy::too_many_arguments)]
pub fn plan_shield(
    vm: &mut Vm,
    pipeline: Option<ObjRef>,
    victim: ObjRef,
    instigator: Option<ObjRef>,
    player_instigator: bool,
    source: Option<ClassId>,
    type_definition: Option<ObjRef>,
    damage: f32,
) -> Result<Option<ShieldPlan>, VmError> {
    resident(vm, victim)?;
    let (reference, kind) = read(vm, victim, "ShieldArmor", WHAT)?;
    if !matches!(kind, PropKind::Struct(_)) {
        return Err(bad(WHAT, "ShieldArmor is not declared as a struct"));
    }
    let r = ow_world::pools::read_ref(&vm.space, &reference)?;
    let Some(pool) = resolve_resident(vm, r)? else {
        // The plain field the shield getters fall back to (review r1 of #822, item 4).
        let var = match read(vm, victim, "ShieldVar", WHAT)? {
            (Value::Int(i), PropKind::Int) => i,
            (_, kind) => return Err(bad(WHAT, format!("ShieldVar is declared as {kind:?}, not an int"))),
        };
        if var > 0 {
            return Err(NotYet::not_read(SHIELD_VAR, RECORD).into());
        }
        return Ok(None);
    };
    let shield = scalar_float_or_attr(vm, pool, "CurrentValue", WHAT)?;
    if shield <= 0.0 {
        return Ok(None);
    }
    let damage = finite(WHAT, "the damage", damage)?;
    if let Some(t) = type_definition {
        resident(vm, t)?;
        if crate::link34::is_healing(vm, t)? {
            return Ok(None);
        }
    }
    // Cast `DamageTypeDef` to `WillowGame.WillowDamageTypeDefinition` (`WillowDamageTypeDef` in §2.3 / §3.2; review r1
    // of #834, finding 2): a base `Engine.DamageTypeDefinition` produces None and never updates `RecentDamage` or
    // triggers resist feedback.
    let willow_dt = match type_definition {
        Some(t) if is_a(vm, t, "WillowGame.WillowDamageTypeDefinition")? => Some(t),
        _ => None,
    };
    // Preserve #822's unresolved shield-penetration refusal for player bullet hits before any shield-stage write;
    // the headless HUD presentation flag never bypasses it (NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md section 3.2).
    if player_instigator && is_bullet_source(vm, source) {
        return Err(NotYet::not_read(SHIELD_PENETRATION, RECORD).into());
    }
    // `ShieldDamageModifier` is declared on `WillowGame.WillowDamageTypeDefinition` (not base
    // `Engine.DamageTypeDefinition`; review r2 of #834): a base `DamageTypeDefinition` uses 1.0.
    let factor = match willow_dt {
        Some(t) => shield_factor(vm, t)?,
        None => 1.0,
    };
    let pawn_modifier = match type_definition {
        Some(t) => finite(WHAT, "the pawn damage-type modifier", crate::damage::resistance(vm, victim, t)?)?,
        None => 1.0,
    };
    let combined_mult = finite(WHAT, "the shield surface-and-pawn multiplier", factor * pawn_modifier)?;
    let effective = finite(WHAT, "the effective shield damage", damage * combined_mult)?;
    let absorbed = effective.min(shield);
    let new_value = finite(WHAT, "the new shield value", shield - absorbed)?;
    let carry = finite(WHAT, "the carried damage", if factor > 0.0 { (effective - absorbed) / factor } else { 0.0 })?;
    let s_after = if absorbed != 0.0 {
        preflight_commit(vm, pool, new_value)?.unwrap_or(shield)
    } else {
        shield
    };
    let dealt = finite(WHAT, "the actual shield damage", shield - s_after)?;
    let max_shield = if dealt > 0.0 {
        let m = scalar_float_or_attr(vm, pool, "MaxValue", WHAT)?;
        if m <= 0.0 {
            return Err(bad(WHAT, format!("shield pool MaxValue must be positive ({m})")));
        }
        Some(m)
    } else {
        None
    };
    if s_after <= 0.0 {
        return Err(NotYet::not_read(DEPLETED, RECORD).into());
    }
    // Review r1 of #834 (finding 3): compare `combined_mult` against `WillowDamagePipeline.ResistDamageReductionThreshold`
    // independently of whether positive absorption occurred; emitted before absorption feedback on commit.
    let resist_notify = if willow_dt.is_some() && instigator.is_some() {
        let pipe = pipeline
            .ok_or_else(|| bad(WHAT, "missing WillowDamagePipeline for ResistDamageReductionThreshold"))?;
        resident(vm, pipe)?;
        let threshold = scalar_float(vm, pipe, "ResistDamageReductionThreshold", WHAT)?;
        if combined_mult < threshold {
            plan_notify_recent_damage(vm, instigator, WHAT)?
        } else {
            NotifyAction::None
        }
    } else {
        NotifyAction::None
    };
    // Review r1 of #834 (finding 4): derive severity, RecentDamage, and post-absorption notify from the actual stored
    // shield delta `dealt = S_before - S_after` rather than nominal `absorbed`.
    let (severity_percent, recent_damage, absorb_notify) = if let Some(max_shield) = max_shield {
        let severity = finite(WHAT, "DamageSeverityPercent", dealt / max_shield)?;
        let recent = match willow_dt {
            Some(_) => {
                let (prop, updated) = plan_pawn_recent_damage(vm, victim, dealt, WHAT)?;
                Some((victim, prop, updated))
            }
            None => None,
        };
        let absorb = plan_notify_recent_damage(vm, instigator, WHAT)?;
        (Some(severity), recent, absorb)
    } else {
        (None, None, NotifyAction::None)
    };
    let runs_post_stamp_hook =
        absorbed != 0.0 && boolean(vm, pool, "bIsAuthoritative", WHAT)? && is_shield_pool(vm, pool)?;
    Ok(Some(ShieldPlan {
        pool,
        new_value,
        absorbed,
        dealt,
        carry,
        runs_post_stamp_hook,
        severity_percent,
        recent_damage,
        resist_notify,
        absorb_notify,
    }))
}

/// Stage 10's writes: optional resist-flag headless log, the pool's new value, `DamagedPawn.RecentDamage` (when
/// `WillowDamageTypeDef` was non-None and `dealt > 0`), and optional post-absorption headless log (in exact
/// resist-then-absorption order), checked by [`plan_shield`] and [`check_commit`] before anything commits.
pub fn commit_shield(vm: &mut Vm, plan: &ShieldPlan) -> Result<(), VmError> {
    if plan.absorbed != 0.0 {
        preflight_commit(vm, plan.pool, plan.new_value)?;
    }
    commit_resist_notify_recent_damage(vm, plan.resist_notify);
    if plan.absorbed != 0.0 {
        ow_world::pools::set_current(vm, plan.pool, plan.new_value)?;
    }
    if let Some((victim, prop, ref updated)) = plan.recent_damage {
        vm.space.write(victim, PropAddr::scalar(prop), updated.clone())?;
    }
    commit_notify_recent_damage(vm, plan.absorb_notify);
    Ok(())
}

/// The world's globals definition, resident (else `NotRead`). Reads only.
fn globals_definition(vm: &Vm) -> Result<ObjRef, VmError> {
    let globals = match vm.service::<ow_world::query::WorldQuery>() {
        Some(q) => q.try_borrow().map_err(|_| VmError::ServiceBorrowed("WorldQuery"))?.globals(),
        None => None,
    };
    let Some(globals) = globals else {
        return Err(NotYet::not_read("AdjustDamage stage 15: the world has no globals object", RECORD).into());
    };
    resident(vm, globals)?;
    let class = vm.space.heap.get(globals)?.class;
    let prop = vm.space.prop(class, "TheGlobalsDefinition").ok_or_else(|| bad(WHAT, "declares no TheGlobalsDefinition"))?;
    match vm.space.classes.decl(prop) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(WHAT, format!("TheGlobalsDefinition is declared as {other:?}, not a scalar object"))),
    }
    match object(vm, globals, "TheGlobalsDefinition", WHAT)? {
        Some(d) => {
            resident(vm, d)?;
            Ok(d)
        }
        None => Err(NotYet::not_read(crate::links34_tail::DEFINITION_COLD, RECORD).into()),
    }
}

/// Stage 15's write-free, load-free, RNG-free plan (lane IMPL-STAGE15-AND-DIALOG-TEMPLATES): when the timer is already
/// active or the hit stays above the threshold, `start` is `None` and `damage` is final; when the hit would drop health
/// below `max_health * ProtectionTimerThreshold` with the timer off, `start` holds the preflighted
/// `EnableProtectionTimer` commit plan so [`commit_protection`] can arm the timer and clamp `damage` only after every
/// stage's dry-run succeeds.
#[derive(Debug)]
pub struct ProtectionPlan {
    pub damage: f32,
    pub(crate) start: Option<crate::protection_timer::PreparedProtectionStart>,
}

/// Set-up step for stage 15's read-only `IProtectionTimer` check (review r2 of #837): loads
/// [`PROTECTION_TIMER_INTERFACE`] if present and resolves [`PLAYER_PAWN_CLASS`]'s interface-table entries
/// ([`Vm::resolve_interface_tables`], a load), logged as an UNVERIFIED harness input. Off only.
pub fn resolve_player_pawn_tables(vm: &mut Vm) -> Result<usize, VmError> {
    if vm.parity != ow_core::ParityMode::Off {
        return Ok(0);
    }
    let _ = vm.find_class_if_present(PROTECTION_TIMER_INTERFACE)?;
    let Some(class) = vm.find_class_if_present(PLAYER_PAWN_CLASS)? else {
        vm.log.push(format!("{PLAYER_PAWN_TABLES_INPUT} ({PLAYER_PAWN_CLASS}): the class is not loaded, nothing resolved"));
        return Ok(0);
    };
    let n = vm.resolve_interface_tables(class);
    let left = vm.unresolved_interface_entries(class);
    vm.log.push(format!(
        "{PLAYER_PAWN_TABLES_INPUT} ({PLAYER_PAWN_CLASS}): {n} entries resolved at set-up, {left} left unresolved (a load; \
         UNVERIFIED stand-in for the game having them resolved)"
    ));
    Ok(n)
}

/// Stage 15's victim guards (`NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 2.1, review r2 of #837):
/// resident `WillowGame.WillowPawn` (`DamagedWillowPawn` non-None) whose class resolves `WillowGame.IProtectionTimer`
/// via [`Vm::implements_read_only`] without loading. An unresolved interface-table entry on the victim's chain is
/// refused as `NotRead`.
pub(crate) fn has_protection_timer_victim(vm: &Vm, victim: ObjRef) -> Result<bool, VmError> {
    resident(vm, victim)?;
    if !is_a(vm, victim, "WillowGame.WillowPawn")? {
        return Ok(false);
    }
    let class = vm.space.heap.get(victim)?.class;
    let Some(iface) = vm.space.classes.by_path(PROTECTION_TIMER_INTERFACE) else {
        if vm.unresolved_interface_entries(class) > 0 {
            return Err(NotYet::not_read(PROTECTION_INTERFACE_UNRESOLVED, RECORD).into());
        }
        return Ok(false);
    };
    match vm.implements_read_only(class, iface)? {
        Some(yes) => Ok(yes),
        None => Err(NotYet::not_read(PROTECTION_INTERFACE_UNRESOLVED, RECORD).into()),
    }
}

fn stage15_scalar_float(vm: &Vm, o: ObjRef, name: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(WHAT, format!("declares no {name}")))?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
        other => return Err(bad(WHAT, format!("{name} is declared as {other:?}, not a scalar float"))),
    }
    match vm.space.read(o, ow_object::ids::PropAddr::scalar(p))? {
        Value::Float(f) => finite(WHAT, name, *f),
        other => Err(bad(WHAT, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn clamp_protection_damage(damage: f32, health: f32, floor: f32) -> Result<f32, VmError> {
    let cap = finite(WHAT, "the capped damage", health - floor)?;
    let clamped = if damage < cap { damage } else { cap };
    Ok(if clamped <= 0.0 { 0.0 } else { clamped })
}

/// Stage 15's preflight (write-free, load-free, RNG-free; `NATIVE_STAGE15_ARM_AND_TECH_DEATH.md` section 2, reviews
/// r1 and r2 of #837): requires a resident `WillowGame.WillowPawn` implementing `WillowGame.IProtectionTimer`. Checks
/// `IsProtectionTimerActive` BEFORE touching `GlobalsDefinition` or any arming field so an already-active timer clamps
/// using only health and `MinimumHealthMaintainedByProtectionTimer`. When inactive, reads `GlobalsDefinition` and
/// `ProtectionTimerThreshold` and prepares `EnableProtectionTimer` iff `f64::from(max_health) * f64::from(threshold) > 1.0`,
/// pre-hit `health >= cutoff`, and post-hit `health - damage < cutoff` (`cutoff = max_health * threshold`, finite).
pub fn plan_protection(vm: &Vm, victim: ObjRef, damage: f32, health: f32, max_health: f32) -> Result<ProtectionPlan, VmError> {
    if !has_protection_timer_victim(vm, victim)? {
        return Ok(ProtectionPlan { damage, start: None });
    }
    let damage = finite(WHAT, "the damage", damage)?;
    let health = finite(WHAT, "the victim's health", health)?;
    let max_health = finite(WHAT, "the victim's maximum health", max_health)?;
    if crate::protection_timer::is_protection_timer_active(vm, victim)? {
        let floor = finite(
            WHAT,
            "MinimumHealthMaintainedByProtectionTimer",
            crate::protection_timer::minimum_health_maintained(vm, victim)?,
        )?;
        let clamped = clamp_protection_damage(damage, health, floor)?;
        return Ok(ProtectionPlan { damage: clamped, start: None });
    }
    let definition = globals_definition(vm)?;
    let threshold = stage15_scalar_float(vm, definition, "ProtectionTimerThreshold")?;
    let cutoff_f64 = f64::from(max_health) * f64::from(threshold);
    let cutoff = finite(WHAT, "the protection timer threshold health", max_health * threshold)?;
    let remaining = finite(WHAT, "the post-hit health", health - damage)?;
    if cutoff_f64 > 1.0 && health >= cutoff && remaining < cutoff {
        let start = crate::protection_timer::preflight_enable_with_health(vm, victim, definition, health, max_health, WHAT)?;
        return Ok(ProtectionPlan { damage, start: Some(start) });
    }
    Ok(ProtectionPlan { damage, start: None })
}

/// Dry-runs stage 15's pending `EnableProtectionTimer` commit before any stage commits.
pub fn check_protection_commit(vm: &Vm, plan: &ProtectionPlan) -> Result<(), VmError> {
    if let Some(ref start) = plan.start {
        crate::protection_timer::check_enable_commit(vm, start, WHAT)?;
    }
    Ok(())
}

/// Commits stage 15: when `plan.start` is set, runs `EnableProtectionTimer` (`bIsProtectionTimerActive = true`,
/// one-shot `ProtectionTimerElapsed` timer when `!bStatic`, `CrtStream::StatusEffect` draw, floor write) and returns
/// `max(0.0, min(damage, health - floor))`; otherwise returns `plan.damage` without writing or drawing RNG.
pub fn commit_protection(vm: &mut Vm, plan: &ProtectionPlan) -> Result<f32, VmError> {
    let Some(ref start) = plan.start else {
        return Ok(plan.damage);
    };
    let floor = crate::protection_timer::commit_enable(vm, start)?;
    clamp_protection_damage(plan.damage, start.health, floor)
}

/// Stage 15 (legacy convenience wrapper for tests): plans and commits stage 15, returning the post-stage damage.
pub fn protection(vm: &mut Vm, victim: ObjRef, damage: f32, health: f32, max_health: f32) -> Result<f32, VmError> {
    let plan = plan_protection(vm, victim, damage, health, max_health)?;
    commit_protection(vm, &plan)
}

#[cfg(test)]
#[path = "shield_stage_tests.rs"]
mod tests;
