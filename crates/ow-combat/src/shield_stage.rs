//! Owner: lane IMPL-LINKS-3-4-TAIL (decision 2026-11-26-NNN), extended by lane IMPL-RECENT-DAMAGE-SHIELD
//! (decision 2026-12-04-12) and lane IMPL-SHIELD-PENETRATION-AND-DEPLETED (decision 2026-12-04-18). `AdjustDamage`'s
//! shield stage (10) and protection timer (15), in `ParityMode::Off`. AI-assisted (Claude Code; Antigravity / Gemini 4
//! Neon).
//!
//! **Clean room.** Implemented from docs/verification/NATIVE_LINKS_3_4_TAIL.md section 9 (#812 as landed),
//! docs/verification/NATIVE_RECENT_DAMAGE_AND_LINK14_BLEED.md section 3 (#827, decision 2026-12-04-05),
//! docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md section 2 (#831, decision 2026-12-04-09),
//! docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md section 3 (#829, decision 2026-12-04-07),
//! docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md section 3 (#833, decision 2026-12-04-11),
//! NATIVE_DAMAGE_DEATH.md section 1 (stages 10 and 15), and NATIVE_DOWN_TIMERS.md (the protection timer's fields),
//! alone; this lane did not read the executable. **UNVERIFIED in the running game.**
//!
//! **Stage 10** ([`plan_shield`], reads only, loads nothing): a victim whose `ShieldArmor` (a scalar pool reference,
//! declared) resolves to a resident pool with `CurrentValue` above 0, or whose `ShieldArmor` resolves to no pool and
//! scalar `ShieldVar > 0` (the fallback: identical absorption math, no pool write, `ShieldMaxVar` as severity divisor),
//! and a damage that is not healing. The resolve is the pools rule's with residency checks first ([`resolve_resident`]).
//! Shield penetration ([`crate::shield_depleted::should_penetrate_shields`]) runs before absorption:
//! - non-`WillowPlayerController` instigator, non-`WillowDmgSource_Bullet` damage source, or
//!   `PercentChanceInstigatedBulletDmgIgnoresShields <= 0.001` (field identity **UNVERIFIED (fitted)**) -> `false`
//!   (zero RNG);
//! - `chance >= 100.0` -> `true` (skips absorption, `RecentDamage`, `NotifyRecentDamage`, and `OnShieldDepleted`, leaves
//!   `IncomingDamage` unchanged, and still writes `SetShieldStrength(S_before)` + primed-state hook when a pool is valid);
//! - `0.001 < chance < 100.0` -> typed `NotPorted` (`PENETRATION_ROLL`) before any write or RNG draw.
//! Otherwise effective shield damage is `damage * ShieldDamageModifier * pawn_modifier`; `absorbed = min(effective,
//! shield)`; `new_value = shield - absorbed`; `carry = (effective - absorbed) / factor` (0 for `factor <= 0`). Every
//! input and computed number must be finite, else `VmError::Script`. With a valid pool and `absorbed != 0`, preflights
//! the pool write and `ShieldResourcePool` primed-state hook; with `absorbed > 0`, preflights `DamageSeverityPercent`,
//! `DamagedPawn.RecentDamage` (when `WillowDamageTypeDef` is non-None), and `Controller.NotifyRecentDamage`; when
//! `s_after <= 0`, preflights `OnShieldDepleted` ([`crate::shield_depleted::plan_on_shield_depleted`]).
//!
//! [`commit_shield`] commits in native order at the end of the pass, after stage 15 and after every dry-run passes:
//! optional resist-flag `NotifyRecentDamage`, `DamagedPawn.RecentDamage`, optional post-absorption
//! `NotifyRecentDamage`, `SetShieldStrength` (`set_current` + `ShieldResourcePool` `bPrimed` /
//! `ShieldPrimedStateChanged`), and `OnShieldDepleted`.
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

use crate::combat_music::{bad, is_a, object};
use crate::links34_tail::{finite, resident};
use crate::recent_damage::{
    NotifyAction, commit_notify_recent_damage, commit_resist_notify_recent_damage, plan_notify_recent_damage,
    plan_pawn_recent_damage,
};
use crate::shield_depleted::{
    DepletedPlan, PENETRATION_RECORD, SHIELD_ABSORBED_AMMO, SHIELD_VAR_NON_POSITIVE_MAX, SHIELD_VAR_RECORD,
    can_source_be_absorbed_by_shields, check_depleted_commit, commit_on_shield_depleted, damage_type_byte,
    plan_on_shield_depleted, should_penetrate_shields,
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
pub const TIMER_START: &str = "AdjustDamage stage 15: the protection timer's start (EnableProtectionTimer)";
pub const SHIELD_FACTOR: &str = "AdjustDamage stage 10: the damage type's ShieldDamageModifier beyond a constant (an \
     attribute or initialization definition, whose evaluation may load, write a resolver or draw)";
const WHAT: &str = "WillowDamagePipeline.AdjustDamage";

/// Inputs needed to re-resolve and revalidate `OnShieldDepleted` after `ShieldPrimedStateChanged` runs.
#[derive(Debug, Clone, Copy)]
pub struct DepletionInput {
    pub victim: ObjRef,
    pub instigator: Option<ObjRef>,
    /// The hit's `WillowGame.WillowDamageTypeDefinition` (`None` for no damage type or base
    /// `Engine.DamageTypeDefinition`), re-read for `DamageType` AFTER `ShieldPrimedStateChanged`.
    pub type_definition: Option<ObjRef>,
}

/// Stage 10's numbers and preflighted writes: the optional resolved pool (`None` for the `ShieldVar` fallback), value
/// passed to `SetShieldStrength`, whether the pool write runs, nominal absorbed damage, actual shield delta
/// (`S_before - S_after` on pools; nominal `absorbed` on `ShieldVar`), carried damage, optional
/// `DamageSeverityPercent`, optional `DamagedPawn.RecentDamage` write, planned resist-then-absorption
/// `Controller.NotifyRecentDamage` actions, and optional `OnShieldDepleted` preflight plan + re-validation inputs.
#[derive(Debug)]
pub struct ShieldPlan {
    pub pool: Option<ObjRef>,
    pub new_value: f32,
    pub write_pool: bool,
    pub absorbed: f32,
    pub dealt: f32,
    pub carry: f32,
    pub severity_percent: Option<f32>,
    pub recent_damage: Option<(ObjRef, PropId, Value)>,
    pub resist_notify: NotifyAction,
    pub absorb_notify: NotifyAction,
    pub depleted: Option<DepletedPlan>,
    pub depletion_input: Option<DepletionInput>,
}

fn require_not_skipped(vm: &Vm, o: ObjRef, prop: PropId, name: &str, what: &str) -> Result<(), VmError> {
    if vm.defs.is_skipped_or_inherited(&vm.space, o, prop) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped on decode (tainted default)"),
            RECORD,
        )
        .into());
    }
    Ok(())
}

/// Guards [`crate::damage::resistance`]'s property reads on `t` (`CharacterDamageTypeModifierAttribute`) and `victim`
/// (the named attribute and its `BaseValue` companion) against skipped-on-decode tags in Stage 10 Off.
fn check_resistance_not_skipped(vm: &Vm, victim: ObjRef, t: ObjRef) -> Result<(), VmError> {
    let dt_class = vm.space.heap.get(t)?.class;
    if let Some(p) = vm.space.prop(dt_class, "CharacterDamageTypeModifierAttribute") {
        require_not_skipped(vm, t, p, "CharacterDamageTypeModifierAttribute", WHAT)?;
        if let Value::Object(Some(named)) = vm.space.read(t, PropAddr::scalar(p))? {
            let path = crate::hit::access::label_of(vm, Some(*named));
            let leaf = path.rsplit_once('.').map_or(path.as_str(), |(_, l)| l);
            let v_class = vm.space.heap.get(victim)?.class;
            if let Some(vp) = vm.space.prop(v_class, leaf) {
                require_not_skipped(vm, victim, vp, leaf, WHAT)?;
            }
            let base_name = format!("{leaf}BaseValue");
            if let Some(bp) = vm.space.prop(v_class, &base_name) {
                require_not_skipped(vm, victim, bp, &base_name, WHAT)?;
            }
        }
    }
    Ok(())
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
    let m_class = vm.space.heap.get(manager)?.class;
    if let Some(p_pools) = vm.space.prop(m_class, "ResourcePools") {
        require_not_skipped(vm, manager, p_pools, "ResourcePools", WHAT)?;
    }
    let Some(pool) = ow_world::pools::slot(&vm.space, manager, r.index)? else { return Ok(None) };
    resident(vm, pool)?;
    let guid = scalar_byte(vm, pool, "PoolGUID", WHAT)?;
    Ok((guid == r.guid).then_some(pool))
}

/// The damage type's `ShieldDamageModifier` as a constant (module documentation): declared as a scalar struct, else
/// `VmError::Script`; an attribute or initialization definition in it is [`SHIELD_FACTOR`]. Reads only, loads nothing.
fn shield_factor(vm: &Vm, t: ObjRef) -> Result<f32, VmError> {
    let data = scalar_struct(vm, t, "ShieldDamageModifier", WHAT)?;
    let init = ow_attr::eval::init_data(&vm.space, &data)?;
    if init.base_value_attribute.is_some() || init.initialization_definition.is_some() {
        return Err(NotYet::not_read(SHIELD_FACTOR, RECORD).into());
    }
    finite(WHAT, "ShieldDamageModifier", init.base_value_constant * init.base_value_scale_constant)
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar bool"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Byte { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar byte"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Object { .. }) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar object"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn scalar_float_or_attr(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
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
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar float"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_int(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<i32, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Int) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar int"))),
    }
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Int(i) => Ok(*i),
        other => Err(bad(what, format!("{name} holds {}, not an int", other.kind_name()))),
    }
}

fn scalar_struct(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Value, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    require_not_skipped(vm, o, p, name, what)?;
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && matches!(d.kind, PropKind::Struct(_)) => {}
        other => return Err(bad(what, format!("{name} is declared as {other:?}, not a scalar struct"))),
    }
    Ok(vm.space.read(o, PropAddr::scalar(p))?.clone())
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

/// Whether `commit_shield` will actually dispatch a synchronous post-stamp callback (`ShieldPrimedStateChanged` or a
/// custom `ShieldPostStampHookOff` hook). For the stock hook (whether installed via `ShieldPostStampHookOff` or called
/// directly by `commit_shield`), returns `true` only when `crate::hit::pools::shield_plan` predicts a `bPrimed`
/// transition so sub-threshold hits with no primed transition are not treated as callback-dispatching. Custom
/// (non-stock) `ShieldPostStampHookOff` hooks are conservatively treated as able to dispatch whenever the pool write
/// is authoritative on a `ShieldResourcePool`.
fn pool_will_dispatch_callback(vm: &Vm, pool: Option<ObjRef>, stored_current: Option<f32>) -> Result<bool, VmError> {
    let (Some(p), Some(stored)) = (pool, stored_current) else {
        return Ok(false);
    };
    if !is_shield_pool(vm, p)? {
        return Ok(false);
    }
    if let Some(hook) = vm.service::<ow_world::pools::ShieldPostStampHookOff>() {
        let hook_fn = hook
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ShieldPostStampHookOff"))?
            .0;
        let stock_fn: fn(&mut Vm, ObjRef) -> Result<(), VmError> = crate::hit::pools::shield_post_stamp_hook;
        if !std::ptr::fn_addr_eq(hook_fn, stock_fn) {
            return Ok(true);
        }
    }
    if !is_a(vm, p, "WillowGame.ShieldResourcePool")? {
        return Ok(false);
    }
    Ok(crate::hit::pools::shield_plan(vm, p, Some(stored))?.is_some())
}

/// Validates [`commit_shield`]'s pool preconditions without writing or loading, and computes the exact `CurrentValue`
/// that `ow_world::pools::set_current(vm, pool, new_value)` will store (`None` when `!bIsAuthoritative`, else the
/// clamped / integer-truncated stored value matching `ow_world::pools::stored_value`; review r1 of #834, finding 4).
fn preflight_commit(vm: &Vm, pool: ObjRef, new_value: f32) -> Result<Option<f32>, VmError> {
    let _current = scalar_float_or_attr(vm, pool, "CurrentValue", WHAT)?;
    let mut maximum = scalar_float_or_attr(vm, pool, "MaxValue", WHAT)?;
    let minimum = scalar_float_or_attr(vm, pool, "MinValue", WHAT)?;
    let _idle = scalar_float_or_attr(vm, pool, "PoolIdleDelayStartTime", WHAT)?;
    if !scalar_bool(vm, pool, "bIsAuthoritative", WHAT)? {
        return Ok(None);
    }
    let mut integer_only = false;
    if let Some(definition) = scalar_object(vm, pool, "Definition", WHAT)? {
        resident(vm, definition)?;
        if let Some(resource) = scalar_object(vm, definition, "Resource", WHAT)? {
            resident(vm, resource)?;
            if scalar_bool(vm, resource, "bIntegerOnlyUpdates", WHAT)? {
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
        scalar_float(vm, info, "TimeSeconds", WHAT)?;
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
    if vm.service::<ow_world::pools::ShieldHookPreflightOff>().is_none() {
        crate::hit::pools::shield_hook_preflight(vm, pool, Some(stored_current))?;
    }
    Ok(Some(stored_current))
}

/// Recomputes against live VM state whether [`commit_shield`] will dispatch a synchronous post-stamp callback
/// (`ShieldPrimedStateChanged` or a custom `ShieldPostStampHookOff` hook). Called during Stage 15 write-free
/// preflight (after Stage 11 attribute resolvers have finished) so the prediction cannot go stale.
pub(crate) fn will_dispatch_callback(vm: &Vm, plan: &ShieldPlan) -> Result<bool, VmError> {
    let stored_current = match plan.pool {
        Some(pool) if plan.write_pool => preflight_commit(vm, pool, plan.new_value)?,
        _ => None,
    };
    pool_will_dispatch_callback(vm, plan.pool, stored_current)
}

/// Dry-runs [`commit_shield`]'s preconditions before any stage commits (review r2 of #822, item 2; #827; #829; #831;
/// #833).
pub fn check_commit(vm: &Vm, plan: &ShieldPlan) -> Result<(), VmError> {
    if plan.write_pool
        && let Some(pool) = plan.pool
    {
        preflight_commit(vm, pool, plan.new_value)?;
    }
    if let Some((victim, prop, ref updated)) = plan.recent_damage {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, victim, PropAddr::scalar(prop), &[], updated)
            .map_err(|e| bad(WHAT, e.to_string()))?;
    }
    if let Some(ref depleted) = plan.depleted {
        check_depleted_commit(vm, depleted)?;
    }
    Ok(())
}

/// Stage 10's plan (module documentation; review r1 of #834; #840): `Ok(None)` when the stage does not apply. Reads
/// only, loads nothing, draws nothing.
#[allow(clippy::too_many_arguments)]
pub fn plan_shield(
    vm: &mut Vm,
    pipeline: Option<ObjRef>,
    victim: ObjRef,
    instigator: Option<ObjRef>,
    _player_instigator: bool,
    source: Option<ClassId>,
    type_definition: Option<ObjRef>,
    damage: f32,
) -> Result<Option<ShieldPlan>, VmError> {
    resident(vm, victim)?;
    let reference = scalar_struct(vm, victim, "ShieldArmor", WHAT)?;
    let r = ow_world::pools::read_ref(&vm.space, &reference)?;
    let (pool, shield) = match resolve_resident(vm, r)? {
        Some(pool) => {
            let s = scalar_float_or_attr(vm, pool, "CurrentValue", WHAT)?;
            (Some(pool), s)
        }
        None => {
            // Stage 10 ShieldVar fallback (#833, section 3): no valid pool -> read ShieldVar; <= 0 means no shield.
            let var = scalar_int(vm, victim, "ShieldVar", WHAT)?;
            if var <= 0 {
                return Ok(None);
            }
            (None, var as f32)
        }
    };
    let damage = finite(WHAT, "the damage", damage)?.max(0.0);
    if let Some(t) = type_definition {
        resident(vm, t)?;
        if is_a(vm, t, "WillowGame.WillowDamageTypeDefinition")? {
            let dt_class = vm.space.heap.get(t)?.class;
            if let Some(p) = vm.space.prop(dt_class, "DamageType") {
                require_not_skipped(vm, t, p, "DamageType", WHAT)?;
            }
        }
        if crate::link34::is_healing(vm, t)? {
            return Ok(None);
        }
    }
    // Empty valid pool (#831, section 2.1): still calls SetShieldStrength(S_before) (stamping idle delay and running
    // the shared primed-state hook) with zero absorption and no depletion notification.
    if let Some(p) = pool
        && shield <= 0.0
    {
        preflight_commit(vm, p, shield)?;
        return Ok(Some(ShieldPlan {
            pool: Some(p),
            new_value: shield,
            write_pool: true,
            absorbed: 0.0,
            dealt: 0.0,
            carry: damage,
            severity_percent: None,
            recent_damage: None,
            resist_notify: NotifyAction::None,
            absorb_notify: NotifyAction::None,
            depleted: None,
            depletion_input: None,
        }));
    }
    // Cast `DamageTypeDef` to `WillowGame.WillowDamageTypeDefinition` (`WillowDamageTypeDef` in §2.3 / §3.2; review r1
    // of #834, finding 2): a base `Engine.DamageTypeDefinition` produces None and never updates `RecentDamage` or
    // triggers resist feedback.
    let willow_dt = match type_definition {
        Some(t) if is_a(vm, t, "WillowGame.WillowDamageTypeDefinition")? => Some(t),
        _ => None,
    };
    // Shield-penetration roll (#831, section 2): on `true`, skip absorption, RecentDamage, NotifyRecentDamage, and
    // OnShieldDepleted, leave IncomingDamage unchanged, and still call SetShieldStrength(S_before) when a pool exists.
    if should_penetrate_shields(vm, source, instigator)? {
        let write_pool = match pool {
            Some(p) => {
                preflight_commit(vm, p, shield)?;
                true
            }
            None => false,
        };
        return Ok(Some(ShieldPlan {
            pool,
            new_value: shield,
            write_pool,
            absorbed: 0.0,
            dealt: 0.0,
            carry: damage,
            severity_percent: None,
            recent_damage: None,
            resist_notify: NotifyAction::None,
            absorb_notify: NotifyAction::None,
            depleted: None,
            depletion_input: None,
        }));
    }
    // Non-penetrating path (#831, section 2.1): strict WillowDmgSource_Bullet subclasses and exact
    // WillowDmgSource_Rocket invoke DamageableInt.ShieldAbsorbedAmmo (unread).
    if can_source_be_absorbed_by_shields(vm, source)? {
        return Err(NotYet::not_read(SHIELD_ABSORBED_AMMO, PENETRATION_RECORD).into());
    }
    // `ShieldDamageModifier` is declared on `WillowGame.WillowDamageTypeDefinition` (not base
    // `Engine.DamageTypeDefinition`; review r2 of #834): a base `DamageTypeDefinition` uses 1.0.
    let factor = match willow_dt {
        Some(t) => shield_factor(vm, t)?,
        None => 1.0,
    };
    if factor < 0.0 {
        return Err(bad(WHAT, format!("ShieldDamageModifier must be non-negative ({factor})")));
    }
    let pawn_modifier = match type_definition {
        Some(t) => {
            check_resistance_not_skipped(vm, victim, t)?;
            finite(WHAT, "the pawn damage-type modifier", crate::damage::resistance(vm, victim, t)?)?
        }
        None => 1.0,
    };
    if pawn_modifier < 0.0 {
        return Err(bad(WHAT, format!("pawn damage-type modifier must be non-negative ({pawn_modifier})")));
    }
    let combined_mult = finite(WHAT, "the shield surface-and-pawn multiplier", factor * pawn_modifier)?;
    let effective = finite(WHAT, "the effective shield damage", damage * combined_mult)?.max(0.0);
    let absorbed = effective.min(shield).max(0.0);
    let new_value = finite(WHAT, "the new shield value", (shield - absorbed).max(0.0))?;
    let overflow = (effective - absorbed).max(0.0);
    let carry = finite(WHAT, "the carried damage", if factor > 0.0 { overflow / factor } else { 0.0 })?;
    let write_pool = pool.is_some() && absorbed != 0.0;
    let stored_current = match pool {
        Some(p) if write_pool => preflight_commit(vm, p, new_value)?,
        _ => None,
    };
    let s_after = match pool {
        Some(_) => stored_current.unwrap_or(shield),
        None => new_value,
    };
    // Pools derive feedback from actual stored delta `S_before - S_after` (review r1 of #834, finding 4); the
    // `ShieldVar` fallback has no pool round-trip and uses nominal `absorbed` directly so small hits on large
    // `ShieldVar` values do not round to 0 in `f32` (#833, section 3).
    let dealt = match pool {
        Some(_) => finite(WHAT, "the actual shield damage", shield - s_after)?,
        None => absorbed,
    };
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
    let (severity_percent, recent_damage, absorb_notify) = if dealt > 0.0 {
        let max_shield = match pool {
            Some(p) => {
                let m = scalar_float_or_attr(vm, p, "MaxValue", WHAT)?;
                if m <= 0.0 {
                    return Err(bad(WHAT, format!("shield pool MaxValue must be positive ({m})")));
                }
                m
            }
            None => {
                let max_var = scalar_int(vm, victim, "ShieldMaxVar", WHAT)?;
                if max_var <= 0 {
                    return Err(NotYet::not_read(SHIELD_VAR_NON_POSITIVE_MAX, SHIELD_VAR_RECORD).into());
                }
                max_var as f32
            }
        };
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
    // Depletion is gated on requested `new_value <= 0.0` (#829, section 3), even if `MinValue > 0` clamps `s_after`
    // above 0; conversely, integer truncation storing 0 for a positive request does NOT fire depletion.
    let (depleted, depletion_input) = if new_value <= 0.0 {
        // `DamageType` lives on `WillowGame.WillowDamageTypeDefinition` (`willow_dt`), not base `Engine.DamageTypeDefinition`.
        let dt_byte = damage_type_byte(vm, willow_dt, WHAT)?;
        let plan = plan_on_shield_depleted(vm, victim, instigator, dt_byte, pool)?;
        (Some(plan), Some(DepletionInput { victim, instigator, type_definition: willow_dt }))
    } else {
        (None, None)
    };
    Ok(Some(ShieldPlan {
        pool,
        new_value,
        write_pool,
        absorbed,
        dealt,
        carry,
        severity_percent,
        recent_damage,
        resist_notify,
        absorb_notify,
        depleted,
        depletion_input,
    }))
}

/// Stage 10's writes in native order (#829, section 3.1 & 3.3): optional resist-flag headless log,
/// `DamagedPawn.RecentDamage` (when `WillowDamageTypeDef` was non-None and `dealt > 0`), optional post-absorption
/// `Controller.NotifyRecentDamage`, `SetShieldStrength` (`set_current` + shared `ShieldResourcePool` primed-state
/// hook), and `OnShieldDepleted` (re-resolved and revalidated AFTER `ShieldPrimedStateChanged` so callback mutations
/// are observed). Any escaping `NotYet` after the first counted write carries the partial-writes mark.
pub fn commit_shield(vm: &mut Vm, plan: &ShieldPlan) -> Result<(), VmError> {
    if plan.write_pool
        && let Some(pool) = plan.pool
    {
        preflight_commit(vm, pool, plan.new_value)?;
    }
    let before = ow_world::pools::Counters::read(vm);
    let committed = (|| -> Result<(), VmError> {
        commit_resist_notify_recent_damage(vm, plan.resist_notify);
        if let Some((victim, prop, ref updated)) = plan.recent_damage {
            vm.space.write(victim, PropAddr::scalar(prop), updated.clone())?;
        }
        commit_notify_recent_damage(vm, plan.absorb_notify);
        if plan.write_pool
            && let Some(pool) = plan.pool
        {
            let has_hook = vm.parity == ow_core::ParityMode::Off
                && vm.service::<ow_world::pools::ShieldPostStampHookOff>().is_some();
            let auth = scalar_bool(vm, pool, "bIsAuthoritative", WHAT)?;
            ow_world::pools::set_current(vm, pool, plan.new_value)?;
            if !has_hook && auth {
                crate::hit::pools::shield_post_stamp_hook(vm, pool)?;
            }
        }
        if let Some(dep) = plan.depletion_input {
            // Re-resolve and revalidate depletion after `ShieldPrimedStateChanged` so any skill activation or
            // controller/shield/cloak/damage-type mutation performed by the callback is honored.
            resident(vm, dep.victim)?;
            let reference = scalar_struct(vm, dep.victim, "ShieldArmor", WHAT)?;
            let r = ow_world::pools::read_ref(&vm.space, &reference)?;
            let fresh_pool = resolve_resident(vm, r)?;
            let fresh_dt = damage_type_byte(vm, dep.type_definition, WHAT)?;
            let fresh_plan = plan_on_shield_depleted(vm, dep.victim, dep.instigator, fresh_dt, fresh_pool)?;
            commit_on_shield_depleted(vm, &fresh_plan)?;
        }
        Ok(())
    })();
    committed.map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))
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
    require_not_skipped(vm, globals, prop, "TheGlobalsDefinition", WHAT)?;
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
    require_not_skipped(vm, o, p, name, WHAT)?;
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
    let damage = finite(WHAT, "the damage", damage)?.max(0.0);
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
