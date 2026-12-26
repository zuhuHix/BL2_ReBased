//! Owner: lane IMPL-SHIELD-PENETRATION-AND-DEPLETED (decision 2026-12-04-18).
//! Shield-penetration roll (`ShouldDamageSourcePenetrateShields`), `ShieldResourcePool` value-change primed-state hook,
//! and `WillowPawn.OnShieldDepleted` / `WillowAIPawn.OnShieldDepleted` in `ParityMode::Off`. AI-assisted (Antigravity /
//! Gemini 4 Neon).
//!
//! **Clean room.** Implemented from:
//! - `docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md` (#831, section 2),
//! - `docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` (#829, section 3) and hub ruling `2026-12-04-07`,
//! - `docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md` (#833, section 3)
//! alone; this lane did not read the executable, `local/analysis/`, Ghidra or REA output. **Every rule is UNVERIFIED
//! in the running game.** Reference mode is unchanged.
//!
//! - **Shield penetration ([`should_penetrate_shields`]):** write-free, load-free, RNG-free. Returns `false` for a
//!   non-`WillowPlayerController` instigator, non-`WillowDmgSource_Bullet` damage source, or
//!   `PercentChanceInstigatedBulletDmgIgnoresShields <= 0.001` (field identity **UNVERIFIED (fitted)**); returns `true`
//!   for `>= 100.0`; refuses `0.001 < chance < 100.0` with typed `NotPorted` ([`PENETRATION_ROLL`]) before any write or
//!   RNG draw.
//! - **`ShieldResourcePool` primed-state hook ([`plan_shield_primed`], [`commit_shield_primed`]):** on an authoritative
//!   `ShieldResourcePool`, resolves `Definition`, `AssociatedProvider` (`Controller`) -> `Pawn` (`WillowPawn`) ->
//!   `EquippedItems[0]` (`WillowShield`) -> `ShieldDef`, computes `bPrimed` across `EShieldPrimeMechanism` `0..=6` via
//!   [`crate::hit::pools::primed`], dry-runs `bPrimed` via `Heap::check_write_in`, and on change writes `bPrimed` and
//!   dispatches `ShieldPrimedStateChanged`.
//! - **`OnShieldDepleted` ([`plan_on_shield_depleted`], [`commit_on_shield_depleted`]):** write-free, load-free,
//!   dispatch-free preflight before any stage-10 write. Validates `WillowPawn` receiver, `ShieldArmor`-gated
//!   `GlobalSkillManager` events 10 (`bHasPoolBeenFullSinceLastBeingDepleted`) and 31, human-controlled
//!   `CombatMusicManager` shield-down threat (gated by `TimeBetweenShieldDownThreats` and `#801`'s `ThreatModelNoOp`
//!   logged harness setting per hub ruling `2026-12-04-07`), cloak check (`BodyClass`, `bCloaked`, AI
//!   `bVehicleBlockingActor`), and AI `BodyClass.LostShieldAnim` walk along `AnimationParentBody`.

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{NativeCall, Vm};
use ow_vm::error::VmError;
use ow_world::actors::Actors;

use crate::combat_music::{ThreatModelNoOp, bad, is_a};
use crate::hit::bind_fn;
use crate::links34_tail::{finite, resident};

/// Record for the shield-penetration rule (#831, section 2).
pub const PENETRATION_RECORD: &str = "docs/verification/NATIVE_SHIELD_PENETRATION_AND_SETLOCATION.md (section 2)";
/// Record for `OnShieldDepleted` and stage 10 depletion (#829, section 3).
pub const DEPLETED_RECORD: &str = "docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md (section 3)";
/// Record for the stage 10 `ShieldVar` fallback (#833, section 3).
pub const SHIELD_VAR_RECORD: &str = "docs/verification/NATIVE_DIALOG_TEMPLATE_AND_LOOT_GAMESTAGE.md (section 3)";

pub const SHOULD_PENETRATE_KEY: &str = "WillowGame.WillowDamageSource.ShouldDamageSourcePenetrateShields";
pub const ON_SHIELD_DEPLETED_KEYS: [&str; 3] = [
    "WillowGame.WillowPawn.OnShieldDepleted",
    "WillowGame.WillowPlayerPawn.OnShieldDepleted",
    "WillowGame.WillowAIPawn.OnShieldDepleted",
];

pub const PENETRATION_ROLL: &str = "ShouldDamageSourcePenetrateShields: random roll for 0.001 < chance < 100";
pub const UNLOADED_DAMAGE_SOURCE: &str = "ShouldDamageSourcePenetrateShields: DamageSource class is not loaded";
pub const SHIELD_ABSORBED_AMMO: &str = "AdjustDamage stage 10: DamageableInt.ShieldAbsorbedAmmo (strict bullet subclass or rocket)";
pub const NON_WILLOW_PAWN_DEPLETED: &str = "OnShieldDepleted: non-WillowPawn IDamageable";
pub const LAZY_SKILL_MANAGER: &str = "WillowPawn.OnShieldDepleted: lazy GlobalSkillManager creation";
pub const ACTIVE_SKILL_EVENT: &str = "Skill.NotifySkillEvent: active skill handler for shield-depleted event";
pub const DEFERRED_SKILLS: &str = "SkillEffectManager.NotifySkillEvent: non-empty DeferredSkillActivationList";
pub const LAZY_COMBAT_MUSIC: &str = "WillowPawn.OnShieldDepleted: lazy GlobalCombatMusicManager creation";
pub const SHIELD_DOWN_THREAT: &str = "CombatMusicManager.AddShieldDownThreat: the threat model";
pub const SHIELD_DOWN_THREAT_LINE: &str = "harness input: CombatMusicManager.AddShieldDownThreat: the threat model is \
     not modelled (no-op; hub ruling 2026-12-04-07 extending #801; UNVERIFIED)";
pub const UNCLOAK_ACTIVE: &str = "WillowPawn.Uncloak: active cloak or vehicle-blocking body";
pub const LOST_SHIELD_ANIM: &str = "WillowAIPawn.OnShieldDepleted: LostShieldAnim special move";
pub const LOST_SHIELD_ANIM_HEADLESS_LINE: &str = "harness input: WillowAIPawn.OnShieldDepleted \
     skipped LostShieldAnim special move (headless stand-in; Off only; UNVERIFIED)";
pub const LOST_SHIELD_ANIM_CYCLE: &str = "WillowAIPawn.OnShieldDepleted: cyclic or overly deep AnimationParentBody chain";
pub const SHIELD_VAR_NON_POSITIVE_MAX: &str = "AdjustDamage stage 10: ShieldVar hit with non-positive ShieldMaxVar";

/// Explicit opt-in `ParityMode::Off` service allowing `WillowAIPawn.OnShieldDepleted` to skip the unported
/// `LostShieldAnim` special move and log [`LOST_SHIELD_ANIM_HEADLESS_LINE`] on commit. Default Off and
/// `ParityMode::Reference` are unchanged. **UNVERIFIED** in the running game.
pub struct HeadlessLostShieldAnim;

/// Enables [`HeadlessLostShieldAnim`] on `vm` (`ParityMode::Off` only; `ParityMode::Reference` refuses).
pub fn enable_headless_lost_shield_anim(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "HeadlessLostShieldAnim".to_string(),
            reason: "headless LostShieldAnim stand-in is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(HeadlessLostShieldAnim)?;
    Ok(())
}

/// Explicit opt-in `ParityMode::Off` hook resolving `ShouldDamageSourcePenetrateShields` when
/// `0.001 < chance < 100.0` (instead of refusing with `NotPorted(PENETRATION_ROLL)`). Default Off and
/// `ParityMode::Reference` are unchanged. **UNVERIFIED** in the running game.
#[derive(Clone, Copy)]
pub struct ShieldPenetrationRollHookOff(
    pub fn(source: Option<ClassId>, instigator: Option<ObjRef>, chance: f32) -> Result<bool, VmError>,
);

/// Installs [`ShieldPenetrationRollHookOff`] on `vm` (`ParityMode::Off` only; `ParityMode::Reference` refuses).
pub fn install_shield_penetration_roll_hook_off(
    vm: &mut Vm,
    hook: fn(source: Option<ClassId>, instigator: Option<ObjRef>, chance: f32) -> Result<bool, VmError>,
) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "ShieldPenetrationRollHookOff".to_string(),
            reason: "shield penetration roll hook is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(ShieldPenetrationRollHookOff(hook))?;
    Ok(())
}

/// Explicit opt-in `ParityMode::Off` hook receiving active skill notifications during `OnShieldDepleted`
/// (`(active_skill_entry, skill_def, damage_type, notified_after_full)`), replacing the `ACTIVE_SKILL_EVENT`
/// refusal only when installed in `ParityMode::Off`. Default Off and `ParityMode::Reference` are unchanged.
/// **UNVERIFIED** in the running game.
#[derive(Clone, Copy)]
pub struct OffShieldSkillEventHook(
    pub fn(entry: ObjRef, skill_def: ObjRef, damage_type: u8, notified_after_full: bool) -> Result<(), VmError>,
);

/// Installs [`OffShieldSkillEventHook`] on `vm` (`ParityMode::Off` only; `ParityMode::Reference` refuses).
pub fn install_off_shield_skill_event_hook(
    vm: &mut Vm,
    hook: fn(entry: ObjRef, skill_def: ObjRef, damage_type: u8, notified_after_full: bool) -> Result<(), VmError>,
) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Err(VmError::Registration {
            key: "OffShieldSkillEventHook".to_string(),
            reason: "shield-depleted active-skill event hook is Off-only; Reference binds nothing",
        });
    }
    vm.add_service(OffShieldSkillEventHook(hook))?;
    Ok(())
}

const WHAT_PENETRATE: &str = "WillowDamageSource.ShouldDamageSourcePenetrateShields";
const WHAT_PRIMED: &str = "ShieldResourcePool.OnValueChanged";
const WHAT_DEPLETED: &str = "WillowPawn.OnShieldDepleted";

const WILLOW_PLAYER_CONTROLLER: &str = "WillowGame.WillowPlayerController";
const WILLOW_BULLET_SOURCE: &str = "WillowGame.WillowDmgSource_Bullet";
const WILLOW_ROCKET_SOURCE: &str = "WillowGame.WillowDmgSource_Rocket";
const SHIELD_POOL_CLASS: &str = "WillowGame.ShieldResourcePool";
const WILLOW_PAWN: &str = "WillowGame.WillowPawn";
const WILLOW_AI_PAWN: &str = "WillowGame.WillowAIPawn";
const WILLOW_GAME_INFO: &str = "WillowGame.WillowGameInfo";

fn scalar_prop(vm: &Vm, o: ObjRef, name: &str, want: &str, fits: fn(&PropKind) -> bool, what: &str) -> Result<PropId, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| bad(what, format!("declares no {name}")))?;
    if vm.defs.is_skipped_or_inherited(&vm.space, o, p) {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped on decode (tainted default)"),
            DEPLETED_RECORD,
        )
        .into());
    }
    match vm.space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && fits(&d.kind) => Ok(p),
        other => Err(bad(what, format!("{name} is declared as {other:?}, not a scalar {want}"))),
    }
}

fn scalar_bool(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<bool, VmError> {
    let p = scalar_prop(vm, o, name, "bool", |k| matches!(k, PropKind::Bool), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Bool(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a bool", other.kind_name()))),
    }
}

fn scalar_byte(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<u8, VmError> {
    let p = scalar_prop(vm, o, name, "byte", |k| matches!(k, PropKind::Byte { .. }), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Byte(b) => Ok(*b),
        other => Err(bad(what, format!("{name} holds {}, not a byte", other.kind_name()))),
    }
}

fn scalar_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<f32, VmError> {
    let p = scalar_prop(vm, o, name, "float", |k| matches!(k, PropKind::Float | PropKind::FloatAttribute), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => finite(what, name, *f),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_strict_float(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(PropId, f32), VmError> {
    let p = scalar_prop(vm, o, name, "float", |k| matches!(k, PropKind::Float), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Float(f) => Ok((p, finite(what, name, *f)?)),
        other => Err(bad(what, format!("{name} holds {}, not a float", other.kind_name()))),
    }
}

fn scalar_object(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    let p = scalar_prop(vm, o, name, "object", |k| matches!(k, PropKind::Object { .. }), what)?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Object(r) => Ok(*r),
        other => Err(bad(what, format!("{name} holds {}, not an object", other.kind_name()))),
    }
}

fn object_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<Option<ObjRef>>, VmError> {
    let p = scalar_prop(
        vm,
        o,
        name,
        "array of objects",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Object { .. })),
        what,
    )?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for v in items.iter() {
                match v {
                    Value::Object(r) => out.push(*r),
                    other => return Err(bad(what, format!("{name} element holds {}, not an object", other.kind_name()))),
                }
            }
            Ok(out)
        }
        other => Err(bad(what, format!("{name} holds {}, not an array", other.kind_name()))),
    }
}

fn byte_array(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Vec<u8>, VmError> {
    let p = scalar_prop(
        vm,
        o,
        name,
        "array of bytes",
        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Byte { .. })),
        what,
    )?;
    match vm.space.read(o, PropAddr::scalar(p))? {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for v in items.iter() {
                match v {
                    Value::Byte(b) => out.push(*b),
                    other => return Err(bad(what, format!("{name} element holds {}, not a byte", other.kind_name()))),
                }
            }
            Ok(out)
        }
        other => Err(bad(what, format!("{name} holds {}, not an array", other.kind_name()))),
    }
}

fn class_is_bullet(vm: &Vm, cls: ClassId) -> Result<bool, VmError> {
    let Some(first) = vm.space.classes.get_layout(cls) else {
        return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
    };
    if !first.is_defined() {
        return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
    }
    let mut cursor = Some(cls);
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
        };
        if !l.is_defined() {
            return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
        }
        if l.path().as_str().eq_ignore_ascii_case(WILLOW_BULLET_SOURCE) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

// --- Shield penetration (#831, section 2) ---------------------------------------------------------------------------

/// `WillowDamageSource.ShouldDamageSourcePenetrateShields(DamageSource, DamageInstigator)` in Off (module
/// documentation). Strictly write-free, load-free and RNG-free.
pub fn should_penetrate_shields(vm: &Vm, source: Option<ClassId>, instigator: Option<ObjRef>) -> Result<bool, VmError> {
    let Some(inst) = instigator else { return Ok(false) };
    resident(vm, inst)?;
    if !is_a(vm, inst, WILLOW_PLAYER_CONTROLLER)? {
        return Ok(false);
    }
    let Some(cls) = source else { return Ok(false) };
    if !class_is_bullet(vm, cls)? {
        return Ok(false);
    }
    // `PercentChanceInstigatedBulletDmgIgnoresShields` is identified by layout fit (UNVERIFIED (fitted), #831 §1).
    let chance = scalar_float(vm, inst, "PercentChanceInstigatedBulletDmgIgnoresShields", WHAT_PENETRATE)?;
    if chance <= 0.001 {
        return Ok(false);
    }
    if chance >= 100.0 {
        return Ok(true);
    }
    if vm.parity == ParityMode::Off
        && let Some(hook_cell) = vm.service::<ShieldPenetrationRollHookOff>()
    {
        let hook = hook_cell
            .try_borrow()
            .map_err(|_| VmError::ServiceBorrowed("ShieldPenetrationRollHookOff"))?
            .0;
        return hook(Some(cls), Some(inst), chance);
    }
    Err(NotYet::not_ported(PENETRATION_ROLL, PENETRATION_RECORD).into())
}

/// `CanDamageSourceBeAbsorbedByShields(DamageSource)` (#831, section 2.1, UNVERIFIED in game):
/// returns `true` for strict subclasses of `WillowGame.WillowDmgSource_Bullet` (not exact `WillowDmgSource_Bullet`)
/// and for exact `WillowGame.WillowDmgSource_Rocket`. Write-free and load-free.
pub fn can_source_be_absorbed_by_shields(vm: &Vm, source: Option<ClassId>) -> Result<bool, VmError> {
    let Some(cls) = source else { return Ok(false) };
    let Some(first) = vm.space.classes.get_layout(cls) else {
        return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
    };
    if !first.is_defined() {
        return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
    }
    if first.path().as_str().eq_ignore_ascii_case(WILLOW_ROCKET_SOURCE) {
        return Ok(true);
    }
    if first.path().as_str().eq_ignore_ascii_case(WILLOW_BULLET_SOURCE) {
        return Ok(false);
    }
    let mut cursor = first.super_class();
    let mut steps = 0usize;
    while let Some(c) = cursor.filter(|_| steps < 256) {
        steps += 1;
        let Some(l) = vm.space.classes.get_layout(c) else {
            return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
        };
        if !l.is_defined() {
            return Err(NotYet::not_read(UNLOADED_DAMAGE_SOURCE, PENETRATION_RECORD).into());
        }
        if l.path().as_str().eq_ignore_ascii_case(WILLOW_BULLET_SOURCE) {
            return Ok(true);
        }
        cursor = l.super_class();
    }
    Ok(false)
}

// --- ShieldResourcePool OnValueChanged primed-state hook (#829, section 3.1) ----------------------------------------

/// Pre-validated `WillowShield.bPrimed` update and `ShieldPrimedStateChanged` dispatch, delegated directly to the
/// shared pool hook in [`crate::hit::pools`].
#[derive(Debug, Clone, Copy)]
pub struct PrimedWrite {
    pub shield: ObjRef,
    pub prop: PropId,
    pub primed: bool,
}

/// Write-free, load-free, dispatch-free preflight for `ShieldResourcePool::OnValueChanged` after writing `new_value`
/// into `pool`. Delegates to the single shared pool hook (`crate::hit::pools::shield_plan`) so clamping matches
/// `ow_world::pools::stored_value` while `primed(...)` compares against the untruncated `MaxValue`.
pub fn plan_shield_primed(vm: &Vm, pool: ObjRef, new_value: f32) -> Result<Option<PrimedWrite>, VmError> {
    let new_value = finite(WHAT_PRIMED, "the new shield value", new_value)?;
    resident(vm, pool)?;
    if !is_a(vm, pool, SHIELD_POOL_CLASS)? {
        return Ok(None);
    }
    if !scalar_bool(vm, pool, "bIsAuthoritative", WHAT_PRIMED)? {
        return Ok(None);
    }
    let min = scalar_float(vm, pool, "MinValue", WHAT_PRIMED)?;
    let max = scalar_float(vm, pool, "MaxValue", WHAT_PRIMED)?;
    let Some(definition) = scalar_object(vm, pool, "Definition", WHAT_PRIMED)? else {
        return Ok(None);
    };
    resident(vm, definition)?;
    let integer_only = if let Some(resource) = scalar_object(vm, definition, "Resource", WHAT_PRIMED)? {
        resident(vm, resource)?;
        scalar_bool(vm, resource, "bIntegerOnlyUpdates", WHAT_PRIMED)?
    } else {
        false
    };
    // Match `ow_world::pools::stored_value`: truncate `val` and clamp ceiling when integer-only, leaving pool's
    // `MaxValue` untouched for `crate::hit::pools::shield_plan`.
    let (v, clamp_max) = if integer_only { (new_value.trunc(), max.trunc()) } else { (new_value, max) };
    let low = if clamp_max < v { clamp_max } else { v };
    let stored_current = finite(WHAT_PRIMED, "the stored shield value", if min < low { low } else { min })?;
    let Some((shield, primed)) = crate::hit::pools::shield_plan(vm, pool, Some(stored_current))? else {
        return Ok(None);
    };
    let prop = scalar_prop(vm, shield, "bPrimed", "bool", |k| matches!(k, PropKind::Bool), WHAT_PRIMED)?;
    Ok(Some(PrimedWrite { shield, prop, primed }))
}

/// Commits `WillowShield.bPrimed` and calls script event `WillowShield.ShieldPrimedStateChanged()`, delegating
/// directly to [`crate::hit::pools::apply_shield_plan`].
pub fn commit_shield_primed(vm: &mut Vm, p: &PrimedWrite) -> Result<(), VmError> {
    crate::hit::pools::apply_shield_plan(vm, Some((p.shield, p.primed)))
}

// --- WillowPawn / WillowAIPawn OnShieldDepleted (#829, section 3.2 & 3.3) -------------------------------------------

/// Write-free, load-free, dispatch-free preflight result for `WillowPawn.OnShieldDepleted` /
/// `WillowAIPawn.OnShieldDepleted`.
#[derive(Debug, Clone)]
pub struct DepletedPlan {
    /// Resident `GlobalSkillManager` and its `bAllowSkillActivation` property to write `true` (events 10 / 31).
    pub skill_manager_write: Option<(ObjRef, PropId)>,
    /// Whether `bHasPoolBeenFullSinceLastBeingDepleted` was set (event 10 in addition to event 31).
    pub notified_after_full: bool,
    /// Resident `GlobalCombatMusicManager`, its `LastTimeAddedShieldDownThreat` property, and new `TimeSeconds`
    /// under [`ThreatModelNoOp`].
    pub combat_music_write: Option<(ObjRef, PropId, f32)>,
    /// Active skill `(entry, skill_def, damage_type)` notifications queued under [`OffShieldSkillEventHook`] in
    /// `ParityMode::Off`.
    pub active_skill_events: Vec<(ObjRef, ObjRef, u8)>,
    /// Recorded `(body_class, damage_type)` when `LostShieldAnim` is skipped under [`HeadlessLostShieldAnim`] in
    /// `ParityMode::Off`.
    pub lost_shield_anim: Option<(ObjRef, u8)>,
}

fn is_human_controlled(vm: &Vm, pawn: ObjRef, controller: Option<ObjRef>) -> Result<bool, VmError> {
    if let Some(c) = controller {
        return scalar_bool(vm, c, "bIsPlayer", WHAT_DEPLETED);
    }
    let Some(vehicle) = scalar_object(vm, pawn, "DrivenVehicle", WHAT_DEPLETED)? else {
        return Ok(false);
    };
    resident(vm, vehicle)?;
    let Some(vc) = scalar_object(vm, vehicle, "Controller", WHAT_DEPLETED)? else {
        return Ok(false);
    };
    resident(vm, vc)?;
    scalar_bool(vm, vc, "bIsPlayer", WHAT_DEPLETED)
}

/// Write-free, load-free, dispatch-free preflight for `OnShieldDepleted(DamageInstigator, DamageType)`.
///
/// `valid_pool` is `Some(pool)` when `ShieldArmor` resolved to a valid resident pool, or `None` when `ShieldArmor` has
/// no valid pool (such as the stage-10 `ShieldVar` fallback, which skips the `ShieldArmor`-gated skill-event and
/// combat-music block and still runs the cloak and AI `LostShieldAnim` checks).
pub fn plan_on_shield_depleted(
    vm: &Vm,
    victim: ObjRef,
    _instigator: Option<ObjRef>,
    damage_type: u8,
    valid_pool: Option<ObjRef>,
) -> Result<DepletedPlan, VmError> {
    resident(vm, victim)?;
    if !is_a(vm, victim, WILLOW_PAWN)? {
        return Err(NotYet::not_read(NON_WILLOW_PAWN_DEPLETED, DEPLETED_RECORD).into());
    }

    let mut skill_manager_write = None;
    let mut notified_after_full = false;
    let mut combat_music_write = None;
    let mut active_skill_events: Vec<(ObjRef, ObjRef, u8)> = Vec::new();
    let mut lost_shield_anim: Option<(ObjRef, u8)> = None;

    // 1. Skill events (10 & 31) and combat music: only when WorldInfo exists, WorldInfo.Game is a WillowGameInfo, and
    //    ShieldArmor resolved to a valid ResourcePool.
    if let Some(pool) = valid_pool {
        resident(vm, pool)?;
        let info = match vm.service::<Actors>() {
            Some(a) => a.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info(),
            None => None,
        };
        if let Some(info) = info {
            resident(vm, info)?;
            if let Some(game) = scalar_object(vm, info, "Game", WHAT_DEPLETED)?
                && is_a(vm, game, WILLOW_GAME_INFO)?
            {
                resident(vm, game)?;
                {
                    notified_after_full = scalar_bool(vm, pool, "bHasPoolBeenFullSinceLastBeingDepleted", WHAT_DEPLETED)?;
                    let victim_ctrl = scalar_object(vm, victim, "Controller", WHAT_DEPLETED)?;
                    if let Some(c) = victim_ctrl {
                        resident(vm, c)?;
                    }

                    // GlobalSkillManager: lazy creation refused before mutation; resident manager preflights events 10 & 31.
                    let Some(sm) = scalar_object(vm, game, "GlobalSkillManager", WHAT_DEPLETED)? else {
                        return Err(NotYet::not_read(LAZY_SKILL_MANAGER, DEPLETED_RECORD).into());
                    };
                    resident(vm, sm)?;
                    let active = object_array(vm, sm, "ActiveSkills", WHAT_DEPLETED)?;
                    let deferred_prop = scalar_prop(
                        vm,
                        sm,
                        "DeferredSkillActivationList",
                        "array of structs",
                        |k| matches!(k, PropKind::Array(inner) if matches!(**inner, PropKind::Struct(_))),
                        WHAT_DEPLETED,
                    )?;
                    let expected_struct = match vm.space.classes.decl(deferred_prop).map(|d| &d.kind) {
                        Some(PropKind::Array(inner)) => match **inner {
                            PropKind::Struct(ty) => ty,
                            _ => {
                                return Err(bad(
                                    WHAT_DEPLETED,
                                    "DeferredSkillActivationList element type is not a struct",
                                ));
                            }
                        },
                        _ => {
                            return Err(bad(
                                WHAT_DEPLETED,
                                "DeferredSkillActivationList is not declared as an array of structs",
                            ));
                        }
                    };
                    let canonical_struct = vm
                        .space
                        .classes
                        .struct_by_path(crate::skill_event::DEFERRED_ACTIVATION_STRUCT)
                        .ok_or_else(|| {
                            bad(
                                WHAT_DEPLETED,
                                format!("{} is not declared", crate::skill_event::DEFERRED_ACTIVATION_STRUCT),
                            )
                        })?;
                    if expected_struct != canonical_struct {
                        let got = vm
                            .space
                            .classes
                            .struct_layout(expected_struct)
                            .map_or_else(|| format!("{expected_struct:?}"), |l| l.path().to_string());
                        return Err(bad(
                            WHAT_DEPLETED,
                            format!(
                                "DeferredSkillActivationList element struct is {got}, expected {}",
                                crate::skill_event::DEFERRED_ACTIVATION_STRUCT
                            ),
                        ));
                    }
                    let deferred_empty = match vm.space.read(sm, PropAddr::scalar(deferred_prop))? {
                        Value::Array(items) => {
                            for item in items.iter() {
                                match item {
                                    Value::Struct(s) if s.ty == expected_struct => {}
                                    Value::Struct(_) => {
                                        return Err(bad(
                                            WHAT_DEPLETED,
                                            "DeferredSkillActivationList contains a struct of the wrong type",
                                        ));
                                    }
                                    other => {
                                        return Err(bad(
                                            WHAT_DEPLETED,
                                            format!(
                                                "DeferredSkillActivationList element holds {}, not a struct",
                                                other.kind_name()
                                            ),
                                        ));
                                    }
                                }
                            }
                            items.is_empty()
                        }
                        other => {
                            return Err(bad(
                                WHAT_DEPLETED,
                                format!("DeferredSkillActivationList holds {}, not an array", other.kind_name()),
                            ));
                        }
                    };
                    let allow_prop =
                        scalar_prop(vm, sm, "bAllowSkillActivation", "bool", |k| matches!(k, PropKind::Bool), WHAT_DEPLETED)?;
                    match vm.space.read(sm, PropAddr::scalar(allow_prop))? {
                        Value::Bool(_) => {}
                        other => {
                            return Err(bad(
                                WHAT_DEPLETED,
                                format!("bAllowSkillActivation holds {}, not a bool", other.kind_name()),
                            ));
                        }
                    }
                    let has_skill_hook = vm.parity == ParityMode::Off
                        && vm.service::<OffShieldSkillEventHook>().is_some();
                    for entry in active {
                        let Some(entry) = entry else {
                            return Err(bad(WHAT_DEPLETED, "ActiveSkills contains a None entry"));
                        };
                        resident(vm, entry)?;
                        let sk_inst = scalar_object(vm, entry, "SkillInstigator", WHAT_DEPLETED)?;
                        let sk_def = scalar_object(vm, entry, "Definition", WHAT_DEPLETED)?;
                        if sk_inst == victim_ctrl
                            && let Some(def) = sk_def
                        {
                            if has_skill_hook {
                                active_skill_events.push((entry, def, damage_type));
                            } else {
                                return Err(NotYet::not_ported(ACTIVE_SKILL_EVENT, DEPLETED_RECORD).into());
                            }
                        }
                    }
                    if !deferred_empty {
                        return Err(NotYet::not_read(DEFERRED_SKILLS, DEPLETED_RECORD).into());
                    }
                    vm.space
                        .heap
                        .check_write_in(&vm.space.classes, sm, PropAddr::scalar(allow_prop), &[], &Value::Bool(true))
                        .map_err(|e| bad(WHAT_DEPLETED, e.to_string()))?;
                    skill_manager_write = Some((sm, allow_prop));

                    // CombatMusicManager shield-down threat for human-controlled pawns.
                    if is_human_controlled(vm, victim, victim_ctrl)? {
                        let Some(cmm) = scalar_object(vm, game, "GlobalCombatMusicManager", WHAT_DEPLETED)? else {
                            return Err(NotYet::not_read(LAZY_COMBAT_MUSIC, DEPLETED_RECORD).into());
                        };
                        resident(vm, cmm)?;
                        let params = scalar_object(vm, cmm, "CombatMusicParams", WHAT_DEPLETED)?;
                        let (last_prop, last_time) =
                            scalar_strict_float(vm, cmm, "LastTimeAddedShieldDownThreat", WHAT_DEPLETED)?;
                        if let Some(params) = params {
                            resident(vm, params)?;
                            let (_, cooldown) = scalar_strict_float(vm, params, "TimeBetweenShieldDownThreats", WHAT_DEPLETED)?;
                            let (_, _threat) = scalar_strict_float(vm, params, "ThreatFromShieldDown", WHAT_DEPLETED)?;
                            let (_, now) = scalar_strict_float(vm, info, "TimeSeconds", WHAT_DEPLETED)?;
                            let elapsed = finite(WHAT_DEPLETED, "TimeSeconds - LastTimeAddedShieldDownThreat", now - last_time)?;
                            if elapsed >= cooldown {
                                vm.space
                                    .heap
                                    .check_write_in(&vm.space.classes, cmm, PropAddr::scalar(last_prop), &[], &Value::Float(now))
                                    .map_err(|e| bad(WHAT_DEPLETED, e.to_string()))?;
                                if vm.service::<ThreatModelNoOp>().is_none() {
                                    return Err(NotYet::not_read(SHIELD_DOWN_THREAT, DEPLETED_RECORD).into());
                                }
                                combat_music_write = Some((cmm, last_prop, now));
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Cloak check (always runs, even without WorldInfo/Game or valid ShieldArmor).
    //    On WillowAIPawn, Uncloak() still fires AIClass.OnUncloak when bCloaked != 0 even if BodyClass is None.
    //    Only require residency on BodyClass when its fields are actually dereferenced (AI bVehicleBlockingActor /
    //    LostShieldAnim walk).
    let body_class = scalar_object(vm, victim, "BodyClass", WHAT_DEPLETED)?;
    let cloaked = scalar_byte(vm, victim, "bCloaked", WHAT_DEPLETED)?;
    let is_ai = is_a(vm, victim, WILLOW_AI_PAWN)?;
    if cloaked != 0 && (body_class.is_some() || is_ai) {
        return Err(NotYet::not_read(UNCLOAK_ACTIVE, DEPLETED_RECORD).into());
    }
    if is_ai
        && let Some(bc) = body_class
    {
        resident(vm, bc)?;
        if scalar_bool(vm, bc, "bVehicleBlockingActor", WHAT_DEPLETED)? {
            return Err(NotYet::not_read(UNCLOAK_ACTIVE, DEPLETED_RECORD).into());
        }
    }

    // 3. WillowAIPawn LostShieldAnim walk along AnimationParentBody.
    if is_ai {
        let sm_comp = scalar_object(vm, victim, "SMComponent", WHAT_DEPLETED)?;
        if let (Some(bc), Some(smc)) = (body_class, sm_comp) {
            resident(vm, smc)?;
            let mut visited: Vec<ObjRef> = Vec::new();
            let mut cur = Some(bc);
            while let Some(body) = cur {
                if visited.contains(&body) || visited.len() >= 256 {
                    return Err(NotYet::not_read(LOST_SHIELD_ANIM_CYCLE, DEPLETED_RECORD).into());
                }
                visited.push(body);
                resident(vm, body)?;
                let parent = scalar_object(vm, body, "AnimationParentBody", WHAT_DEPLETED)?;
                let anim = scalar_object(vm, body, "LostShieldAnim", WHAT_DEPLETED)?;
                let triggers = byte_array(vm, body, "LostShieldDamageTriggers", WHAT_DEPLETED)?;
                if anim.is_some() {
                    if triggers.contains(&damage_type) {
                        if vm.parity == ParityMode::Off
                            && vm.service::<HeadlessLostShieldAnim>().is_some()
                        {
                            lost_shield_anim = Some((body, damage_type));
                            break;
                        }
                        return Err(NotYet::not_ported(LOST_SHIELD_ANIM, DEPLETED_RECORD).into());
                    }
                    break;
                }
                cur = parent;
            }
        }
    }

    Ok(DepletedPlan {
        skill_manager_write,
        notified_after_full,
        combat_music_write,
        active_skill_events,
        lost_shield_anim,
    })
}

/// Re-checks [`DepletedPlan`]'s pending writes before commit.
pub fn check_depleted_commit(vm: &Vm, plan: &DepletedPlan) -> Result<(), VmError> {
    if let Some((sm, allow_prop)) = plan.skill_manager_write {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, sm, PropAddr::scalar(allow_prop), &[], &Value::Bool(true))
            .map_err(|e| bad(WHAT_DEPLETED, e.to_string()))?;
    }
    if let Some((cmm, last_prop, now)) = plan.combat_music_write {
        vm.space
            .heap
            .check_write_in(&vm.space.classes, cmm, PropAddr::scalar(last_prop), &[], &Value::Float(now))
            .map_err(|e| bad(WHAT_DEPLETED, e.to_string()))?;
    }
    Ok(())
}

/// Commits [`DepletedPlan`] in engine order: skill manager `bAllowSkillActivation := true`, then combat music
/// `LastTimeAddedShieldDownThreat := TimeSeconds` + [`SHIELD_DOWN_THREAT_LINE`] when `ThreatModelNoOp` is enabled.
/// Wraps any escaping refusal after the first counted write with `after_counted_writes`.
pub fn commit_on_shield_depleted(vm: &mut Vm, plan: &DepletedPlan) -> Result<(), VmError> {
    let before = ow_world::pools::Counters::read(vm);
    let committed = (|| -> Result<(), VmError> {
        if let Some((sm, allow_prop)) = plan.skill_manager_write {
            vm.space.write(sm, PropAddr::scalar(allow_prop), Value::Bool(true))?;
        }
        if let Some((cmm, last_prop, now)) = plan.combat_music_write {
            vm.space.write(cmm, PropAddr::scalar(last_prop), Value::Float(now))?;
            vm.log.push(SHIELD_DOWN_THREAT_LINE.to_string());
        }
        if vm.parity == ParityMode::Off
            && !plan.active_skill_events.is_empty()
            && let Some(hook_cell) = vm.service::<OffShieldSkillEventHook>()
        {
            let hook = hook_cell
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("OffShieldSkillEventHook"))?
                .0;
            for &(entry, def, damage_type) in &plan.active_skill_events {
                hook(entry, def, damage_type, plan.notified_after_full)?;
            }
        }
        if plan.lost_shield_anim.is_some()
            && vm.parity == ParityMode::Off
            && vm.service::<HeadlessLostShieldAnim>().is_some()
        {
            vm.log.push(LOST_SHIELD_ANIM_HEADLESS_LINE.to_string());
        }
        Ok(())
    })();
    committed.map_err(|e| ow_world::pools::after_counted_writes(vm, before, e))
}

/// Standalone `WillowPawn.OnShieldDepleted(DamageInstigator, DamageType)` (and `WillowPlayerPawn` / `WillowAIPawn`
/// overrides) in Off.
pub fn on_shield_depleted(vm: &mut Vm, victim: ObjRef, instigator: Option<ObjRef>, damage_type: u8) -> Result<(), VmError> {
    resident(vm, victim)?;
    if !is_a(vm, victim, WILLOW_PAWN)? {
        return Err(NotYet::not_read(NON_WILLOW_PAWN_DEPLETED, DEPLETED_RECORD).into());
    }
    let shield_prop =
        scalar_prop(vm, victim, "ShieldArmor", "struct", |k| matches!(k, PropKind::Struct(_)), WHAT_DEPLETED)?;
    let reference = vm.space.read(victim, PropAddr::scalar(shield_prop))?.clone();
    let r = ow_world::pools::read_ref(&vm.space, &reference)?;
    let valid_pool = crate::shield_stage::resolve_resident(vm, r)?;
    let plan = plan_on_shield_depleted(vm, victim, instigator, damage_type, valid_pool)?;
    commit_on_shield_depleted(vm, &plan)
}

/// Extracts `DamageType` byte from `WillowDamageTypeDef` (`0` when `None`), validating scalar byte (`array_dim == 1`).
pub(crate) fn damage_type_byte(vm: &Vm, type_definition: Option<ObjRef>, what: &str) -> Result<u8, VmError> {
    let Some(t) = type_definition else { return Ok(0) };
    resident(vm, t)?;
    scalar_byte(vm, t, "DamageType", what)
}

fn penetrate_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    if c.arg_count() < 2 || !c.has(0) || !c.has(1) {
        return Err(bad(WHAT_PENETRATE, "expected required DamageSource and DamageInstigator arguments"));
    }
    let source = match c.arg(0)? {
        Value::None | Value::Class(None) | Value::Object(None) => None,
        Value::Class(Some(cls)) => Some(*cls),
        other => return Err(bad(WHAT_PENETRATE, format!("DamageSource holds {}, not a class or None", other.kind_name()))),
    };
    let instigator = match c.arg(1)? {
        Value::None | Value::Object(None) => None,
        Value::Object(Some(o)) => Some(*o),
        other => {
            return Err(bad(
                WHAT_PENETRATE,
                format!("DamageInstigator holds {}, not an object or None", other.kind_name()),
            ));
        }
    };
    Ok(Value::Bool(should_penetrate_shields(c.vm, source, instigator)?))
}

fn depleted_native(c: &mut NativeCall<'_>) -> Result<Value, VmError> {
    let victim = c.this.ok_or_else(|| bad(WHAT_DEPLETED, "called without a receiver"))?;
    if c.arg_count() < 2 || !c.has(0) || !c.has(1) {
        return Err(bad(WHAT_DEPLETED, "expected required DamageInstigator and DamageType arguments"));
    }
    let instigator = match c.arg(0)? {
        Value::None | Value::Object(None) => None,
        Value::Object(Some(o)) => Some(*o),
        other => {
            return Err(bad(
                WHAT_DEPLETED,
                format!("DamageInstigator holds {}, not an object or None", other.kind_name()),
            ));
        }
    };
    let damage_type = match c.arg(1)? {
        Value::Byte(b) => *b,
        other => return Err(bad(WHAT_DEPLETED, format!("DamageType holds {}, not a byte", other.kind_name()))),
    };
    on_shield_depleted(c.vm, victim, instigator, damage_type)?;
    Ok(Value::None)
}

/// Binds `ShouldDamageSourcePenetrateShields` and `OnShieldDepleted` in Off (keep-existing). Reference binds nothing.
pub fn register(vm: &mut Vm) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    bind_fn(vm, SHOULD_PENETRATE_KEY, penetrate_native)?;
    for key in ON_SHIELD_DEPLETED_KEYS {
        bind_fn(vm, key, depleted_native)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "shield_depleted_tests.rs"]
mod tests;
