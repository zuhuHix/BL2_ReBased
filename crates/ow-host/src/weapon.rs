//! Owner: lane H4-WEAPON (extended by lane H4-WEAPON2). The held weapon of the play mode: world-inventory active
//! weapon resolution with `--weapon FILE` override, firing mechanics wired to `ow-combat::firing`, composed
//! world-collision and pawn-bounds raycasting, and a combat hit dispatch bridge into `ow-combat`'s hit/damage/kill
//! pipeline.
//!
//! AI-assisted (Claude Code, Antigravity / Gemini 4 Neon). Decisions: `docs/decisions/2026-11/2026-11-16-61-*`
//! (H4-WEAPON) and `docs/decisions/2026-12/2026-12-07-*-host-weapon-combat-bridge-h4-weapon2.md` (H4-WEAPON2).
//!
//! **Which weapon.**
//! - `--weapon FILE` ([`parse_spec`], [`evaluate`]) overrides world-inventory resolution: it names a weapon's
//!   definition, balance, manufacturer, parts, prefix, title and level (the fields of `ow-package --item-stats
//!   --data`) and evaluates it in an `ow_world::World` via W4-STATS (`instantiate_stats`, `instance_stat`). A weapon
//!   file names game objects: keep it under ignored `local/`.
//! - Otherwise, [`resolve_equipped_weapon`] inspects a player pawn in an `ow_world::World` (`ParityMode::Off` only,
//!   strictly read-only and load-free): first `Pawn.Weapon`, then the first readied `WillowWeapon` in
//!   `Pawn.InvManager.InventoryChain`. When no world or no equipped weapon exists (or under `ParityMode::Reference`,
//!   keeping Reference behaviour unchanged), it answers `NotYet` ([`equipped_weapon`], rule R3).
//!   [`resolve_weapon_with_override`] and [`resolve_or_override`] compose both sources with `--weapon` taking
//!   precedence.
//!
//! **In which world (`evaluate`).** Not `ow-balance`'s `OfflineWorld`, which answers every attribute change
//! notification `NotYet` (it has no world), and instantiating a weapon writes an attribute whose owner is notified, so
//! a weapon never evaluates there (seen on the installed game, decision 61). [`evaluate`] uses an `ow_world::World`
//! instead and registers a `WillowGame.WillowWeapon` override that only records which properties were notified;
//! [`WeaponStats::notifications_not_applied`] names them (review r1 of PR #366).
//!
//! **Firing mechanics (`Gun::step` and `Gun::step_combat`, once per simulation step):**
//! - Trigger and burst gating: wired to `ow_combat::firing::Burst` (`AutomaticBurstCount` 0 = full automatic while
//!   trigger held, 1 = semi-automatic one shot per press, N > 1 = N-round burst per press), `firing::fire_interval`
//!   (no spin-up read here) and `firing::burst_interval` (NATIVE_WEAPON_FIRING.md section 1.5, UNVERIFIED). With no
//!   weapon (`Err(NotYet)`), one probe-range shot per press.
//! - Pellets and spread: `ProjectilesPerShot` (clamped to `1..=MAX_HOST_PELLETS`) independent rays per trigger pull;
//!   when `spread_degrees > 0.0` each pellet draws two floats from `GameRng::crt(CrtStream::FiringSpread)` and applies
//!   `ow_combat::firing::spread_offset` in the aim's local frame (NATIVE_WEAPON_FIRING.md section 1.4; spread disc
//!   formula confirmed live in WEAPON_PROJECTILES.md section 10, host local-frame application UNVERIFIED).
//! - Magazine ammo and reload: when `clip_size` is configured, each trigger pull consumes `shot_cost` once per shot
//!   (regardless of pellet count) from `AmmoState` (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 2, UNVERIFIED). Reloads
//!   (manual via [`Gun::begin_reload`] or automatic via `AbortRefireShared` after the refire tick when a shot empties
//!   the clip with spare ammo) advance a [`ReloadState`] timer refilling the clip at `ReloadTime *
//!   ReloadCompletePercent` and returning to active at `ReloadTime`; [`Gun::abort_reload`] cancels without refilling if
//!   not yet past `refill_at` (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 7, UNVERIFIED). Legacy [`WeaponStats::new`]
//!   leaves `clip_size: None`, `automatic_burst_count: 0` and `spread_degrees: 0.0`, keeping all existing callers and
//!   digests unchanged.
//! - Trace range: `WeaponRange` (`RangeSource::Weapon`), or [`PROBE_RANGE`] (`RangeSource::Probe`, host stand-in) when
//!   absent.
//!
//! **Pawn target hit-testing and combat bridge (H4-WEAPON2, supports slice Links 3, 5, 8):**
//! - [`trace_world_and_pawns`] composes H4 `CollisionWorld::trace` (point ray) with vertical cylinder and capsule
//!   bounds ([`PawnTarget`], [`ray_intersect_shape`]) for world pawns: the nearest impact wins (wall wins exact ties,
//!   earlier target in slice order wins pawn-vs-pawn ties). Upper-band head/crit zone tagging (`is_crit` via
//!   `head_zone_fraction`) is a labelled host stand-in (UNVERIFIED as the game's per-bone skeletal hit-region trace).
//! - [`dispatch_pawn_hit`] and [`dispatch_combat_shot`] invoke `ow_combat::hit::hit_with` (and
//!   `ow_combat::hit::shot::plan_shot` + `process_instant_hit_bullet` when a `WillowWeapon` + firing mode route is
//!   used) on the hit pawn, after write-free, load-free preflight in `ParityMode::Off`. Any Off refusal after an
//!   actual write carries `"stopped after partial writes: "` via `ow_world::pools::after_counted_writes`.
//!   `ow_combat::hit::hit_with` currently passes zeroed `HitInfo`, so crit-region multiplication inside `AdjustDamage`
//!   is not fabricated here (`is_crit` is reported honestly on [`PawnHitDispatch`]).
//!
//! Everything here is UNVERIFIED in the running game unless a cited record states otherwise.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use ow_attr::AttributeSystem;
use ow_attr::api::{AttrWorld, EvalCx};
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount, Playthrough,
};
use ow_combat::firing::{
    AccuracyPool, Burst, DOT_PERIOD, Kick, KickData, LevelChanceScale, Offset, Vec3 as CombatVec3, accuracy_offset,
    dot_advance, dot_finish, fire_interval_chance_factor, momentum_velocity, multi_projectile_damage, status_chance,
    status_level_scale,
};
use ow_combat::hit::shot::{BulletImpactOutcome, ImpactRecord, plan_shot, process_instant_hit_bullet};
use ow_combat::hit::{CombatState, HitReport, ShotParts, hit_with};
use ow_core::num::{atan_f64, cos_f64, exp_f64, sin_f64, sqrt_f64, tan_f64, trunc_i32_f64};
use ow_core::rand::{CrtStream, GameRng, frand_f32};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet, NotYet, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_items::ItemError;
use ow_items::stats::{instance_stat, instantiate_stats};
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::{ClassId, ObjRef, PropAddr, PropId};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;
use ow_world::pools::{Counters, after_counted_writes};
use ow_world::world::{BalanceState, World};

use crate::frame::rotator_axes;
use crate::loadout::WeaponFamily;
use crate::movement::collide::{CollisionWorld, Shape};
use crate::movement::geom::{V3, add, dot, is_finite, normalize, scale, sub};
use crate::projectiles::sweep_segment_world_and_pawns;
use crate::weapon_firing_data::{
    DEFAULT_DAHL_ADS_BURST_COUNT, DEFAULT_DAHL_SMG_ADS_BURST_COUNT, DamageElement,
    MALIWAN_ELEMENTAL_PROC_BONUS_SCALE, MALIWAN_ELEMENTAL_SPLASH_BONUS_SCALE, SplashSpec, SpinUpSpec,
    StatusEffectSpec, TedioreThrowSpec, TorgueGyrojetDescriptor, WeaponFireKind, WeaponFiringProfile,
};

/// The record a `NotYet` of H4-WEAPON names.
pub const RECORD: &str = "docs/decisions/2026-11/2026-11-16-61-host-held-weapon-fire-in-the-play-mode-h4-weapon.md";

/// The records behind the H4-WEAPON2 extensions.
pub const RECORD_H4_WEAPON2: &str =
    "NATIVE_WEAPON_TRIGGER_AMMO.md; NATIVE_WEAPON_FIRING.md; NATIVE_GUN_SHOTS_AND_DIALOG_GROUP.md; lane H4-WEAPON2";

/// The ray's length when no weapon range is known, uu: a host stand-in for the impact marker, not a game value.
pub const PROBE_RANGE: f64 = 100_000.0;

/// Cooked class default `ReloadTime` (seconds) from `NATIVE_WEAPON_TRIGGER_AMMO.md` section 7 (UNVERIFIED in game).
pub const DEFAULT_RELOAD_TIME: f64 = 2.1;

/// Cooked class default `ReloadCompletePercent` from `NATIVE_WEAPON_TRIGGER_AMMO.md` section 7 (UNVERIFIED in game).
pub const DEFAULT_RELOAD_COMPLETE_PERCENT: f64 = 0.75;

/// Host stand-in top height fraction of a pawn cylinder/capsule treated as a head/crit zone (UNVERIFIED).
pub const DEFAULT_HEAD_ZONE_FRACTION: f64 = 0.22;

/// Host work-budget cap on pellets traced per shot (matches `ow_combat::hit::shot::MAX_PELLETS_PER_SHOT`).
pub const MAX_HOST_PELLETS: usize = 256;

/// The player's equipped weapon: not available yet when no world inventory holds one (module documentation).
pub fn equipped_weapon() -> NotYet {
    NotYet::layer_absent(
        "the player's equipped weapon (no save format, decision D9; no starting loadout ported)",
        "ow-save, and the play mode's player inventory",
        RECORD,
    )
}

/// What a shot's damage does to what it hits when no world pawn target is dispatched.
pub fn target_damage() -> NotYet {
    NotYet::layer_absent(
        "the damage a shot deals to what it hits (the hit chain and damage pipeline run on a world's pawns)",
        "ow-world pawns in the play mode",
        RECORD,
    )
}

/// A weapon named by a file, its reader and its definition data: `ow_items::data`'s since lane FIX-FIRE-TO-HIT
/// (decision 2026-11-19-06), which `ow-package --combat-run`'s `weapon:<file>` step shares; the names are kept.
pub use ow_items::data::{WeaponSpec, parse_weapon_spec as parse_spec, weapon_definition_data as definition_data};

/// The class whose change notifications [`evaluate`] records and whose instances [`resolve_equipped_weapon`] accepts.
pub const WEAPON_CLASS: &str = "WillowGame.WillowWeapon";

/// The base pawn class [`resolve_equipped_weapon`] and [`collect_world_pawn_targets`] check.
pub const PAWN_CLASS: &str = "Engine.Pawn";

/// The weapon's numbers the play mode uses.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponStats {
    /// `WeaponDamage` / `InstantHitDamage`, per projectile.
    pub damage: f64,
    /// `WeaponFireInterval` / `FireInterval`, seconds.
    pub fire_interval: f64,
    /// `WeaponProjectilesPerShot` / `ProjectilesPerShot`, when it resolves.
    pub projectiles: Option<f64>,
    /// The `WeaponRange` property, uu, when the instance has one.
    pub range: Option<f64>,
    /// The weapon properties whose change notification the evaluation raised and nothing applied, by name in the order
    /// first raised (module documentation, "In which world").
    pub notifications_not_applied: Vec<String>,
    /// `AutomaticBurstCount`: 0 = full automatic while trigger held, 1 = semi-automatic (one shot per press),
    /// > 1 = N-round burst per press (`ow_combat::firing::Burst`, NATIVE_WEAPON_FIRING.md section 1.5).
    pub automatic_burst_count: i32,
    /// `BurstInterval`, seconds between bursts when `automatic_burst_count > 1` (0 = use fire interval).
    pub burst_interval: f64,
    /// `Spread`, full cone diameter in degrees (`ow_combat::firing::spread_offset`, 0 = no spread).
    pub spread_degrees: f64,
    /// `ClipSize`, magazine capacity (`None` = no magazine/reload tracking, keeping legacy callers unchanged).
    pub clip_size: Option<i32>,
    /// `ShotCost`, rounds consumed per trigger pull (default 1; `<= 0` = free shots).
    pub shot_cost: i32,
    /// `ReloadTime`, seconds (`None` falls back to [`DEFAULT_RELOAD_TIME`] only when `clip_size` is `Some`).
    pub reload_time: Option<f64>,
    /// `ReloadCompletePercent`, fraction of `ReloadTime` at which the magazine refills (default 0.75).
    pub reload_complete_percent: f64,
    /// Initial `ReloadCnt` in the magazine when resolved (`None` starts full at `clip_size`).
    pub initial_clip: Option<i32>,
    /// Initial total ammo available including the magazine (`None` = unlimited reserve).
    pub initial_total_ammo: Option<i32>,
    /// Backing `WillowWeapon` heap object when resolved from an `ow_world::World`.
    pub weapon_object: Option<ObjRef>,
    /// Generic, part-driven firing profile (fire kind, speed, AirFriction, pattern, spin-up, splash, status, quirks).
    pub firing_profile: WeaponFiringProfile,
}

impl WeaponStats {
    /// Constructs a legacy-compatible `WeaponStats` with automatic firing (`automatic_burst_count = 0`), zero spread,
    /// no magazine/reload gating (`clip_size = None`), and a default hitscan [`WeaponFiringProfile`].
    pub fn new(damage: f64, fire_interval: f64, projectiles: Option<f64>, range: Option<f64>) -> WeaponStats {
        WeaponStats {
            damage,
            fire_interval,
            projectiles,
            range,
            notifications_not_applied: Vec::new(),
            automatic_burst_count: 0,
            burst_interval: 0.0,
            spread_degrees: 0.0,
            clip_size: None,
            shot_cost: 1,
            reload_time: None,
            reload_complete_percent: DEFAULT_RELOAD_COMPLETE_PERCENT,
            initial_clip: None,
            initial_total_ammo: None,
            weapon_object: None,
            firing_profile: WeaponFiringProfile::default_hitscan(),
        }
    }

    /// The text the weapon line gives for [`WeaponStats::notifications_not_applied`].
    pub fn notifications_text(&self) -> String {
        if self.notifications_not_applied.is_empty() {
            "no change notification raised".to_string()
        } else {
            format!(
                "notifications not applied (NotYet, NATIVE_ATTRIBUTES section 4): {}",
                self.notifications_not_applied.join(", ")
            )
        }
    }

    /// Number of listed projectiles fired per trigger pull, clamped to `1..=MAX_HOST_PELLETS`.
    pub fn listed_pellet_count(&self) -> usize {
        self.projectiles
            .map_or(1, |p| {
                if p.is_finite() {
                    usize::try_from(trunc_i32_f64(p).max(1)).unwrap_or(1)
                } else {
                    1
                }
            })
            .min(MAX_HOST_PELLETS)
    }
}

/// Adds `prop` to `seen` unless it is there: the recorder of [`evaluate`]'s notification override.
pub fn record_notification(seen: &RefCell<Vec<PropId>>, prop: PropId) {
    let mut seen = seen.borrow_mut();
    if !seen.contains(&prop) {
        seen.push(prop);
    }
}

/// The balance state an offline evaluation runs in: the weapon's level as game stage and experience level, the
/// rest the defaults `ow-package --item-stats` uses.
fn snapshot(level: i32) -> Result<BalanceSnapshot, ItemError> {
    Ok(BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::new(0)?,
        PlayerCount::SINGLE,
        ExpLevel::new(level.clamp(1, 80)),
        GameStage(level),
        AwesomeLevel::new(0),
        LevelCapUpgrades::ALL,
    )?)
}

/// Reads an optional scalar finite float/float-attribute property on `object` (returns `None` if undeclared, non-scalar,
/// wrong kind, or non-finite). Used by [`evaluate`] where optional weapon properties may be absent on minimal classes.
fn read_optional_finite_float_lenient(space: &ObjectSpace, object: ObjRef, name: &str) -> Option<f64> {
    let class = space.heap.get(object).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Float | PropKind::FloatAttribute) {
        return None;
    }
    match space.read(object, PropAddr::scalar(p)).ok()? {
        Value::Float(v) if v.is_finite() => Some(f64::from(*v)),
        _ => None,
    }
}

/// Reads an optional scalar int/int-attribute property on `object` (returns `None` if undeclared, non-scalar, or wrong
/// kind).
fn read_optional_int_lenient(space: &ObjectSpace, object: ObjRef, name: &str) -> Option<i32> {
    let class = space.heap.get(object).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Int | PropKind::IntAttribute) {
        return None;
    }
    match space.read(object, PropAddr::scalar(p)).ok()? {
        Value::Int(i) => Some(*i),
        _ => None,
    }
}

/// Reads an optional scalar bool property on `object`.
fn read_optional_bool_lenient(space: &ObjectSpace, object: ObjRef, name: &str) -> Option<bool> {
    let class = space.heap.get(object).ok()?.class;
    let p = space.prop(class, name)?;
    let decl = space.classes.decl(p)?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Bool) {
        return None;
    }
    match space.read(object, PropAddr::scalar(p)).ok()? {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

/// Reusable offline weapon stat evaluator sharing a single `DefStore`, `Vm`, and `ow_world::World` across multiple
/// [`WeaponSpec`] evaluations (eliminates repeated package-index scans when rolling a multi-slot starter loadout).
pub struct WeaponEvaluator {
    sys: Rc<AttributeSystem>,
    world: World,
    notified: Rc<RefCell<Vec<PropId>>>,
}

impl WeaponEvaluator {
    /// Opens one `DefStore`, `Vm`, and `World` for evaluating weapons against `cooked`.
    pub fn open(cooked: &Path) -> Result<Self, ItemError> {
        let defs = DefStore::open(cooked.to_path_buf(), IdentityPolicy::FirstInScanOrder, ParityMode::Off)?;
        let sys = Rc::new(AttributeSystem::standard()?);
        let world_error = |e: String| ItemError::BadData(format!("the world for the weapon: {e}"));
        let mut vm = Vm::new(ObjectSpace::new(), defs, Rc::clone(&sys), ParityMode::Off);
        ow_vm::natives_core::register(&mut vm).map_err(|e| world_error(e.to_string()))?;
        // The weapon's change notifications: recorded, not applied (module documentation).
        let notified: Rc<RefCell<Vec<PropId>>> = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&notified);
        vm.register_attribute_notify(
            WEAPON_CLASS,
            Rc::new(move |_vm, _owner, prop, _forms| {
                record_notification(&sink, prop);
                Ok(())
            }),
        )
        .map_err(|e| world_error(e.to_string()))?;
        let world =
            World::new(vm, BalanceState::new(snapshot(1)?), &[]).map_err(|e| world_error(e.to_string()))?;
        Ok(Self { sys, world, notified })
    }

    /// Evaluates `spec` using the shared `DefStore` and `World`.
    pub fn evaluate(&mut self, spec: &WeaponSpec) -> Result<WeaponStats, ItemError> {
        let data = definition_data(spec)?;
        *self.world.balance().borrow_mut() = BalanceState::new(snapshot(spec.level)?);
        self.world.vm.global_slots = Default::default();
        self.notified.borrow_mut().clear();
        let (object, damage, interval, projectiles) = {
            let mut cx = EvalCx::new(&mut self.world.vm);
            let instance = instantiate_stats(&data, spec.level, &self.sys, &mut cx, &DetMap::new())?;
            let o = instance.object;
            (
                o,
                instance_stat(o, "WeaponDamage", &self.sys, &mut cx)?,
                instance_stat(o, "WeaponFireInterval", &self.sys, &mut cx)?,
                instance_stat(o, "WeaponProjectilesPerShot", &self.sys, &mut cx)?,
            )
        };
        let unresolved = |what: &'static str| {
            ItemError::from(NotYet::not_read(format!("the weapon's {what} (its attribute did not resolve)"), RECORD))
        };
        let damage = damage.filter(|d| d.is_finite()).ok_or_else(|| unresolved("WeaponDamage"))?;
        let interval =
            interval.filter(|i| i.is_finite() && *i > 0.0).ok_or_else(|| unresolved("WeaponFireInterval"))?;
        let space = self.world.vm.parts().space;
        let range = read_optional_finite_float_lenient(space, object, "WeaponRange").filter(|r| *r > 0.0);
        let disable_spread = read_optional_bool_lenient(space, object, "bDisableWeaponSpread").unwrap_or(false);
        let spread_degrees = if disable_spread {
            0.0
        } else {
            read_optional_finite_float_lenient(space, object, "Spread").filter(|s| *s >= 0.0).unwrap_or(0.0)
        };
        let automatic_burst_count = read_optional_int_lenient(space, object, "AutomaticBurstCount")
            .filter(|c| *c >= 0)
            .unwrap_or(0);
        let burst_interval = read_optional_finite_float_lenient(space, object, "BurstInterval")
            .filter(|b| *b >= 0.0)
            .unwrap_or(0.0);
        let clip_size = read_optional_int_lenient(space, object, "ClipSize").filter(|c| *c > 0);
        let shot_cost = read_optional_int_lenient(space, object, "ShotCost").unwrap_or(1);
        let reload_time = read_optional_finite_float_lenient(space, object, "ReloadTime").filter(|t| *t > 0.0);
        let reload_complete_percent = read_optional_finite_float_lenient(space, object, "ReloadCompletePercent")
            .filter(|p| *p > 0.0 && *p <= 1.0)
            .unwrap_or(DEFAULT_RELOAD_COMPLETE_PERCENT);
        let notifications_not_applied = self
            .notified
            .borrow()
            .iter()
            .map(|p| {
                space
                    .classes
                    .decl(*p)
                    .map_or_else(|| format!("{p:?}"), |d| space.names.text(d.name).into_owned())
            })
            .collect();
        Ok(WeaponStats {
            damage,
            fire_interval: interval,
            projectiles,
            range,
            notifications_not_applied,
            automatic_burst_count,
            burst_interval,
            spread_degrees,
            clip_size,
            shot_cost,
            reload_time,
            reload_complete_percent,
            initial_clip: clip_size,
            initial_total_ammo: None,
            weapon_object: None,
            firing_profile: WeaponFiringProfile::default_hitscan(),
        })
    }
}

/// Evaluates `spec` against the install at `cooked` (module documentation).
pub fn evaluate(cooked: &Path, spec: &WeaponSpec) -> Result<WeaponStats, ItemError> {
    WeaponEvaluator::open(cooked)?.evaluate(spec)
}

// ---------------------------------------------------------------------------------------------------------------
// World-inventory equipped weapon resolution (lane H4-WEAPON2, read-only & load-free)
// ---------------------------------------------------------------------------------------------------------------

/// Where [`resolve_equipped_weapon`] found the player pawn's active `WillowWeapon`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquippedWeaponSource {
    /// `Pawn.Weapon` scalar object reference.
    PawnWeapon,
    /// First readied `WillowWeapon` walked from `Pawn.InvManager.InventoryChain`.
    InventoryChainReadied,
}

/// Active `WillowWeapon` resolved from an [`ow_world::World`] player pawn's inventory.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct EquippedWeapon {
    pub weapon: ObjRef,
    pub stats: WeaponStats,
    pub source: EquippedWeaponSource,
}

fn bad_weapon(what: &str, message: impl Into<String>) -> VmError {
    VmError::Script { function: what.to_string(), message: message.into() }
}

/// Strictly read-only, load-free residency check matching `ow-combat` / `ow-world` Off contracts.
fn check_resident_read_only(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let space = &vm.space;
    let obj = space.heap.get(o).map_err(|e| bad_weapon(what, format!("object is not live ({e})")))?;
    if vm.defs.is_unloaded(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} is an unloaded handle (a load is a write)", ow_attr::eval::class_path(space, o)),
            RECORD_H4_WEAPON2,
        )
        .into());
    }
    if vm.defs.is_failed(space, o) {
        return Err(NotYet::not_read(
            format!("{what}: {} failed to load", ow_attr::eval::class_path(space, o)),
            RECORD_H4_WEAPON2,
        )
        .into());
    }
    let short = !matches!(obj.origin, Origin::Runtime)
        && space.classes.get_layout(obj.class).is_none_or(|l| !l.is_defined() || obj.slots.len() < l.slot_count() as usize);
    if short {
        return Err(NotYet::not_read(
            format!("{what}: {} is a stand-in with no properties", ow_attr::eval::class_path(space, o)),
            RECORD_H4_WEAPON2,
        )
        .into());
    }
    Ok(())
}

/// Strictly validates a scalar (`array_dim == 1`) property declaration, decode-skip taint (in Off), and value type.
fn read_strict_scalar_opt<'a>(
    vm: &'a Vm,
    o: ObjRef,
    name: &str,
    what: &str,
    want: &str,
    kind_ok: fn(&PropKind) -> bool,
) -> Result<Option<&'a Value>, VmError> {
    let space = &vm.space;
    let class = space.heap.get(o)?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let cls_path = ow_attr::eval::class_path(space, o);
    match space.classes.decl(p) {
        Some(d) if d.array_dim == 1 && kind_ok(&d.kind) => {}
        Some(d) if d.array_dim != 1 => {
            return Err(bad_weapon(
                what,
                format!("{cls_path}.{name} is a static array of {} (expected scalar)", d.array_dim),
            ));
        }
        _ => {
            return Err(bad_weapon(what, format!("{cls_path}.{name} is not declared as {want}")));
        }
    }
    if vm.parity == ParityMode::Off && vm.defs.is_skipped_or_inherited(space, o, p) {
        return Err(NotYet::not_read(format!("{what}: {cls_path}.{name} was skipped when decoded"), RECORD_H4_WEAPON2).into());
    }
    Ok(Some(space.read(o, PropAddr::scalar(p))?))
}

fn read_strict_object_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<ObjRef>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "an object", |k| matches!(k, PropKind::Object { .. }))? {
        Some(Value::Object(v)) => Ok(*v),
        Some(other) => Err(bad_weapon(what, format!("{name} holds {}, not an object", other.kind_name()))),
        None => Ok(None),
    }
}

fn read_strict_bool_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<bool>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "a bool", |k| matches!(k, PropKind::Bool))? {
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(other) => Err(bad_weapon(what, format!("{name} holds {}, not a bool", other.kind_name()))),
        None => Ok(None),
    }
}

fn read_strict_int_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<i32>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "an int", |k| matches!(k, PropKind::Int | PropKind::IntAttribute))? {
        Some(Value::Int(i)) => Ok(Some(*i)),
        Some(other) => Err(bad_weapon(what, format!("{name} holds {}, not an int", other.kind_name()))),
        None => Ok(None),
    }
}

fn read_strict_float_opt(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<Option<f64>, VmError> {
    match read_strict_scalar_opt(vm, o, name, what, "a float", |k| matches!(k, PropKind::Float | PropKind::FloatAttribute))? {
        Some(Value::Float(f)) if f.is_finite() => Ok(Some(f64::from(*f))),
        Some(Value::Float(_)) => Err(bad_weapon(what, format!("{name} is not finite"))),
        Some(other) => Err(bad_weapon(what, format!("{name} holds {}, not a float", other.kind_name()))),
        None => Ok(None),
    }
}

fn struct_scalar_field<'a>(
    space: &'a ObjectSpace,
    v: &'a Value,
    name: &str,
    what: &str,
    want: &str,
    kind_ok: fn(&PropKind) -> bool,
) -> Result<Option<&'a Value>, VmError> {
    let s = v.as_struct().ok_or_else(|| bad_weapon(what, format!("expected a struct, found {}", v.kind_name())))?;
    let layout = space.classes.struct_layout(s.ty).ok_or_else(|| bad_weapon(what, "struct has no layout"))?;
    let Some(id) = space.names.find(name) else {
        return Ok(None);
    };
    let Some((idx, decl)) = layout.field(id) else {
        return Ok(None);
    };
    if decl.array_dim != 1 {
        return Err(bad_weapon(
            what,
            format!("struct.{name} is a static array of {} (expected scalar)", decl.array_dim),
        ));
    }
    if !kind_ok(&decl.kind) {
        return Err(bad_weapon(what, format!("struct.{name} is not declared as {want}")));
    }
    let idx = usize::try_from(idx).map_err(|_| bad_weapon(what, format!("struct.{name} index out of range")))?;
    Ok(s.fields.get(idx))
}

/// Checks `o`'s class derives from `base_path` without triggering any class load.
fn is_subclass_read_only(vm: &Vm, o: ObjRef, base_path: &str, what: &str) -> Result<bool, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let Some(base) = vm.space.classes.by_path(base_path) else {
        return Err(NotYet::not_read(
            format!("{what}: {base_path} is not loaded (a load is a write)"),
            RECORD_H4_WEAPON2,
        )
        .into());
    };
    Ok(vm.space.classes.is_child_of(class, base))
}

/// Reads total ammo available to `weapon` following `NATIVE_WEAPON_TRIGGER_AMMO.md` section 2 /
/// `ow_inventory::link6::ammo_count` (read-only and load-free). Returns `Ok(None)` when `InvManager.bInfiniteAmmo`
/// is true or when neither an `AmmoPool` nor `StoredAmmo` is declared on `weapon`.
fn read_weapon_total_ammo_opt(vm: &Vm, weapon: ObjRef, inv_manager: Option<ObjRef>, what: &str) -> Result<Option<i32>, VmError> {
    let mgr = match read_strict_object_opt(vm, weapon, "InvManager", what)? {
        Some(m) => Some(m),
        None => inv_manager,
    };
    if let Some(m) = mgr {
        check_resident_read_only(vm, m, what)?;
        if read_strict_bool_opt(vm, m, "bInfiniteAmmo", what)?.unwrap_or(false) {
            return Ok(None);
        }
    }
    if let Some(pool_ref_val) =
        read_strict_scalar_opt(vm, weapon, "AmmoPool", what, "a struct", |k| matches!(k, PropKind::Struct(_)))?
    {
        let r = ow_world::pools::read_ref(&vm.space, pool_ref_val)?;
        if let Some(pool_mgr) = r.manager {
            check_resident_read_only(vm, pool_mgr, what)?;
        }
        if let (_, Some(pool)) = ow_world::pools::resolve(&vm.space, r)? {
            check_resident_read_only(vm, pool, what)?;
            if let Some(cur) = read_strict_float_opt(vm, pool, "CurrentValue", what)? {
                return Ok(Some(trunc_i32_f64(cur).max(0)));
            }
        }
    }
    if let Some(stored) = read_strict_int_opt(vm, weapon, "StoredAmmo", what)? {
        return Ok(Some(stored.max(0)));
    }
    Ok(None)
}

/// Resolves a player pawn's active `WillowWeapon` and its stats from `world` (strictly read-only and load-free).
///
/// - Under `ParityMode::Reference`: returns `Err(VmError::NotYet(equipped_weapon()))` so Reference behaviour stays
///   identical to H4-WEAPON (rule R3).
/// - Under `ParityMode::Off`: checks `pawn` is a live resident `Engine.Pawn`, then looks for an active
///   `WillowGame.WillowWeapon` in `Pawn.Weapon`, falling back to the first readied `WillowWeapon` (`bReadied == true`)
///   in `Pawn.InvManager.InventoryChain`. Returns `Err(VmError::NotYet(equipped_weapon()))` when no active/readied
///   weapon exists. Every field is strictly validated (`array_dim == 1`, exact `PropKind`, finite floats, not skipped).
///
/// UNVERIFIED in the running game.
pub fn resolve_equipped_weapon(world: &World, pawn: ObjRef) -> Result<EquippedWeapon, VmError> {
    const WHAT: &str = "resolve_equipped_weapon";
    let vm = &world.vm;
    if vm.parity == ParityMode::Reference {
        return Err(VmError::NotYet(equipped_weapon()));
    }
    // Check class family before residency (strict receiver validation).
    let pawn_obj = vm.space.heap.get(pawn)?;
    if pawn_obj.destroyed {
        return Err(bad_weapon(WHAT, "player pawn is destroyed"));
    }
    if !is_subclass_read_only(vm, pawn, PAWN_CLASS, WHAT)? {
        return Err(bad_weapon(
            WHAT,
            format!("{} is not a {PAWN_CLASS}", ow_attr::eval::class_path(&vm.space, pawn)),
        ));
    }
    check_resident_read_only(vm, pawn, WHAT)?;

    let pawn_inv_mgr = read_strict_object_opt(vm, pawn, "InvManager", WHAT)?;
    let direct = read_strict_object_opt(vm, pawn, "Weapon", WHAT)?;

    let (weapon, source) = if let Some(w) = direct {
        if vm.space.heap.get(w)?.destroyed {
            return Err(bad_weapon(WHAT, "Pawn.Weapon is destroyed"));
        }
        if !is_subclass_read_only(vm, w, WEAPON_CLASS, WHAT)? {
            return Err(bad_weapon(
                WHAT,
                format!("Pawn.Weapon ({}) is not a {WEAPON_CLASS}", ow_attr::eval::class_path(&vm.space, w)),
            ));
        }
        check_resident_read_only(vm, w, WHAT)?;
        (w, EquippedWeaponSource::PawnWeapon)
    } else if let Some(mgr) = pawn_inv_mgr {
        check_resident_read_only(vm, mgr, WHAT)?;
        let mut cursor = read_strict_object_opt(vm, mgr, "InventoryChain", WHAT)?;
        let mut seen: DetSet<ObjRef> = DetSet::new();
        let mut found: Option<ObjRef> = None;
        while let Some(entry) = cursor {
            if !seen.insert(entry) {
                return Err(bad_weapon(WHAT, "InvManager.InventoryChain contains a cycle"));
            }
            if seen.len() > ow_inventory::manager::MAX_CHAIN {
                return Err(bad_weapon(
                    WHAT,
                    format!("InvManager.InventoryChain exceeds {} entries", ow_inventory::manager::MAX_CHAIN),
                ));
            }
            check_resident_read_only(vm, entry, WHAT)?;
            let is_weap = is_subclass_read_only(vm, entry, WEAPON_CLASS, WHAT)?;
            if is_weap && read_strict_bool_opt(vm, entry, "bReadied", WHAT)?.unwrap_or(false) {
                found = Some(entry);
                break;
            }
            cursor = read_strict_object_opt(vm, entry, "Inventory", WHAT)?;
        }
        match found {
            Some(w) => (w, EquippedWeaponSource::InventoryChainReadied),
            None => return Err(VmError::NotYet(equipped_weapon())),
        }
    } else {
        return Err(VmError::NotYet(equipped_weapon()));
    };

    let damage = read_strict_float_opt(vm, weapon, "InstantHitDamage", WHAT)?
        .ok_or_else(|| NotYet::not_read("the equipped weapon declares no InstantHitDamage", RECORD_H4_WEAPON2))?;
    if damage < 0.0 {
        return Err(bad_weapon(WHAT, format!("InstantHitDamage is negative ({damage})")));
    }
    let fire_interval = read_strict_float_opt(vm, weapon, "FireInterval", WHAT)?
        .ok_or_else(|| NotYet::not_read("the equipped weapon declares no FireInterval", RECORD_H4_WEAPON2))?;
    if fire_interval <= 0.0 {
        return Err(bad_weapon(WHAT, format!("FireInterval must be > 0, got {fire_interval}")));
    }
    let projectiles = match read_strict_int_opt(vm, weapon, "ProjectilesPerShot", WHAT)? {
        Some(n) if n > 0 => Some(f64::from(n)),
        Some(n) => return Err(bad_weapon(WHAT, format!("ProjectilesPerShot must be > 0, got {n}"))),
        None => None,
    };
    let range = match read_strict_float_opt(vm, weapon, "WeaponRange", WHAT)? {
        Some(r) if r > 0.0 => Some(r),
        Some(r) if r == 0.0 => None,
        Some(r) => return Err(bad_weapon(WHAT, format!("WeaponRange is negative ({r})"))),
        None => None,
    };
    let disable_spread = read_strict_bool_opt(vm, weapon, "bDisableWeaponSpread", WHAT)?.unwrap_or(false);
    let spread_degrees = if disable_spread {
        0.0
    } else {
        match read_strict_float_opt(vm, weapon, "Spread", WHAT)? {
            Some(s) if s >= 0.0 => s,
            Some(s) => return Err(bad_weapon(WHAT, format!("Spread is negative ({s})"))),
            None => 0.0,
        }
    };
    let automatic_burst_count = match read_strict_int_opt(vm, weapon, "AutomaticBurstCount", WHAT)? {
        Some(c) if c >= 0 => c,
        Some(c) => return Err(bad_weapon(WHAT, format!("AutomaticBurstCount is negative ({c})"))),
        None => 0,
    };
    let burst_interval = match read_strict_float_opt(vm, weapon, "BurstInterval", WHAT)? {
        Some(b) if b >= 0.0 => b,
        Some(b) => return Err(bad_weapon(WHAT, format!("BurstInterval is negative ({b})"))),
        None => 0.0,
    };
    let clip_size = match read_strict_int_opt(vm, weapon, "ClipSize", WHAT)? {
        Some(c) if c > 0 => Some(c),
        Some(c) if c == 0 => None,
        Some(c) => return Err(bad_weapon(WHAT, format!("ClipSize is negative ({c})"))),
        None => None,
    };
    let shot_cost = read_strict_int_opt(vm, weapon, "ShotCost", WHAT)?.unwrap_or(1);
    let reload_time = match read_strict_float_opt(vm, weapon, "ReloadTime", WHAT)? {
        Some(t) if t > 0.0 => Some(t),
        Some(t) if t == 0.0 => None,
        Some(t) => return Err(bad_weapon(WHAT, format!("ReloadTime is negative ({t})"))),
        None => None,
    };
    let initial_clip = match read_strict_int_opt(vm, weapon, "ReloadCnt", WHAT)? {
        Some(c) if c >= 0 => Some(c),
        Some(c) => return Err(bad_weapon(WHAT, format!("ReloadCnt is negative ({c})"))),
        None => clip_size,
    };
    let initial_total_ammo = read_weapon_total_ammo_opt(vm, weapon, pawn_inv_mgr, WHAT)?;

    // Optional ReloadCompletePercent from DefinitionData.WeaponTypeDefinition.
    let mut reload_complete_percent = DEFAULT_RELOAD_COMPLETE_PERCENT;
    if let Some(def_data) =
        read_strict_scalar_opt(vm, weapon, "DefinitionData", WHAT, "a struct", |k| matches!(k, PropKind::Struct(_)))?
        && let Some(Value::Object(Some(wtype))) = struct_scalar_field(
            &vm.space,
            def_data,
            "WeaponTypeDefinition",
            WHAT,
            "an object",
            |k| matches!(k, PropKind::Object { .. }),
        )?
    {
        check_resident_read_only(vm, *wtype, WHAT)?;
        if let Some(pct) = read_strict_float_opt(vm, *wtype, "ReloadCompletePercent", WHAT)? {
            if !(0.0..=1.0).contains(&pct) {
                return Err(bad_weapon(WHAT, format!("ReloadCompletePercent {pct} is outside 0..=1")));
            }
            reload_complete_percent = pct;
        }
    }

    Ok(EquippedWeapon {
        weapon,
        source,
        stats: WeaponStats {
            damage,
            fire_interval,
            projectiles,
            range,
            notifications_not_applied: Vec::new(),
            automatic_burst_count,
            burst_interval,
            spread_degrees,
            clip_size,
            shot_cost,
            reload_time,
            reload_complete_percent,
            initial_clip,
            initial_total_ammo,
            weapon_object: Some(weapon),
            firing_profile: WeaponFiringProfile::default_hitscan(),
        },
    })
}

/// Resolves the held weapon with `--weapon FILE` override precedence over world-inventory lookup:
/// 1. `file_override` (`Some(spec)`) -> [`evaluate(cooked, spec)`];
/// 2. `world` (`Some((world, pawn))`) -> [`resolve_equipped_weapon(world, pawn)`];
/// 3. neither -> `Err(ItemError::from(equipped_weapon()))` (`NotYet`, rule R3).
pub fn resolve_weapon_with_override(
    cooked: &Path,
    file_override: Option<&WeaponSpec>,
    world: Option<(&World, ObjRef)>,
) -> Result<WeaponStats, ItemError> {
    if let Some(spec) = file_override {
        return evaluate(cooked, spec);
    }
    match world {
        Some((w, pawn)) => match resolve_equipped_weapon(w, pawn) {
            Ok(eq) => Ok(eq.stats),
            Err(VmError::NotYet(ny)) => Err(ItemError::NotYet(ny)),
            Err(e) => Err(ItemError::BadData(e.to_string())),
        },
        None => Err(ItemError::from(equipped_weapon())),
    }
}

/// Pure-memory weapon resolution with an optional pre-evaluated override (`--weapon` stats take precedence over world
/// inventory, keeping `NotYet` when neither yields a weapon).
pub fn resolve_or_override(
    override_stats: Option<WeaponStats>,
    world: Option<(&World, ObjRef)>,
) -> Result<WeaponStats, VmError> {
    if let Some(stats) = override_stats {
        return Ok(stats);
    }
    match world {
        Some((w, pawn)) => resolve_equipped_weapon(w, pawn).map(|eq| eq.stats),
        None => Err(VmError::NotYet(equipped_weapon())),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Rays, pawn bounds hit-testing and composed world+pawn trace (lane H4-WEAPON2)
// ---------------------------------------------------------------------------------------------------------------

/// Where a ray's length came from.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSource {
    /// The weapon's `WeaponRange`.
    Weapon,
    /// [`PROBE_RANGE`], the host stand-in.
    Probe,
}

/// What the ray hit in the H4 collision world.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotHit {
    pub point: V3,
    pub normal: V3,
    /// The brush's index in the collision world.
    pub brush: u32,
    pub distance: f64,
}

/// A targetable world pawn's collision bounds for weapon raycasting.
///
/// Host stand-in geometry (UNVERIFIED as the game's per-bone skeletal trace): vertical cylinder or capsule centred at
/// `location`, with an upper head/crit zone band (`head_zone_fraction` of total height from the top).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PawnTarget {
    pub pawn: ObjRef,
    pub location: V3,
    pub shape: Shape,
    /// Fraction of total height from the top treated as the head/crit zone (`0.0..=1.0`; host stand-in, UNVERIFIED).
    pub head_zone_fraction: f64,
    /// Optional bone name attached when the head/crit zone is struck (e.g. `"Head"`).
    pub head_bone: Option<String>,
}

impl PawnTarget {
    pub fn cylinder(pawn: ObjRef, location: V3, radius: f64, half_height: f64) -> PawnTarget {
        PawnTarget {
            pawn,
            location,
            shape: Shape::Cylinder { radius, half_height },
            head_zone_fraction: DEFAULT_HEAD_ZONE_FRACTION,
            head_bone: Some("Head".to_string()),
        }
    }

    pub fn capsule(pawn: ObjRef, location: V3, radius: f64, half_height: f64) -> PawnTarget {
        PawnTarget {
            pawn,
            location,
            shape: Shape::Capsule { radius, half_height },
            head_zone_fraction: DEFAULT_HEAD_ZONE_FRACTION,
            head_bone: Some("Head".to_string()),
        }
    }

    pub fn with_head_zone(mut self, fraction: f64, head_bone: Option<String>) -> PawnTarget {
        self.head_zone_fraction = fraction;
        self.head_bone = head_bone;
        self
    }
}

/// A ray impact on a world pawn.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PawnShotHit {
    pub pawn: ObjRef,
    pub point: V3,
    pub normal: V3,
    pub distance: f64,
    /// True when the impact point fell in the pawn's upper head/crit zone (host stand-in, UNVERIFIED).
    pub is_crit: bool,
    /// Optional bone name associated with a head/crit hit.
    pub bone_name: Option<String>,
}

/// What a pellet ray hit: either H4 world collision geometry or a world pawn.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum TraceTarget {
    World(ShotHit),
    Pawn(PawnShotHit),
}

impl TraceTarget {
    pub fn distance(&self) -> f64 {
        match self {
            TraceTarget::World(h) => h.distance,
            TraceTarget::Pawn(h) => h.distance,
        }
    }

    pub fn point(&self) -> V3 {
        match self {
            TraceTarget::World(h) => h.point,
            TraceTarget::Pawn(h) => h.point,
        }
    }
}

/// Ray `origin + dir * t` (`dir` unit, `t in [0, max_distance]`) against a sphere of radius `radius` at `center`.
fn ray_intersect_sphere(origin: V3, dir: V3, max_distance: f64, center: V3, radius: f64) -> Option<(f64, V3, V3)> {
    let o = sub(origin, center);
    let b = dot(o, dir);
    let c = dot(o, o) - radius * radius;
    if c <= 0.0 {
        // Ray starts inside the sphere.
        return Some((0.0, origin, scale(dir, -1.0)));
    }
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let t = -b - sqrt_f64(disc);
    if t < 0.0 || t > max_distance {
        return None;
    }
    let point = add(origin, scale(dir, t));
    let normal = normalize(sub(point, center)).unwrap_or_else(|| scale(dir, -1.0));
    Some((t, point, normal))
}

/// Ray `origin + dir * t` (`dir` unit, `t in [0, max_distance]`) against a vertical cylinder of `radius` and
/// `half_height` centred at `center`.
fn ray_intersect_cylinder(origin: V3, dir: V3, max_distance: f64, center: V3, radius: f64, half_height: f64) -> Option<(f64, V3, V3)> {
    let o = sub(origin, center);
    let a = dir[0] * dir[0] + dir[1] * dir[1];
    let b = 2.0 * (o[0] * dir[0] + o[1] * dir[1]);
    let c = o[0] * o[0] + o[1] * o[1] - radius * radius;

    let (t_r0, t_r1) = if a <= 1e-18 {
        if c > 0.0 {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let disc = b * b - 4.0 * a * c;
        if disc < 0.0 {
            return None;
        }
        let s = sqrt_f64(disc);
        ((-b - s) / (2.0 * a), (-b + s) / (2.0 * a))
    };

    let (t_z0, t_z1) = if dir[2].abs() <= 1e-18 {
        if o[2] < -half_height || o[2] > half_height {
            return None;
        }
        (f64::NEG_INFINITY, f64::INFINITY)
    } else {
        let ta = (-half_height - o[2]) / dir[2];
        let tb = (half_height - o[2]) / dir[2];
        if ta <= tb { (ta, tb) } else { (tb, ta) }
    };

    let t_enter = t_r0.max(t_z0);
    let t_exit = t_r1.min(t_z1);
    if t_enter > t_exit || t_exit < 0.0 || t_enter > max_distance {
        return None;
    }
    if t_enter <= 0.0 {
        return Some((0.0, origin, scale(dir, -1.0)));
    }
    let point = add(origin, scale(dir, t_enter));
    let normal = if t_z0 > t_r0 {
        [0.0, 0.0, if dir[2] > 0.0 { -1.0 } else { 1.0 }]
    } else {
        let lp = sub(point, center);
        normalize([lp[0], lp[1], 0.0]).unwrap_or_else(|| scale(dir, -1.0))
    };
    Some((t_enter, point, normal))
}

/// Exact ray intersection against a vertical `Shape::Cylinder` or `Shape::Capsule` centred at `center`.
/// Returns `Some((distance, point, outward_normal))` for the earliest hit in `[0.0, max_distance]`.
pub fn ray_intersect_shape(origin: V3, dir: V3, max_distance: f64, center: V3, shape: Shape) -> Option<(f64, V3, V3)> {
    if !(is_finite(origin) && is_finite(dir) && is_finite(center) && max_distance.is_finite() && max_distance > 0.0) {
        return None;
    }
    let dir = normalize(dir)?;
    match shape {
        Shape::Cylinder { radius, half_height } => {
            if !(radius.is_finite() && half_height.is_finite() && radius > 0.0 && half_height > 0.0) {
                return None;
            }
            ray_intersect_cylinder(origin, dir, max_distance, center, radius, half_height)
        }
        Shape::Capsule { radius, half_height } => {
            if !(radius.is_finite() && half_height.is_finite() && radius > 0.0 && half_height > 0.0) {
                return None;
            }
            let seg_h = (half_height - radius).max(0.0);
            if seg_h <= 0.0 {
                return ray_intersect_sphere(origin, dir, max_distance, center, radius);
            }
            let mut best: Option<(f64, V3, V3)> = None;
            let mut consider = |cand: Option<(f64, V3, V3)>| {
                if let Some(hit) = cand
                    && best.is_none_or(|b| hit.0 < b.0)
                {
                    best = Some(hit);
                }
            };
            consider(ray_intersect_cylinder(origin, dir, max_distance, center, radius, seg_h));
            consider(ray_intersect_sphere(
                origin,
                dir,
                max_distance,
                add(center, [0.0, 0.0, seg_h]),
                radius,
            ));
            consider(ray_intersect_sphere(
                origin,
                dir,
                max_distance,
                add(center, [0.0, 0.0, -seg_h]),
                radius,
            ));
            best
        }
        _ => None,
    }
}

/// Composed raycast against H4 `CollisionWorld` brushes and world [`PawnTarget`] bounds.
///
/// The nearest impact wins. On an exact distance tie between a wall and a pawn, the wall wins; on an exact tie between
/// two pawns, the earlier target in `targets` wins (deterministic).
pub fn trace_world_and_pawns(
    world: &CollisionWorld,
    targets: &[PawnTarget],
    origin: V3,
    direction: V3,
    range: f64,
) -> Option<TraceTarget> {
    if !(is_finite(origin) && is_finite(direction) && range.is_finite() && range > 0.0) {
        return None;
    }
    let dir = normalize(direction)?;
    let trace = world.trace(&RAY, origin, add(origin, scale(dir, range)));
    let (mut best_dist, mut best) = match trace.brush {
        Some(brush) => {
            let d = trace.fraction * range;
            (
                d,
                Some(TraceTarget::World(ShotHit { point: trace.end, normal: trace.normal, brush, distance: d })),
            )
        }
        None => (range, None),
    };
    for target in targets {
        if !is_finite(target.location) {
            continue;
        }
        if let Some((d, point, normal)) = ray_intersect_shape(origin, dir, best_dist, target.location, target.shape)
            && d < best_dist
        {
            let half_h = target.shape.half_height();
            let frac = if target.head_zone_fraction.is_finite() {
                target.head_zone_fraction.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let crit_z_min = target.location[2] + half_h - (2.0 * half_h) * frac;
            let is_crit = frac > 0.0 && point[2] >= crit_z_min - 1e-6;
            let bone_name = if is_crit { target.head_bone.clone() } else { None };
            best_dist = d;
            best = Some(TraceTarget::Pawn(PawnShotHit {
                pawn: target.pawn,
                point,
                normal,
                distance: d,
                is_crit,
                bone_name,
            }));
        }
    }
    best
}

/// Extracts targetable live, non-destroyed `Engine.Pawn` actors from `world` (strictly read-only and load-free).
///
/// Reads `Location` (`Vector`) and, when present on the pawn, `CylinderComponent`'s `CollisionRadius` and
/// `CollisionHeight` as `Shape::Cylinder`. Pawns without readable cylinder bounds use `fallback_shape` when supplied
/// by the caller, or are skipped when `fallback_shape` is `None` (no silently invented dimensions).
pub fn collect_world_pawn_targets(
    world: &World,
    exclude: Option<ObjRef>,
    fallback_shape: Option<Shape>,
) -> Result<Vec<PawnTarget>, VmError> {
    const WHAT: &str = "collect_world_pawn_targets";
    let vm = &world.vm;
    let Some(pawn_class) = vm.space.classes.by_path(PAWN_CLASS) else {
        return Ok(Vec::new());
    };
    let list = {
        let actors = ow_world::actors::actors_of(vm)?;
        let guard = actors.try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?;
        guard.list().to_vec()
    };
    let mut out = Vec::new();
    for o in list {
        if exclude == Some(o) {
            continue;
        }
        let obj = vm.space.heap.get(o)?;
        if obj.destroyed || !vm.space.classes.is_child_of(obj.class, pawn_class) {
            continue;
        }
        check_resident_read_only(vm, o, WHAT)?;
        let Some(loc_val) =
            read_strict_scalar_opt(vm, o, "Location", WHAT, "a struct", |k| matches!(k, PropKind::Struct(_)))?
        else {
            continue;
        };
        let mut loc = [0.0f64; 3];
        let mut loc_ok = true;
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            match struct_scalar_field(&vm.space, loc_val, axis, WHAT, "a float", |k| matches!(k, PropKind::Float))? {
                Some(Value::Float(f)) if f.is_finite() => loc[i] = f64::from(*f),
                _ => {
                    loc_ok = false;
                    break;
                }
            }
        }
        if !loc_ok {
            continue;
        }
        let mut shape = None;
        if let Some(cyl) = read_strict_object_opt(vm, o, "CylinderComponent", WHAT)? {
            check_resident_read_only(vm, cyl, WHAT)?;
            if let (Some(r), Some(h)) = (
                read_strict_float_opt(vm, cyl, "CollisionRadius", WHAT)?,
                read_strict_float_opt(vm, cyl, "CollisionHeight", WHAT)?,
            ) && r > 0.0
                && h > 0.0
            {
                shape = Some(Shape::Cylinder { radius: r, half_height: h });
            }
        }
        let Some(shape) = shape.or(fallback_shape) else {
            continue;
        };
        out.push(PawnTarget {
            pawn: o,
            location: loc,
            shape,
            head_zone_fraction: DEFAULT_HEAD_ZONE_FRACTION,
            head_bone: Some("Head".to_string()),
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------------------------
// Firing state, pellets, spread, ammo & reload (lane H4-WEAPON / H4-WEAPON2)
// ---------------------------------------------------------------------------------------------------------------

/// One shot (legacy H4-WEAPON return type, kept backwards-compatible for `play.rs`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    /// The simulation step it fired on (from 1).
    pub step: u64,
    pub origin: V3,
    pub direction: V3,
    pub range: f64,
    pub range_source: RangeSource,
    pub hit: Option<ShotHit>,
    /// The weapon's damage per projectile, or why there is none.
    pub damage: Result<f64, NotYet>,
    pub projectiles: Option<f64>,
}

/// Magazine and reserve ammo state of a held [`Gun`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmmoState {
    /// Magazine capacity (`ClipSize`).
    pub clip_size: i32,
    /// Rounds currently loaded in the magazine (`ReloadCnt`).
    pub in_clip: i32,
    /// Total ammo available including the magazine (`GetAmmoCount`; `None` = infinite reserve).
    pub total_ammo: Option<i32>,
    /// Rounds consumed per trigger pull (`ShotCost`).
    pub shot_cost: i32,
}

impl AmmoState {
    /// `HasActiveAmmo` (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 2): rounds in clip or free shots.
    pub fn has_active_ammo(&self) -> bool {
        self.in_clip > 0 || self.shot_cost <= 0
    }

    /// Rounds outside the magazine (`AmmoNotInClip`), or `None` when reserve is infinite.
    pub fn spare(&self) -> Option<i32> {
        self.total_ammo.map(|t| t.saturating_sub(self.in_clip).max(0))
    }

    /// `HasSpareAmmo`: spare rounds available outside the clip, free shots, or infinite reserve.
    pub fn has_spare_ammo(&self) -> bool {
        self.shot_cost <= 0 || self.spare().is_none_or(|s| s > 0)
    }

    /// `HasAmmo`: total ammo above zero, free shots, or infinite reserve.
    pub fn has_ammo(&self) -> bool {
        self.shot_cost <= 0 || self.total_ammo.is_none_or(|t| t > 0)
    }
}

/// Reload timer state (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 7, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReloadState {
    pub elapsed: f64,
    pub duration: f64,
    /// Elapsed time when `AmmoReloaded` refills the magazine (`duration * reload_complete_percent`, clamped to
    /// `(0, duration]`, with `<= 0` replaced by `duration`).
    pub refill_at: f64,
    /// True once `AmmoReloaded` has refilled the magazine during this reload.
    pub refilled: bool,
    /// True if started by [`Gun::begin_reload`] rather than auto-reload after an empty clip.
    pub manual: bool,
}

/// One pellet traced during a combat shot.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PelletShot {
    pub pellet_index: usize,
    pub direction: V3,
    pub spread_offset: Offset,
    pub target: Option<TraceTarget>,
}

/// One trigger pull traced across all pellets against H4 collision and world pawns.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CombatShot {
    pub step: u64,
    pub origin: V3,
    pub aim_direction: V3,
    pub range: f64,
    pub range_source: RangeSource,
    pub pellets: Vec<PelletShot>,
    /// Per-projectile damage, or why there is none.
    pub damage: Result<f64, NotYet>,
    /// Ammo deducted on this trigger pull (0 when magazine tracking is off or shots are free).
    pub ammo_spent: i32,
    /// Magazine state after this trigger pull, when magazine tracking is active.
    pub ammo_after: Option<AmmoState>,
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 26 Maya Ballistics Telemetry Helper (`Reaper` + `Chain Reaction`; ALL UNVERIFIED host wiring)
// ---------------------------------------------------------------------------------------------------------------

/// Compact Maya ballistic modifier flags attached to a fired [`CombatShot`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MayaBallisticShotFlags {
    pub phaselock_active: bool,
    pub reaper_active: bool,
    pub reaper_damage_mult: f64,
    pub chain_reaction_chance: f32,
    pub chain_reaction_triggered: bool,
    pub ricochet_hops_used: u8,
    pub max_ricochet_hops: u8,
}

impl Default for MayaBallisticShotFlags {
    fn default() -> Self {
        Self {
            phaselock_active: false,
            reaper_active: false,
            reaper_damage_mult: 1.0,
            chain_reaction_chance: 0.0,
            chain_reaction_triggered: false,
            ricochet_hops_used: 0,
            max_ricochet_hops: crate::skill_effects::CHAIN_REACTION_MAX_HOPS,
        }
    }
}

/// Combined weapon firing telemetry + Maya `Reaper` / `Chain Reaction` / elemental splash summary
/// (**UNVERIFIED** host helper).
#[derive(Debug, Clone, PartialEq)]
pub struct CombatShotMayaSummary {
    pub step: u64,
    pub base_pellet_damage: f64,
    pub effective_pellet_damage: f64,
    pub pellet_count: usize,
    pub hit_pawn_count: usize,
    pub crit_hit_count: usize,
    pub elemental_splash_damage: f64,
    pub flags: MayaBallisticShotFlags,
    pub ricochet_candidates_eligible: usize,
}

/// Builds sanitized [`MayaBallisticShotFlags`] from `Reaper` and `Chain Reaction` ranks (`0..=11`)
/// using the shared `skill_effects` curves (**UNVERIFIED**).
pub fn build_maya_ballistic_flags(
    reaper_rank: u8,
    target_hp_ratio: f32,
    chain_reaction_rank: u8,
    phaselock_active: bool,
    hops_used: u8,
    roll_u: f32,
) -> MayaBallisticShotFlags {
    let reaper = crate::skill_effects::ReaperDamageBonus::evaluate(reaper_rank, target_hp_ratio);
    let chain = crate::skill_effects::ChainReactionRoll::evaluate(
        chain_reaction_rank,
        phaselock_active,
        hops_used,
        roll_u,
    );
    MayaBallisticShotFlags {
        phaselock_active,
        reaper_active: reaper.active,
        reaper_damage_mult: f64::from(reaper.damage_multiplier),
        chain_reaction_chance: chain.ricochet_chance,
        chain_reaction_triggered: chain.triggered,
        ricochet_hops_used: hops_used,
        max_ricochet_hops: chain.max_hops,
    }
}

/// Combines existing [`CombatShot`] telemetry with [`MayaBallisticShotFlags`] (`Reaper` + `Chain Reaction`)
/// and optional elemental splash bounds without mutating weapon state (**UNVERIFIED**).
pub fn evaluate_combat_shot_with_maya_flags(
    shot: &CombatShot,
    flags: MayaBallisticShotFlags,
    elemental_splash: Option<SplashSpec>,
) -> CombatShotMayaSummary {
    let base_pellet_damage = match &shot.damage {
        Ok(d) if d.is_finite() && *d > 0.0 => *d,
        _ => 0.0,
    };
    let clean_mult = if flags.reaper_active
        && flags.reaper_damage_mult.is_finite()
        && flags.reaper_damage_mult >= 1.0
    {
        flags.reaper_damage_mult.min(10.0)
    } else {
        1.0
    };
    let effective_raw = base_pellet_damage * clean_mult;
    let effective_pellet_damage = if effective_raw.is_finite() && effective_raw >= 0.0 {
        effective_raw
    } else {
        0.0
    };

    let mut hit_pawn_count = 0usize;
    let mut crit_hit_count = 0usize;
    for pellet in &shot.pellets {
        if let Some(TraceTarget::Pawn(ph)) = &pellet.target {
            hit_pawn_count += 1;
            if ph.is_crit {
                crit_hit_count += 1;
            }
        }
    }

    let elemental_splash_damage = match elemental_splash.and_then(SplashSpec::sanitized) {
        Some(spec) if spec.element.has_status_effect() => {
            crate::projectiles::clamp_elemental_splash_damage(
                effective_pellet_damage,
                spec.radius,
                0.0,
                spec.damage_scale,
                &spec.falloff,
                spec.full_damage,
            )
        }
        _ => 0.0,
    };

    let clean_flags = MayaBallisticShotFlags {
        phaselock_active: flags.phaselock_active,
        reaper_active: flags.reaper_active,
        reaper_damage_mult: clean_mult,
        chain_reaction_chance: if flags.chain_reaction_chance.is_finite() {
            flags
                .chain_reaction_chance
                .clamp(0.0, crate::skill_effects::CHAIN_REACTION_MAX_RICOCHET_CHANCE)
        } else {
            0.0
        },
        chain_reaction_triggered: flags.phaselock_active
            && flags.chain_reaction_triggered
            && flags.ricochet_hops_used < flags.max_ricochet_hops,
        ricochet_hops_used: flags.ricochet_hops_used,
        max_ricochet_hops: flags.max_ricochet_hops,
    };

    let ricochet_candidates_eligible = if clean_flags.chain_reaction_triggered {
        hit_pawn_count
    } else {
        0
    };

    CombatShotMayaSummary {
        step: shot.step,
        base_pellet_damage,
        effective_pellet_damage,
        pellet_count: shot.pellets.len(),
        hit_pawn_count,
        crit_hit_count,
        elemental_splash_damage,
        flags: clean_flags,
        ricochet_candidates_eligible,
    }
}

const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<MayaBallisticShotFlags>();
    assert_send_sync::<CombatShotMayaSummary>();
};

/// Applies a local aim offset (`ow_combat::firing::Offset`, in UE3 rotator units) onto `view`'s local frame
/// (`[forward, right, up]` from [`rotator_axes`]). Uses `ow_core::num` trig helpers (rule N3).
pub fn apply_spread_to_aim(view: Rotator, offset: Offset) -> V3 {
    let [forward, right, up] = rotator_axes(view);
    if offset.pitch == 0.0 && offset.yaw == 0.0 {
        return forward;
    }
    let scale_rad = std::f64::consts::PI / 32_768.0;
    let pitch = offset.pitch * scale_rad;
    let yaw = offset.yaw * scale_rad;
    let (sp, cp) = (sin_f64(pitch), cos_f64(pitch));
    let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
    let raw = add(add(scale(forward, cp * cy), scale(right, cp * sy)), scale(up, sp));
    normalize(raw).unwrap_or(forward)
}

/// Composes Borderlands 2's two-cone aim path (`WillowPlayerController.GetAdjustedAimFor` player accuracy-pool cone
/// scaled by `1.0 - zoom_effect` + `WillowWeapon.AddSpread` weapon-spread cone; `NATIVE_WEAPON_FIRING.md` section 1.4,
/// `WEAPON_PROJECTILES.md` section 10: spread disc confirmed live, `1.0 - ZoomEffect` partly observed / UNVERIFIED).
///
/// Draws from `CrtStream::FiringSpread` only for cones with non-zero angular radius, returning
/// `(aim_direction, pool_offset, weapon_spread_offset)`.
pub fn apply_two_cone_aim(
    view: Rotator,
    accuracy_pool_deg: f64,
    zoom_effect: f64,
    weapon_spread_deg: f64,
    rng: &mut GameRng,
) -> (V3, Offset, Offset) {
    let z = if zoom_effect.is_finite() { zoom_effect.clamp(0.0, 1.0) } else { 0.0 };
    let pool_offset = if accuracy_pool_deg.is_finite() && accuracy_pool_deg > 0.0 && z < 1.0 {
        let stream = rng.crt(CrtStream::FiringSpread);
        let r1 = f64::from(frand_f32(stream));
        let r2 = f64::from(frand_f32(stream));
        accuracy_offset(accuracy_pool_deg, z, r1, r2)
    } else {
        Offset::default()
    };
    let spread_offset = if weapon_spread_deg.is_finite() && weapon_spread_deg > 0.0 {
        let stream = rng.crt(CrtStream::FiringSpread);
        let r1 = f64::from(frand_f32(stream));
        let r2 = f64::from(frand_f32(stream));
        ow_combat::firing::spread_offset(weapon_spread_deg, r1, r2)
    } else {
        Offset::default()
    };
    let combined = Offset {
        pitch: pool_offset.pitch + spread_offset.pitch,
        yaw: pool_offset.yaw + spread_offset.yaw,
    };
    (apply_spread_to_aim(view, combined), pool_offset, spread_offset)
}

/// Request emitted when a Tediore weapon begins reloading — both on manual mid-mag reload and on empty-mag
/// reload (`rounds_left == 0`).
///
/// Damage scaling (`UNVERIFIED` host rule extending live mid-mag split at `WEAPON_PROJECTILES.md:73`):
/// `total_throw_damage = card_damage * (1.0 + remaining_rounds as f64)` so an empty-mag throw deals base
/// weapon-throw damage (`1.0 * card_damage`) and mid-mag throws scale linearly with remaining rounds while
/// consuming those remaining magazine rounds from reserve on digistruct (`WEAPON_PROJECTILES.md:74`, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TedioreThrowRequest {
    pub rounds_left: i32,
    pub card_damage: f64,
    /// Total reload-throw damage (`card_damage * (1.0 + rounds_left.max(0) as f64)`; UNVERIFIED host rule).
    pub total_throw_damage: f64,
    /// True when the throw was triggered from an empty magazine (`rounds_left == 0`).
    pub empty_mag: bool,
    pub element: DamageElement,
    pub status: Option<StatusEffectSpec>,
    pub spec: TedioreThrowSpec,
}

impl TedioreThrowRequest {
    /// True when the thrown weapon carried at least one unspent round in its magazine.
    pub const fn has_remaining_rounds(&self) -> bool {
        self.rounds_left > 0
    }

    /// Total reload-throw explosion damage (`card_damage * (1.0 + remaining_rounds)`).
    pub const fn total_damage(&self) -> f64 {
        self.total_throw_damage
    }

    /// Integer multiplier `1 + rounds_left.max(0)` (>= 1) for callers multiplying `card_damage` by an integer count.
    pub fn effective_damage_multiplier(&self) -> i32 {
        1i32.saturating_add(self.rounds_left.max(0))
    }

    /// Direct-impact portion of [`Self::total_throw_damage`] (`spec.direct_fraction`, default `0.5`).
    pub fn direct_damage(&self) -> f64 {
        let frac = if self.spec.direct_fraction.is_finite() {
            self.spec.direct_fraction.clamp(0.0, 1.0)
        } else {
            0.5
        };
        if self.total_throw_damage.is_finite() && self.total_throw_damage >= 0.0 {
            self.total_throw_damage * frac
        } else {
            0.0
        }
    }

    /// Splash-explosion portion of [`Self::total_throw_damage`] (`spec.splash_fraction`, default `0.5`).
    pub fn splash_damage(&self) -> f64 {
        let frac = if self.spec.splash_fraction.is_finite() {
            self.spec.splash_fraction.clamp(0.0, 1.0)
        } else {
            0.5
        };
        if self.total_throw_damage.is_finite() && self.total_throw_damage >= 0.0 {
            self.total_throw_damage * frac
        } else {
            0.0
        }
    }

    /// Live-confirmed Tediore reload-throw total damage (`card_damage * rounds_left`, `WEAPON_PROJECTILES.md:73`:
    /// `25.891 * 10 = 258.91`, split 50% direct / 50% splash).
    pub fn live_total_damage(&self) -> f64 {
        tediore_live_throw_damage(self.card_damage, self.rounds_left)
    }

    /// Live-confirmed direct-impact portion of [`Self::live_total_damage`] (`spec.direct_fraction`, default `0.5`).
    pub fn live_direct_damage(&self) -> f64 {
        let frac = if self.spec.direct_fraction.is_finite() {
            self.spec.direct_fraction.clamp(0.0, 1.0)
        } else {
            0.5
        };
        self.live_total_damage() * frac
    }

    /// Live-confirmed splash-explosion portion of [`Self::live_total_damage`] (`spec.splash_fraction`, default `0.5`).
    pub fn live_splash_damage(&self) -> f64 {
        let frac = if self.spec.splash_fraction.is_finite() {
            self.spec.splash_fraction.clamp(0.0, 1.0)
        } else {
            0.5
        };
        self.live_total_damage() * frac
    }

    /// Strict remaining-magazine bonus damage (`remaining_rounds * card_damage`, `0.0` on empty magazine,
    /// overflow-safe; `WEAPON_PROJECTILES.md:73`).
    pub fn remaining_mag_bonus_damage(&self) -> f64 {
        tediore_live_throw_damage(self.card_damage, self.rounds_left)
    }
}

/// Computes live-confirmed Tediore reload-throw total damage: `card_damage * remaining_rounds.max(0)`.
///
/// Confirmed live in `docs/verification/WEAPON_PROJECTILES.md:73` (`25.891 * 10 = 258.91`, split `129.455` direct +
/// `129.455` splash at radius `120 uu`). Non-finite or negative `card_damage` returns `0.0`.
pub fn tediore_live_throw_damage(card_damage: f64, remaining_rounds: i32) -> f64 {
    if !(card_damage.is_finite() && card_damage >= 0.0) {
        return 0.0;
    }
    let rem = f64::from(remaining_rounds.max(0));
    let out = card_damage * rem;
    if out.is_finite() && out >= 0.0 { out } else { 0.0 }
}

/// Cooked `Startup.upk` Tediore reload-throw projectile parameters per weapon family
/// (Pistol arc/damage/radius confirmed live at `WEAPON_PROJECTILES.md:61,73`; SMG/Shotgun/Launcher cooked, UNVERIFIED live).
pub fn tediore_throw_spec_for_family(family: WeaponFamily) -> TedioreThrowSpec {
    match family {
        WeaponFamily::Pistol => TedioreThrowSpec {
            enabled: true,
            speed: 2_700.0,
            gravity_scale: 0.85,
            splash_radius: 120.0,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 170.0,
            full_damage: false,
        },
        WeaponFamily::Smg => TedioreThrowSpec {
            enabled: true,
            speed: 2_700.0,
            gravity_scale: 0.90,
            splash_radius: 160.0,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 180.0,
            full_damage: true,
        },
        WeaponFamily::Shotgun => TedioreThrowSpec {
            enabled: true,
            speed: 2_000.0,
            gravity_scale: 0.90,
            splash_radius: 200.0,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 400.0,
            full_damage: false,
        },
        WeaponFamily::Launcher => TedioreThrowSpec {
            enabled: true,
            speed: 800.0,
            gravity_scale: 0.10,
            splash_radius: 400.0,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 0.0,
            full_damage: false,
        },
        WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => TedioreThrowSpec::default_enabled(),
    }
}

/// Computes Tediore reload-throw total damage: `base_damage * (1.0 + remaining_rounds.max(0))`.
///
/// Empty-magazine throws (`remaining_rounds == 0`) deal `1.0 * base_damage`; mid-magazine throws scale linearly
/// with remaining magazine rounds (`UNVERIFIED` host rule). Non-finite or negative `base_damage` returns `0.0`.
pub fn tediore_throw_damage(base_damage: f64, remaining_rounds: i32) -> f64 {
    if !(base_damage.is_finite() && base_damage >= 0.0) {
        return 0.0;
    }
    let rem = f64::from(remaining_rounds.max(0));
    let out = base_damage * (1.0 + rem);
    if out.is_finite() && out >= 0.0 { out } else { 0.0 }
}

/// Computes linear remaining-ammo Tediore throw damage `remaining_ammo.max(0) * per_bullet_scale`
/// (equals live-confirmed `card_damage * rounds_left` at `WEAPON_PROJECTILES.md:73` when
/// `per_bullet_scale == card_damage`; returns `0.0` on non-finite or negative inputs).
pub fn tediore_scaled_throw_damage(remaining_ammo: i32, per_bullet_scale: f64) -> f64 {
    if !(per_bullet_scale.is_finite() && per_bullet_scale >= 0.0) {
        return 0.0;
    }
    let rem = f64::from(remaining_ammo.max(0));
    let out = rem * per_bullet_scale;
    if out.is_finite() && out >= 0.0 { out } else { 0.0 }
}

/// Splits a flat Amp Shield bonus evenly across `listed_pellet_count` pellets following Borderlands 2's verified
/// per-pellet flat-addition split rule (`WEAPON_PROJECTILES.md` section 3 row "Per-pellet damage";
/// `ow_combat::firing::multi_projectile_damage`).
///
/// Single-pellet weapons (`listed_pellet_count <= 1`) receive 100% of `total_amp_bonus`; multi-pellet weapons
/// (`listed_pellet_count > 1`, e.g., shotguns `x6`/`x8`/`x12`, double-accessory pistols `x2`) receive
/// `total_amp_bonus / listed_pellet_count` per pellet so the sum across all listed pellets equals `1x` Amp bonus.
pub fn amp_bonus_per_pellet(total_amp_bonus: f64, listed_pellet_count: usize) -> f64 {
    if !(total_amp_bonus.is_finite() && total_amp_bonus > 0.0) {
        return 0.0;
    }
    let pellets = i32::try_from(listed_pellet_count.clamp(1, MAX_HOST_PELLETS)).unwrap_or(1);
    let per_pellet = multi_projectile_damage(0.0, 0.0, total_amp_bonus, 0.0, 0.0, pellets);
    if per_pellet.is_finite() && per_pellet > 0.0 {
        per_pellet
    } else {
        0.0
    }
}

/// Host stand-in Hyperion reverse-recoil spread floor (`20%` of base spread at sustained fire; UNVERIFIED).
pub const HYPERION_MIN_SPREAD_SCALE: f64 = 0.20;
/// Host stand-in Hyperion shots required to narrow spread down to [`HYPERION_MIN_SPREAD_SCALE`] (UNVERIFIED).
pub const HYPERION_MAX_SUSTAINED_SHOTS: u32 = 8;
const HYPERION_RAMP_SHOTS: f64 = 8.0;
/// Host stand-in Hyperion decay interval per sustained-shot step when trigger is released, seconds (UNVERIFIED).
pub const HYPERION_DECAY_STEP_S: f64 = 0.125;
/// Host stand-in Hyperion initial shot view-kick scale before stabilization (`1.25x` initial sway; UNVERIFIED).
pub const HYPERION_INITIAL_KICK_SCALE: f64 = 1.25;
/// Host stand-in Hyperion stabilized view-kick scale after sustained fire (`0.35x` laser-tight; UNVERIFIED).
pub const HYPERION_STABILIZED_KICK_SCALE: f64 = 0.35;

/// Host stand-in Vladof automatic spin-up starting fire-rate multiplier when cold (`0.65x`; UNVERIFIED).
pub const VLADOF_SPIN_UP_MIN_RATE_SCALE: f64 = 0.65;
/// Host stand-in Vladof automatic spin-up peak fire-rate multiplier when fully spooled (`1.15x`; UNVERIFIED).
pub const VLADOF_SPIN_UP_MAX_RATE_SCALE: f64 = 1.15;
/// Host stand-in Vladof automatic spin-up ramp duration while holding the trigger, seconds (`0.9 s`; UNVERIFIED).
pub const VLADOF_SPIN_UP_DURATION_S: f64 = 0.9;
/// Host stand-in Vladof automatic spin-down recovery duration after releasing the trigger, seconds (`0.6 s`; UNVERIFIED).
pub const VLADOF_SPIN_DOWN_DURATION_S: f64 = 0.6;

/// Default [`SpinUpSpec`] approximating Vladof spin-up barrels (`0.65x` starting fire rate -> `1.0x` over `0.9 s`,
/// spooling down over `0.6 s`; UNVERIFIED host feel curve).
pub fn vladof_default_spin_up_spec() -> SpinUpSpec {
    SpinUpSpec {
        spins_up_to_full_rate: true,
        start_multiplier: 1.0 / VLADOF_SPIN_UP_MIN_RATE_SCALE,
        spin_up_duration: VLADOF_SPIN_UP_DURATION_S,
        spin_down_duration: VLADOF_SPIN_DOWN_DURATION_S,
    }
}

/// Cooked `Startup.upk` Vladof AR Minigun spin-up barrel (`StartingSpinUpFireIntervalMultiplier = 3.0`,
/// `SpinUpDuration = 1.5 s`, `SpinDownDuration = 1.75 s`; `NATIVE_WEAPON_FIRING.md` section 1.5, UNVERIFIED live).
pub fn vladof_minigun_spin_up_spec() -> SpinUpSpec {
    SpinUpSpec {
        spins_up_to_full_rate: true,
        start_multiplier: 3.0,
        spin_up_duration: 1.5,
        spin_down_duration: 1.75,
    }
}

/// Cooked `Startup.upk` Vladof Shredifier spin-up barrel (`StartingSpinUpFireIntervalMultiplier = 3.0`,
/// `SpinUpDuration = 0.75 s`, `SpinDownDuration = 6.0 s`; `NATIVE_WEAPON_FIRING.md` section 1.5, UNVERIFIED live).
pub fn vladof_shredifier_spin_up_spec() -> SpinUpSpec {
    SpinUpSpec {
        spins_up_to_full_rate: true,
        start_multiplier: 3.0,
        spin_up_duration: 0.75,
        spin_down_duration: 6.0,
    }
}

/// Canonical Borderlands 2 weapon manufacturer gun-feel identity (`UNVERIFIED` host taxonomy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponManufacturerFeel {
    #[default]
    Standard,
    Jakobs,
    Maliwan,
    Dahl,
    Tediore,
    Vladof,
    Bandit,
    Hyperion,
    Torgue,
}

impl WeaponManufacturerFeel {
    /// Classifies a manufacturer name string (case-insensitive) into [`WeaponManufacturerFeel`].
    pub fn from_name(manufacturer: Option<&str>) -> Self {
        let Some(raw) = manufacturer else {
            return Self::Standard;
        };
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("jakob") {
            Self::Jakobs
        } else if lower.contains("maliwan") {
            Self::Maliwan
        } else if lower.contains("dahl") {
            Self::Dahl
        } else if lower.contains("tedior") {
            Self::Tediore
        } else if lower.contains("vladof") {
            Self::Vladof
        } else if lower.contains("bandit") || lower.contains("scav") {
            Self::Bandit
        } else if lower.contains("hyperion") {
            Self::Hyperion
        } else if lower.contains("torgue") {
            Self::Torgue
        } else {
            Self::Standard
        }
    }
}

/// First-hour per-manufacturer firing, recoil, recovery, reload, magazine, and glow profile
/// (`UNVERIFIED` host gun-feel calibration except cooked Dahl burst impulse & Maliwan zoomed recoil scales).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ManufacturerGunFeelProfile {
    pub manufacturer: WeaponManufacturerFeel,
    pub kick_data: KickData,
    pub per_shot_accuracy_impulse_deg: f64,
    /// ADS burst count (`3` for Dahl ADS burst, `0` otherwise).
    pub ads_burst_count: i32,
    pub burst_shot_accuracy_impulse_scale: f64,
    /// Multiplier applied to reload duration (`< 1.0` faster for Tediore, `> 1.0` slower for Bandit; `UNVERIFIED`).
    pub reload_time_scale: f64,
    /// Multiplier applied to magazine capacity (`> 1.0` large mag for Bandit; `UNVERIFIED`).
    pub mag_size_scale: f64,
    /// Emissive charge glow added per shot (`0.45` Maliwan elemental pulse vs `0.25` default; `UNVERIFIED`).
    pub emissive_charge_per_shot: f32,
    /// Maximum accumulated emissive charge glow (`6.0` Maliwan vs `5.0` default; `UNVERIFIED`).
    pub max_emissive_charge: f32,
    pub zoomed_recoil_anim_scale: f32,
    pub jakobs_semi_auto: bool,
    pub tediore_throw_prep: bool,
    pub vladof_spin_up: bool,
    pub hyperion_reverse_recoil: bool,
}

/// Returns the calibrated per-manufacturer gun-feel profile for `(manufacturer, family)` (`UNVERIFIED` host curves).
pub const fn manufacturer_gun_feel_profile(
    manufacturer: WeaponManufacturerFeel,
    family: WeaponFamily,
) -> ManufacturerGunFeelProfile {
    match manufacturer {
        WeaponManufacturerFeel::Jakobs => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 1.55,
                down: 0.05,
                left: 0.65,
                right: 0.65,
                min_vertical: 0.62,
                min_horizontal: 0.0,
                speed: 24.0,
                recovery_time: 0.22,
                zoom_multiplier: 1.45,
            },
            per_shot_accuracy_impulse_deg: 3.4,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 0.92,
            mag_size_scale: 0.85,
            emissive_charge_per_shot: 0.20,
            max_emissive_charge: 4.0,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: true,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Maliwan => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 0.85,
                down: 0.08,
                left: 0.70,
                right: 0.70,
                min_vertical: 0.38,
                min_horizontal: 0.0,
                speed: 14.0,
                recovery_time: 0.32,
                zoom_multiplier: 1.25,
            },
            per_shot_accuracy_impulse_deg: 2.1,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 1.0,
            mag_size_scale: 1.0,
            emissive_charge_per_shot: 0.45,
            max_emissive_charge: 6.0,
            zoomed_recoil_anim_scale: MALIWAN_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Dahl => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 0.80,
                down: 0.08,
                left: 0.55,
                right: 0.55,
                min_vertical: 0.35,
                min_horizontal: 0.0,
                speed: 18.0,
                recovery_time: 0.24,
                zoom_multiplier: 1.15,
            },
            per_shot_accuracy_impulse_deg: COOKED_DAHL_PISTOL_IMPULSE_DEG,
            ads_burst_count: match family {
                WeaponFamily::Smg => DEFAULT_DAHL_SMG_ADS_BURST_COUNT,
                _ => DEFAULT_DAHL_ADS_BURST_COUNT,
            },
            burst_shot_accuracy_impulse_scale: cooked_dahl_burst_impulse_scale(family),
            reload_time_scale: 0.95,
            mag_size_scale: 1.0,
            emissive_charge_per_shot: 0.25,
            max_emissive_charge: 5.0,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Tediore => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 0.90,
                down: 0.10,
                left: 0.85,
                right: 0.85,
                min_vertical: 0.40,
                min_horizontal: 0.0,
                speed: 17.0,
                recovery_time: 0.26,
                zoom_multiplier: 1.30,
            },
            per_shot_accuracy_impulse_deg: 2.3,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 0.68,
            mag_size_scale: 0.95,
            emissive_charge_per_shot: 0.25,
            max_emissive_charge: 5.0,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: true,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Vladof => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 0.95,
                down: 0.10,
                left: 0.70,
                right: 0.70,
                min_vertical: 0.42,
                min_horizontal: 0.0,
                speed: 19.0,
                recovery_time: 0.25,
                zoom_multiplier: 1.30,
            },
            per_shot_accuracy_impulse_deg: 2.0,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 1.0,
            mag_size_scale: 1.15,
            emissive_charge_per_shot: 0.30,
            max_emissive_charge: 5.5,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: matches!(
                family,
                WeaponFamily::AssaultRifle | WeaponFamily::Pistol | WeaponFamily::Shotgun
            ),
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Bandit => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 1.10,
                down: 0.15,
                left: 1.35,
                right: 1.35,
                min_vertical: 0.45,
                min_horizontal: 0.15,
                speed: 13.0,
                recovery_time: 0.36,
                zoom_multiplier: 1.45,
            },
            per_shot_accuracy_impulse_deg: 2.9,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 1.25,
            mag_size_scale: 1.65,
            emissive_charge_per_shot: 0.22,
            max_emissive_charge: 4.5,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Hyperion => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 1.0,
                down: 0.10,
                left: 0.90,
                right: 0.90,
                min_vertical: 0.35,
                min_horizontal: 0.0,
                speed: 16.0,
                recovery_time: 0.28,
                zoom_multiplier: 1.20,
            },
            per_shot_accuracy_impulse_deg: cooked_hyperion_impulse_deg(family).abs(),
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 1.0,
            mag_size_scale: 1.0,
            emissive_charge_per_shot: 0.25,
            max_emissive_charge: 5.0,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: true,
        },
        WeaponManufacturerFeel::Torgue => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: KickData {
                up: 1.40,
                down: 0.10,
                left: 1.10,
                right: 1.10,
                min_vertical: 0.55,
                min_horizontal: 0.05,
                speed: 14.0,
                recovery_time: 0.34,
                zoom_multiplier: 1.50,
            },
            per_shot_accuracy_impulse_deg: 3.1,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 1.10,
            mag_size_scale: 0.90,
            emissive_charge_per_shot: 0.35,
            max_emissive_charge: 5.5,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
        WeaponManufacturerFeel::Standard => ManufacturerGunFeelProfile {
            manufacturer,
            kick_data: COOKED_PISTOL_KICK_DATA,
            per_shot_accuracy_impulse_deg: COOKED_DAHL_PISTOL_IMPULSE_DEG,
            ads_burst_count: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            reload_time_scale: 1.0,
            mag_size_scale: 1.0,
            emissive_charge_per_shot: 0.25,
            max_emissive_charge: 5.0,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            jakobs_semi_auto: false,
            tediore_throw_prep: false,
            vladof_spin_up: false,
            hyperion_reverse_recoil: false,
        },
    }
}

/// Barrel spin-up state tracked alongside `BarrelSpinUpPercent` (`NATIVE_WEAPON_FIRING.md` section 1.5, UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarrelSpinState {
    Idle,
    SpinningUp,
    FullySpunUp,
    SpinningDown,
}

/// Cooked `Startup.upk` Dahl `BurstShotAccuracyImpulseScale` applied to shots `1..N-1` inside an `N`-round burst
/// (`WillowWeapon.FireAmmunition`, script-read, UNVERIFIED live).
pub const COOKED_DAHL_AR_BURST_IMPULSE_SCALE: f64 = 0.30;
pub const COOKED_DAHL_PISTOL_BURST_IMPULSE_SCALE: f64 = 0.50;
pub const COOKED_DAHL_SMG_BURST_IMPULSE_SCALE: f64 = 0.35;
pub const COOKED_DAHL_SNIPER_BURST_IMPULSE_SCALE: f64 = 0.10;

/// Returns cooked `Startup.upk` Dahl `BurstShotAccuracyImpulseScale` for `family` (script-read, UNVERIFIED live).
pub const fn cooked_dahl_burst_impulse_scale(family: WeaponFamily) -> f64 {
    match family {
        WeaponFamily::AssaultRifle => COOKED_DAHL_AR_BURST_IMPULSE_SCALE,
        WeaponFamily::Pistol => COOKED_DAHL_PISTOL_BURST_IMPULSE_SCALE,
        WeaponFamily::Smg => COOKED_DAHL_SMG_BURST_IMPULSE_SCALE,
        WeaponFamily::SniperRifle => COOKED_DAHL_SNIPER_BURST_IMPULSE_SCALE,
        WeaponFamily::Shotgun | WeaponFamily::Launcher => 1.0,
    }
}

/// Cooked `Startup.upk` Jakobs semi-auto fire interval (`0.06 s` = `16.67 rps` on AR/Pistol/Shotgun, `0.30 s` Sniper;
/// `AutomaticBurstCount = 1` ignores `BurstInterval` in `WillowWeapon.HandleFinishedFiring`; UNVERIFIED live).
pub const COOKED_JAKOBS_SEMI_FIRE_INTERVAL_S: f64 = 0.06;
pub const COOKED_JAKOBS_SNIPER_FIRE_INTERVAL_S: f64 = 0.30;

/// Host stand-in Jakobs innate critical hit damage multiplier bonus (`1.25x`; `UNVERIFIED` host tuning).
pub const JAKOBS_INNATE_CRIT_BONUS_MULT: f64 = 1.25;

/// Computes Jakobs critical hit damage with its innate crit bonus (`base_damage * base_crit_mult * 1.25`),
/// returning `0.0` on non-finite, negative, or overflowing inputs (`UNVERIFIED` host tuning).
pub fn jakobs_crit_damage(base_damage: f64, base_crit_mult: f64) -> f64 {
    if !(base_damage.is_finite() && base_damage >= 0.0) {
        return 0.0;
    }
    let crit = if base_crit_mult.is_finite() && base_crit_mult > 0.0 {
        base_crit_mult
    } else {
        2.0
    };
    let out = base_damage * crit * JAKOBS_INNATE_CRIT_BONUS_MULT;
    if out.is_finite() && out >= 0.0 { out } else { 0.0 }
}

/// Cooked `Startup.upk` Hyperion negative `PerShotAccuracyImpulse` values in degrees (script-read, UNVERIFIED live).
pub const COOKED_HYPERION_PISTOL_IMPULSE_DEG: f64 = -2.0;
pub const COOKED_HYPERION_SHOTGUN_IMPULSE_DEG: f64 = -5.0;
pub const COOKED_HYPERION_SMG_IMPULSE_DEG: f64 = -0.8;
pub const COOKED_HYPERION_SNIPER_IMPULSE_DEG: f64 = -3.5;

/// Returns cooked `Startup.upk` negative `PerShotAccuracyImpulse` in degrees for a Hyperion `family` (UNVERIFIED live).
pub const fn cooked_hyperion_impulse_deg(family: WeaponFamily) -> f64 {
    match family {
        WeaponFamily::Pistol => COOKED_HYPERION_PISTOL_IMPULSE_DEG,
        WeaponFamily::Shotgun => COOKED_HYPERION_SHOTGUN_IMPULSE_DEG,
        WeaponFamily::Smg => COOKED_HYPERION_SMG_IMPULSE_DEG,
        WeaponFamily::SniperRifle => COOKED_HYPERION_SNIPER_IMPULSE_DEG,
        WeaponFamily::AssaultRifle | WeaponFamily::Launcher => COOKED_HYPERION_PISTOL_IMPULSE_DEG,
    }
}

/// Live-confirmed Maliwan pistol impact splash scale (`0.8x` card damage; `WEAPON_PROJECTILES.md:78`).
pub const MALIWAN_PISTOL_IMPACT_SPLASH_SCALE: f64 = 0.80;
/// Live-confirmed Maliwan pistol impact splash radius (`106 uu`, `bDisableRadiusDamageFalloff = true`; `WEAPON_PROJECTILES.md:78`).
pub const MALIWAN_PISTOL_IMPACT_SPLASH_RADIUS_UU: f64 = 106.0;
/// Cooked `Startup.upk` Maliwan pistol `ReloadCompletePercent` (`0.60`; UNVERIFIED live).
pub const MALIWAN_PISTOL_RELOAD_COMPLETE_PERCENT: f64 = 0.60;
/// Cooked `Startup.upk` Maliwan pistol `BaseStatusEffectChanceModifier` (`0.60`; UNVERIFIED live).
pub const MALIWAN_PISTOL_BASE_STATUS_CHANCE_MOD: f64 = 0.60;
/// Native minimum status-effect chance gate (`chance <= 0.0001` skips roll; `NATIVE_WEAPON_TRIGGER_AMMO.md` section 8, UNVERIFIED live).
pub const STATUS_PROC_MIN_THRESHOLD: f64 = 0.0001;

/// Action or input event evaluated against an active reload following Borderlands 2's `WillowWeapon.StopReloading`
/// call sites and `docs/verification/REALGAME_GROUND_TRUTH.md`.
///
/// - **Cancels active reload**:
///   - [`Self::PhaselockCast`]: **confirmed live** in `REALGAME_GROUND_TRUTH.md` (`OnAbortReload` / `StopReloading`
///     right after `StartActionSkill`, matching `ExecuteActionSkill.OnActionSkillStarted` / `BeginExecute`).
///   - [`Self::WeaponSwap`]: script-read `WillowWeapon.TryPutDown` calls `StopReloading()` (UNVERIFIED live).
///   - [`Self::Melee`] and [`Self::GrenadeThrow`]: script-read `WillowPlayerController.PerformSharedWeaponActions`
///     calls `StopReloading()` + `ForceUnzoom()`, then `WeaponActionComplete` calls `CheckReload()` (UNVERIFIED live).
/// - **Does NOT cancel active reload**:
///   - [`Self::Sprint`]: script-read `WillowPlayerController.BeginSprint` / `WillowPlayerPawn.CanSprint` does not call
///     `StopReloading()` (reloading while sprinting continues uninterrupted; UNVERIFIED live).
///   - [`Self::Zoom`] and [`Self::Fire`]: script-read `WeaponReloading` queues pending zoom/fire without canceling
///     reload (UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReloadInterruptReason {
    PhaselockCast,
    WeaponSwap,
    Melee,
    GrenadeThrow,
    Sprint,
    Zoom,
    Fire,
}

impl ReloadInterruptReason {
    /// True when this action calls `WillowWeapon.StopReloading()` in BL2 UnrealScript / real-game observations.
    pub const fn cancels_reload(self) -> bool {
        matches!(
            self,
            Self::PhaselockCast | Self::WeaponSwap | Self::Melee | Self::GrenadeThrow
        )
    }

    /// True when this action routes through `PerformSharedWeaponActions` so `WeaponActionComplete` invokes
    /// `CheckReload()` afterward (`Melee` and `GrenadeThrow`; script-read, UNVERIFIED live).
    pub const fn triggers_post_action_reload_check(self) -> bool {
        matches!(self, Self::Melee | Self::GrenadeThrow)
    }
}

/// Result of evaluating a [`ReloadInterruptReason`] on a [`Gun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReloadInterruptOutcome {
    pub reload_canceled: bool,
    pub unzoomed: bool,
    pub burst_interrupted: bool,
    pub needs_post_action_reload_check: bool,
}

/// Full native/script status-effect proc chance inputs (`NATIVE_WEAPON_FIRING.md` section 4.2,
/// `NATIVE_WEAPON_TRIGGER_AMMO.md` section 8; UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusProcFactors<'a> {
    /// `BaseStatusEffectChance` in percent (`0..=100`, e.g. `12.0` for `12%`).
    pub base_chance_percent: f64,
    /// Target surface/type status modifier (default `1.0`).
    pub target_modifier: f64,
    /// Friendly-fire status modifier (default `1.0`).
    pub friendly_modifier: f64,
    /// `WeaponTypeDefinition.BaseStatusEffectChanceModifier` (default `1.0`, e.g. Maliwan pistol `0.60`).
    pub weapon_base_modifier: f64,
    /// Evaluated weapon `StatusEffectChanceModifier` (default `1.0`, e.g. Maliwan `+0.30` -> `1.30`).
    pub weapon_chance_modifier: f64,
    /// Current weapon fire interval in seconds.
    pub current_fire_interval: f64,
    /// Weapon type base fire interval in seconds (`0.0` disables fire-interval scaling).
    pub type_base_fire_interval: f64,
    /// Exponent when `current_fire_interval < type_base_fire_interval` (default `1.0`).
    pub short_interval_power: f64,
    /// Exponent when `current_fire_interval > type_base_fire_interval` (default `1.0`).
    pub long_interval_power: f64,
    pub instigator_level: i32,
    pub target_level: i32,
    pub level_scale_rows: &'a [LevelChanceScale],
    /// Splash radius status falloff scale in `[0.0, 1.0]` (`1.0` for direct hits).
    pub radius_scale: f64,
    /// `StatusEffectData.bNoStatusEffectChanceFalloff` (`true` on `Status_Amp` / Slag in `Startup.upk`).
    pub no_radius_chance_falloff: bool,
    /// Instigator universal status-chance multiplier (skills/class mods, default `1.0`).
    pub instigator_all_modifier: f64,
    /// Instigator element-specific status-chance multiplier (default `1.0`).
    pub instigator_element_modifier: f64,
    pub element: DamageElement,
}

impl Default for StatusProcFactors<'static> {
    fn default() -> Self {
        Self {
            base_chance_percent: 0.0,
            target_modifier: 1.0,
            friendly_modifier: 1.0,
            weapon_base_modifier: 1.0,
            weapon_chance_modifier: 1.0,
            current_fire_interval: 0.0,
            type_base_fire_interval: 0.0,
            short_interval_power: 1.0,
            long_interval_power: 1.0,
            instigator_level: 1,
            target_level: 1,
            level_scale_rows: &[],
            radius_scale: 1.0,
            no_radius_chance_falloff: false,
            instigator_all_modifier: 1.0,
            instigator_element_modifier: 1.0,
            element: DamageElement::Normal,
        }
    }
}

/// Evaluates the full native status-effect proc chance in `[0.0, 1.0]` via `ow_combat::firing::{status_chance,
/// fire_interval_chance_factor, status_level_scale}` (`NATIVE_WEAPON_FIRING.md` section 4.2,
/// `NATIVE_WEAPON_TRIGGER_AMMO.md` section 8; UNVERIFIED live).
///
/// Honors `bNoStatusEffectChanceFalloff` (always `true` for `DamageElement::Slag` per `Startup.upk` `Status_Amp`)
/// and returns `0.0` when the resulting chance is at or below [`STATUS_PROC_MIN_THRESHOLD`] (`0.0001`).
pub fn evaluate_full_status_chance(factors: &StatusProcFactors<'_>) -> f64 {
    if !factors.element.has_status_effect() {
        return 0.0;
    }
    let clean_nonneg = |v: f64| if v.is_finite() && v >= 0.0 { v } else { 0.0 };
    let base_pct = clean_nonneg(factors.base_chance_percent);
    if base_pct <= 0.0 {
        return 0.0;
    }
    let interval_factor = if factors.current_fire_interval.is_finite()
        && factors.current_fire_interval > 0.0
        && factors.type_base_fire_interval.is_finite()
        && factors.type_base_fire_interval > 0.0
        && factors.short_interval_power.is_finite()
        && factors.long_interval_power.is_finite()
    {
        fire_interval_chance_factor(
            factors.current_fire_interval,
            factors.type_base_fire_interval,
            factors.short_interval_power,
            factors.long_interval_power,
        )
    } else {
        1.0
    };
    let level_scale = status_level_scale(factors.instigator_level, factors.target_level, factors.level_scale_rows);
    let effective_radius = if factors.no_radius_chance_falloff || factors.element == DamageElement::Slag {
        1.0
    } else if factors.radius_scale.is_finite() {
        factors.radius_scale.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let extra_scale = clean_nonneg(factors.friendly_modifier)
        * clean_nonneg(level_scale)
        * effective_radius
        * clean_nonneg(factors.instigator_all_modifier)
        * clean_nonneg(factors.instigator_element_modifier);
    let chance = status_chance(
        base_pct,
        clean_nonneg(factors.target_modifier),
        clean_nonneg(factors.weapon_base_modifier),
        clean_nonneg(factors.weapon_chance_modifier),
        clean_nonneg(interval_factor),
        extra_scale,
    );
    if chance.is_finite() && chance > STATUS_PROC_MIN_THRESHOLD {
        chance.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Host stand-in Hyperion reverse-recoil [`AccuracyPool`] configuration: starts wide at `max_value` (`12°`),
/// narrows on each shot via negative impulse down to `min_value` (`2°`), and recovers upward (`+8°/s` after `0.2 s`)
/// once firing stops (UNVERIFIED).
pub fn hyperion_reverse_accuracy_pool() -> AccuracyPool {
    let mut pool = AccuracyPool::default();
    pool.idle_rate = pool.idle_rate.abs();
    pool.reset(true);
    pool
}

/// Standard [`AccuracyPool`] configuration starting tight at `min_value` (`2°`), widening on shots and decaying
/// downward (`-8°/s` after `0.2 s`).
pub fn standard_accuracy_pool() -> AccuracyPool {
    let mut pool = AccuracyPool::default();
    pool.idle_rate = -pool.idle_rate.abs();
    pool.reset(false);
    pool
}

/// Host stand-in Dahl default inter-burst pause multiplier applied when `WeaponStats::burst_interval == 0.0`
/// (`2.8x` fire interval, floor [`DAHL_MIN_INTER_BURST_PAUSE_S`]; `UNVERIFIED` host tuning).
pub const DAHL_DEFAULT_INTER_BURST_PAUSE_MULT: f64 = 2.8;
/// Minimum host stand-in Dahl inter-burst pause in seconds when `WeaponStats::burst_interval == 0.0` (`UNVERIFIED`).
pub const DAHL_MIN_INTER_BURST_PAUSE_S: f64 = 0.22;
/// Host stand-in Maliwan manufacturer elemental status proc chance bonus multiplier (`1.30x`; `UNVERIFIED`).
pub const MALIWAN_STATUS_PROC_BONUS_SCALE: f64 = MALIWAN_ELEMENTAL_PROC_BONUS_SCALE;
/// Host stand-in Maliwan manufacturer innate elemental splash damage bonus multiplier (`1.20x`; `UNVERIFIED`).
pub const MALIWAN_ELEMENTAL_SPLASH_BONUS: f64 = MALIWAN_ELEMENTAL_SPLASH_BONUS_SCALE;
/// Maximum finite crosshair spread angle reported by [`ReticleFeedbackState`], degrees (`UNVERIFIED` host guard).
pub const MAX_RETICLE_SPREAD_DEG: f64 = 45.0;
/// Maximum finite recoil kick angle reported by [`ReticleFeedbackState`], degrees (`UNVERIFIED` host guard).
pub const MAX_RETICLE_KICK_DEG: f64 = 45.0;
/// Framerate-independent exponential smoothing rate (`1/s`) for [`ReticleFeedbackState::step_toward`] (`UNVERIFIED`).
pub const RETICLE_SMOOTH_RATE_HZ: f64 = 18.0;

/// Smooth, finite, bounds-clamped reticle spread, ADS blend, recoil kick, and dry-fire click edge snapshot
/// emitted by [`Gun::reticle_feedback`] (`UNVERIFIED` host feedback model).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReticleFeedbackState {
    /// Total crosshair spread angle in degrees, strictly finite and clamped to `0.0..=MAX_RETICLE_SPREAD_DEG`.
    pub spread_degrees: f64,
    /// Base weapon spread angle in degrees (`0.0..=MAX_RETICLE_SPREAD_DEG`).
    pub base_spread_degrees: f64,
    /// Dynamic bloom above floor in degrees (`0.0..=MAX_RETICLE_SPREAD_DEG`).
    pub bloom_degrees: f64,
    /// Smooth Aim Down Sights blend in `0.0..=1.0` (`0.0` = hipfire, `1.0` = full ADS).
    pub ads_blend: f32,
    /// Current vertical recoil pitch kick in degrees (`-MAX_RETICLE_KICK_DEG..=MAX_RETICLE_KICK_DEG`).
    pub recoil_pitch_deg: f64,
    /// Current horizontal recoil yaw kick in degrees (`-MAX_RETICLE_KICK_DEG..=MAX_RETICLE_KICK_DEG`).
    pub recoil_yaw_deg: f64,
    /// Rising-edge dry-fire click indicator: `true` only on the single frame the trigger transitions `false -> true`
    /// while the magazine lacks ammo to fire and no reload is active (never spams while trigger stays held).
    pub dry_fire_clicked: bool,
    /// Active weapon manufacturer gun-feel identity.
    pub manufacturer: WeaponManufacturerFeel,
    /// Normalized Hyperion reverse-recoil stabilization progress in `0.0..=1.0` (`0.0` for non-Hyperion).
    pub hyperion_stabilization: f64,
    /// Normalized Vladof / spin-barrel spool progress in `0.0..=1.0`.
    pub barrel_spin_percent: f64,
    /// True while a multi-round burst (e.g. Dahl ADS burst) is in its inter-burst recovery pause.
    pub in_burst_pause: bool,
}

impl Default for ReticleFeedbackState {
    fn default() -> Self {
        Self {
            spread_degrees: 0.0,
            base_spread_degrees: 0.0,
            bloom_degrees: 0.0,
            ads_blend: 0.0,
            recoil_pitch_deg: 0.0,
            recoil_yaw_deg: 0.0,
            dry_fire_clicked: false,
            manufacturer: WeaponManufacturerFeel::Standard,
            hyperion_stabilization: 0.0,
            barrel_spin_percent: 0.0,
            in_burst_pause: false,
        }
    }
}

impl ReticleFeedbackState {
    /// Returns a strictly finite, bounds-clamped copy of this reticle feedback snapshot (`UNVERIFIED` host guard).
    pub fn sanitized(self) -> Self {
        let clamp_spread = |v: f64| {
            if v.is_finite() {
                v.clamp(0.0, MAX_RETICLE_SPREAD_DEG)
            } else {
                0.0
            }
        };
        let clamp_kick = |v: f64| {
            if v.is_finite() {
                v.clamp(-MAX_RETICLE_KICK_DEG, MAX_RETICLE_KICK_DEG)
            } else {
                0.0
            }
        };
        let clamp_01_f64 = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        Self {
            spread_degrees: clamp_spread(self.spread_degrees),
            base_spread_degrees: clamp_spread(self.base_spread_degrees),
            bloom_degrees: clamp_spread(self.bloom_degrees),
            ads_blend: if self.ads_blend.is_finite() {
                self.ads_blend.clamp(0.0, 1.0)
            } else {
                0.0
            },
            recoil_pitch_deg: clamp_kick(self.recoil_pitch_deg),
            recoil_yaw_deg: clamp_kick(self.recoil_yaw_deg),
            dry_fire_clicked: self.dry_fire_clicked,
            manufacturer: self.manufacturer,
            hyperion_stabilization: clamp_01_f64(self.hyperion_stabilization),
            barrel_spin_percent: clamp_01_f64(self.barrel_spin_percent),
            in_burst_pause: self.in_burst_pause,
        }
    }

    /// True when every numeric component is finite and inside its documented bounds.
    pub fn is_finite_and_clamped(&self) -> bool {
        self.spread_degrees.is_finite()
            && (0.0..=MAX_RETICLE_SPREAD_DEG).contains(&self.spread_degrees)
            && self.base_spread_degrees.is_finite()
            && (0.0..=MAX_RETICLE_SPREAD_DEG).contains(&self.base_spread_degrees)
            && self.bloom_degrees.is_finite()
            && (0.0..=MAX_RETICLE_SPREAD_DEG).contains(&self.bloom_degrees)
            && self.ads_blend.is_finite()
            && (0.0..=1.0).contains(&self.ads_blend)
            && self.recoil_pitch_deg.is_finite()
            && (-MAX_RETICLE_KICK_DEG..=MAX_RETICLE_KICK_DEG).contains(&self.recoil_pitch_deg)
            && self.recoil_yaw_deg.is_finite()
            && (-MAX_RETICLE_KICK_DEG..=MAX_RETICLE_KICK_DEG).contains(&self.recoil_yaw_deg)
            && self.hyperion_stabilization.is_finite()
            && (0.0..=1.0).contains(&self.hyperion_stabilization)
            && self.barrel_spin_percent.is_finite()
            && (0.0..=1.0).contains(&self.barrel_spin_percent)
    }

    /// Advances `self` smoothly toward `target` over `dt` seconds using an exact framerate-invariant exponential
    /// blend (`1.0 - exp(-RETICLE_SMOOTH_RATE_HZ * dt)` via `ow_core::num::exp_f64`), preserving single-frame
    /// `dry_fire_clicked` edge detection and safely ignoring NaN/Inf/negative `dt` (`UNVERIFIED` host smoothing).
    pub fn step_toward(&mut self, target: ReticleFeedbackState, dt: f64) {
        let cur = self.sanitized();
        let tgt = target.sanitized();
        if !(dt.is_finite() && dt > 0.0) {
            *self = cur;
            self.dry_fire_clicked = false;
            return;
        }
        let clamped_dt = dt.min(10.0);
        let decay = exp_f64(-RETICLE_SMOOTH_RATE_HZ * clamped_dt);
        let alpha = if decay.is_finite() {
            (1.0 - decay).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let lerp = |a: f64, b: f64| a + (b - a) * alpha;
        *self = Self {
            spread_degrees: lerp(cur.spread_degrees, tgt.spread_degrees),
            base_spread_degrees: lerp(cur.base_spread_degrees, tgt.base_spread_degrees),
            bloom_degrees: lerp(cur.bloom_degrees, tgt.bloom_degrees),
            ads_blend: lerp(f64::from(cur.ads_blend), f64::from(tgt.ads_blend)) as f32,
            recoil_pitch_deg: lerp(cur.recoil_pitch_deg, tgt.recoil_pitch_deg),
            recoil_yaw_deg: lerp(cur.recoil_yaw_deg, tgt.recoil_yaw_deg),
            dry_fire_clicked: tgt.dry_fire_clicked,
            manufacturer: tgt.manufacturer,
            hyperion_stabilization: lerp(cur.hyperion_stabilization, tgt.hyperion_stabilization),
            barrel_spin_percent: lerp(cur.barrel_spin_percent, tgt.barrel_spin_percent),
            in_burst_pause: tgt.in_burst_pause,
        }
        .sanitized();
    }
}

/// Live Maya skill multipliers applied dynamically onto [`Gun`] firing, reload, magazine, projectile, and combat
/// resolution (lane SM2-SKILLS-LIVE-AND-POLISH; **UNVERIFIED** host gameplay rule).
///
/// Defaults to neutral (`1.0` across all fields) so existing `--play` and `--slice-gate` behavior is unchanged
/// whenever no weapon-affecting skills are invested.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WeaponSkillModifiers {
    pub gun_damage_mult: f32,
    pub fire_rate_mult: f32,
    pub reload_speed_mult: f32,
    pub mag_size_mult: f32,
    pub projectile_speed_mult: f32,
    pub crit_damage_mult: f32,
    pub elemental_chance_mult: f32,
}

impl Default for WeaponSkillModifiers {
    fn default() -> Self {
        Self {
            gun_damage_mult: 1.0,
            fire_rate_mult: 1.0,
            reload_speed_mult: 1.0,
            mag_size_mult: 1.0,
            projectile_speed_mult: 1.0,
            crit_damage_mult: 1.0,
            elemental_chance_mult: 1.0,
        }
    }
}

impl WeaponSkillModifiers {
    /// Clamps every multiplier into `[0.1, 10.0]` and replaces any non-finite value with `1.0`.
    pub fn sanitized(self) -> Self {
        let clean = |v: f32| if v.is_finite() { v.clamp(0.1, 10.0) } else { 1.0 };
        Self {
            gun_damage_mult: clean(self.gun_damage_mult),
            fire_rate_mult: clean(self.fire_rate_mult),
            reload_speed_mult: clean(self.reload_speed_mult),
            mag_size_mult: clean(self.mag_size_mult),
            projectile_speed_mult: clean(self.projectile_speed_mult),
            crit_damage_mult: clean(self.crit_damage_mult),
            elemental_chance_mult: clean(self.elemental_chance_mult),
        }
    }
}

/// The held weapon's state between steps.
#[derive(Debug, Clone, PartialEq)]
pub struct Gun {
    stats: Result<WeaponStats, NotYet>,
    /// Live Maya skill multipliers applied to fire rate, reload time, magazine size, damage, speed, crit, and status
    /// chance (**UNVERIFIED** host gameplay rule; default = all `1.0`).
    skill_modifiers: WeaponSkillModifiers,
    /// Time left before the next shot may fire, seconds (0 or less: ready).
    cooldown: f64,
    /// The trigger was held on the last step.
    held_before: bool,
    /// Semi-auto / automatic / burst gating (`ow_combat::firing::Burst`).
    burst: Burst,
    /// Magazine and reserve ammo state (`None` when `WeaponStats::clip_size` is `None`).
    ammo: Option<AmmoState>,
    /// Active reload timer state.
    reloading: Option<ReloadState>,
    /// Set when a shot empties the magazine with spare ammo; starts auto-reload once the refire timer elapses
    /// (`AbortRefireShared`, NATIVE_WEAPON_TRIGGER_AMMO.md section 7).
    auto_reload_pending: bool,
    /// `NextFiringPatternIndex` advanced per pellet by `ow_combat::firing::pattern_offset`
    /// (`NATIVE_WEAPON_FIRING.md` section 1.3, UNVERIFIED).
    pattern_index: i32,
    /// `BarrelSpinUpPercent` in `[0.0, 1.0]`, ticked each step by `ow_combat::firing::tick_spin`
    /// (`NATIVE_WEAPON_FIRING.md` section 1.5, UNVERIFIED).
    spin_percent: f64,
    /// True while aiming down sights (Dahl ADS burst uses `dahl_ads_burst_count` when ADS, full-auto `0` on hip-fire;
    /// UNVERIFIED host rule).
    aiming_down_sights: bool,
    /// Consecutive shots fired on a Hyperion reverse-recoil weapon (narrows spread down to ~20% and decays on release;
    /// UNVERIFIED host model).
    hyperion_sustained_shots: u32,
    /// Elapsed idle time since last Hyperion shot for smooth spread recovery.
    hyperion_decay_accum: f64,
    /// Pending Tediore reload-throw request queued by [`Gun::begin_reload`] or empty-mag auto-reload.
    pending_tediore_throw: Option<TedioreThrowRequest>,
    /// Optional explicit override enabling/disabling Hyperion reverse recoil without mutating `stats`.
    hyperion_override: Option<bool>,
    /// Optional explicit override enabling/disabling Tediore reload throw without mutating `stats`.
    tediore_override: Option<bool>,
    /// Enables Vladof automatic spin-up (`0.65x -> 1.15x` over `0.9 s`, UNVERIFIED) when no cooked `SpinUpSpec`
    /// is already enabled on `stats.firing_profile`.
    vladof_spin_up: bool,
    /// Active weapon archetype family (used for deterministic ADS breathing sway evaluation).
    weapon_family: WeaponFamily,
    /// Continuous weapon clock in seconds (wrapped modulo [`ADS_SWAY_TIME_WRAP_S`]) for smooth ADS sway.
    weapon_time_s: f64,
    /// Continuous crouch blend in `0.0..=1.0` (`0.0` standing, `1.0` crouched) for ADS sway damping.
    crouch_factor: f32,
    /// Player accuracy pool (`D_Resourcepools.PlayerPools.AccuracyPool`: min `2°`, max `12°`, `-8°/s` after `0.2 s`).
    accuracy_pool: AccuracyPool,
    /// Native view kick state (`ow_combat::firing::Kick`: linear target decay + `WeaponKickSpeed` chase).
    kick: Kick,
    /// Active weapon kick tuning (`ow_combat::firing::KickData`).
    kick_data: KickData,
    /// Per-shot accuracy impulse in degrees added to `accuracy_pool` and `kick` on each shot (default `2.5°`).
    per_shot_accuracy_impulse: f64,
    /// Current ADS zoom effect in `0.0..=1.0` (`0.0` hip, `1.0` full ADS: pool cone vanishes by `1 - zoom_effect`).
    zoom_effect: f64,
    /// Current controller FOV angle in degrees for `AddWeaponKick` `fov_ratio = tan(cur/2) / tan(def/2)`.
    current_fov_deg: f64,
    /// Reference `DefaultFOV` angle in degrees for `AddWeaponKick` (`BL2_GLOBAL_DEFAULT_FOV_DEG = 70.0`).
    default_fov_deg: f64,
    /// Deterministic shot sequence counter for kick split draws without perturbing `CrtStream::FiringSpread`.
    kick_shot_seq: u64,
    /// `BurstShotAccuracyImpulseScale` applied to shots `1..N-1` inside a multi-round burst (`WillowWeapon.FireAmmunition`,
    /// default `1.0`; cooked Dahl AR `0.30`, Pistol `0.50`, SMG `0.35`, Sniper `0.10`; UNVERIFIED live).
    burst_shot_accuracy_impulse_scale: f64,
    /// `CurrentBurstShotCount` incremented per shot in an active multi-round burst and cleared on burst end/interrupt.
    current_burst_shot_count: i32,
    /// `bAlternativeKickEnabled`: when true (Hyperion cooked `Startup.upk`), view kick scales directly off live
    /// `AccuracyPool.value` (`AlternativeWeaponKick` in `WillowWeapon.FireAmmunition`, UNVERIFIED live).
    alternative_kick_enabled: bool,
    /// Optional explicit override enabling/disabling Jakobs semi-auto (`AutomaticBurstCount = 1`, ignores `BurstInterval`).
    jakobs_semi_auto_override: Option<bool>,
    /// Optional explicit Dahl ADS burst override applied by [`Gun::apply_manufacturer_feel_profile`] (`UNVERIFIED`).
    dahl_ads_burst_override: Option<i32>,
    /// Per-manufacturer reload duration multiplier (`1.0` default; `0.68` Tediore, `1.25` Bandit; `UNVERIFIED`).
    manufacturer_reload_scale: f64,
    /// Per-manufacturer magazine size multiplier (`1.0` default; `1.65` Bandit; `UNVERIFIED`).
    manufacturer_mag_scale: f64,
    /// Active manufacturer feel classification applied via [`Gun::apply_manufacturer_feel_profile`].
    manufacturer_feel: WeaponManufacturerFeel,
    /// Tracks whether the most recent spin-up tick was actively spinning up (for [`Gun::barrel_spin_state`]).
    last_spinning_up: bool,
    /// Rising-edge flag set `true` only on the step a fresh trigger press fails due to empty/insufficient magazine.
    dry_fire_clicked: bool,
    /// Cumulative count of rising-edge dry-fire clicks recorded on this weapon instance.
    dry_fire_click_count: u64,
    /// True while a multi-round burst (e.g. Dahl ADS burst) is waiting out its distinct inter-burst pause.
    in_inter_burst_pause: bool,
}

/// Computes Borderlands 2's `AddWeaponKick` FOV scaling factor
/// `tan(current_fov_rad * 0.5) / tan(default_fov_rad * 0.5)` (`NATIVE_WEAPON_FIRING.md` section 1.6).
pub fn kick_fov_ratio(current_fov_deg: f64, default_fov_deg: f64) -> f64 {
    if !(current_fov_deg.is_finite()
        && default_fov_deg.is_finite()
        && current_fov_deg > 1.0
        && current_fov_deg < 179.0
        && default_fov_deg > 1.0
        && default_fov_deg < 179.0)
    {
        return 1.0;
    }
    let num = tan_f64(current_fov_deg.to_radians() * 0.5);
    let den = tan_f64(default_fov_deg.to_radians() * 0.5);
    if num.is_finite() && den.is_finite() && den > 1e-9 {
        (num / den).clamp(0.05, 4.0)
    } else {
        1.0
    }
}

/// Exact cooked `Startup.upk` Pistol `KickData` (`WeaponKickUp = 1.0`, `WeaponKickDown = 0.1`,
/// `WeaponKickLeft = 1.0`, `WeaponKickRight = 1.0`, `MinimumVerticalPercentage = 0.4`,
/// `MinimumHorizontalPercentage = 0.0`, `WeaponKickSpeed = 15.0`,
/// `WeaponKickRecoveryTime = 0.30`, `WeaponKickZoomMultiplier = 1.4`).
pub const COOKED_PISTOL_KICK_DATA: KickData = KickData {
    up: 1.0,
    down: 0.1,
    left: 1.0,
    right: 1.0,
    min_vertical: 0.4,
    min_horizontal: 0.0,
    speed: 15.0,
    recovery_time: 0.30,
    zoom_multiplier: 1.4,
};

/// Exact cooked Dahl Pistol `PerShotAccuracyImpulse` in degrees (`Startup.upk`).
pub const COOKED_DAHL_PISTOL_IMPULSE_DEG: f64 = 2.5;

/// The refire time counts as up within this much of zero, seconds: an interval that is a whole number of steps
/// (0.25 s at 1/60 s) would otherwise fire one step late on the rounding of the repeated subtraction. A numeric
/// margin, not a game value.
const READY: f64 = 1e-9;

/// A shape of no size: the trace is a ray.
const RAY: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };

/// Safely advances a periodic clock `current` by positive finite `dt` modulo positive `period`, avoiding
/// `Inf % period == NaN` on huge finite `dt` inputs.
fn wrap_time_add(current: f64, dt: f64, period: f64) -> f64 {
    if !(period.is_finite() && period > 0.0) {
        return 0.0;
    }
    let cur = if current.is_finite() { current.rem_euclid(period) } else { 0.0 };
    let inc = if dt.is_finite() && dt > 0.0 { dt.rem_euclid(period) } else { 0.0 };
    (cur + inc).rem_euclid(period)
}

impl Gun {
    pub fn new(stats: Result<WeaponStats, NotYet>) -> Gun {
        let ammo = stats.as_ref().ok().and_then(|s| {
            let clip_size = s.clip_size.filter(|&c| c > 0)?;
            let total = s.initial_total_ammo.map(|t| t.max(0));
            let in_clip = match (s.initial_clip, total) {
                (Some(c), Some(t)) => c.clamp(0, clip_size.min(t)),
                (Some(c), None) => c.clamp(0, clip_size),
                (None, Some(t)) => clip_size.min(t),
                (None, None) => clip_size,
            };
            Some(AmmoState { clip_size, in_clip, total_ammo: total, shot_cost: s.shot_cost })
        });
        let is_hyperion = stats
            .as_ref()
            .is_ok_and(|s| s.firing_profile.quirks.hyperion_reverse_recoil);
        let accuracy_pool = if is_hyperion {
            hyperion_reverse_accuracy_pool()
        } else {
            standard_accuracy_pool()
        };
        Gun {
            stats,
            skill_modifiers: WeaponSkillModifiers::default(),
            cooldown: 0.0,
            held_before: false,
            burst: Burst::default(),
            ammo,
            reloading: None,
            auto_reload_pending: false,
            pattern_index: 0,
            spin_percent: 0.0,
            aiming_down_sights: false,
            hyperion_sustained_shots: 0,
            hyperion_decay_accum: 0.0,
            pending_tediore_throw: None,
            hyperion_override: None,
            tediore_override: None,
            vladof_spin_up: false,
            weapon_family: WeaponFamily::Pistol,
            weapon_time_s: 0.0,
            crouch_factor: 0.0,
            accuracy_pool,
            kick: Kick::default(),
            kick_data: COOKED_PISTOL_KICK_DATA,
            per_shot_accuracy_impulse: COOKED_DAHL_PISTOL_IMPULSE_DEG,
            zoom_effect: 0.0,
            current_fov_deg: f64::from(BL2_GLOBAL_DEFAULT_FOV_DEG),
            default_fov_deg: f64::from(BL2_GLOBAL_DEFAULT_FOV_DEG),
            kick_shot_seq: 0,
            burst_shot_accuracy_impulse_scale: 1.0,
            current_burst_shot_count: 0,
            alternative_kick_enabled: false,
            jakobs_semi_auto_override: None,
            dahl_ads_burst_override: None,
            manufacturer_reload_scale: 1.0,
            manufacturer_mag_scale: 1.0,
            manufacturer_feel: WeaponManufacturerFeel::Standard,
            last_spinning_up: false,
            dry_fire_clicked: false,
            dry_fire_click_count: 0,
            in_inter_burst_pause: false,
        }
    }

    pub fn stats(&self) -> &Result<WeaponStats, NotYet> {
        &self.stats
    }

    /// Currently active [`WeaponSkillModifiers`] applied to this weapon (default: all `1.0`).
    pub fn skill_modifiers(&self) -> WeaponSkillModifiers {
        self.skill_modifiers
    }

    /// Updates live [`WeaponSkillModifiers`] on this weapon (sanitizing finite bounds and scaling effective magazine
    /// capacity cleanly from `stats.clip_size * manufacturer_mag_scale * skill_modifiers.mag_size_mult`, clamping
    /// `in_clip` if reduced on respec; **UNVERIFIED**).
    pub fn set_skill_modifiers(&mut self, mods: WeaponSkillModifiers) {
        let sanitized = mods.sanitized();
        self.skill_modifiers = sanitized;
        if let (Ok(stats), Some(ammo)) = (&self.stats, self.ammo.as_mut())
            && let Some(base_clip) = stats.clip_size.filter(|&c| c > 0)
        {
            let mfr_mag = if self.manufacturer_mag_scale.is_finite() && self.manufacturer_mag_scale > 0.0 {
                self.manufacturer_mag_scale
            } else {
                1.0
            };
            let combined_mult = mfr_mag * f64::from(sanitized.mag_size_mult);
            let new_clip = if (combined_mult - 1.0).abs() > 1e-6 {
                (f64::from(base_clip) * combined_mult)
                    .round()
                    .clamp(1.0, f64::from(i32::MAX)) as i32
            } else {
                base_clip
            };
            ammo.clip_size = new_clip;
            if ammo.in_clip > new_clip {
                ammo.in_clip = new_clip;
            }
        }
    }

    /// Per-projectile damage scaled by [`WeaponSkillModifiers::gun_damage_mult`] (unchanged when `1.0`).
    pub fn effective_damage(&self) -> Result<f64, NotYet> {
        let dmg_mult = f64::from(self.skill_modifiers.gun_damage_mult);
        self.stats
            .as_ref()
            .map(|s| {
                let raw = if (dmg_mult - 1.0).abs() > 1e-6 {
                    s.damage * dmg_mult
                } else {
                    s.damage
                };
                if raw.is_finite() && raw >= 0.0 { raw } else { 0.0 }
            })
            .map_err(Clone::clone)
    }

    /// Manufacturer elemental status proc chance bonus multiplier (`1.30` for Maliwan, `1.0` otherwise;
    /// `UNVERIFIED` host tuning).
    pub const fn manufacturer_status_chance_scale(&self) -> f64 {
        match self.manufacturer_feel {
            WeaponManufacturerFeel::Maliwan => MALIWAN_STATUS_PROC_BONUS_SCALE,
            _ => 1.0,
        }
    }

    /// Manufacturer innate critical hit damage multiplier bonus (`1.25` for Jakobs, `1.0` otherwise;
    /// `UNVERIFIED` host tuning).
    pub const fn manufacturer_crit_bonus_mult(&self) -> f64 {
        match self.manufacturer_feel {
            WeaponManufacturerFeel::Jakobs => JAKOBS_INNATE_CRIT_BONUS_MULT,
            _ => 1.0,
        }
    }

    /// Effective critical hit multiplier combining `base_crit_mult`, manufacturer innate crit bonus (Jakobs),
    /// and [`WeaponSkillModifiers::crit_damage_mult`] (NaN/Inf/negative-safe; `UNVERIFIED` host tuning).
    pub fn effective_crit_multiplier(&self, base_crit_mult: f64) -> f64 {
        let base = if base_crit_mult.is_finite() && base_crit_mult > 0.0 {
            base_crit_mult
        } else {
            2.0
        };
        let skill = f64::from(self.skill_modifiers.crit_damage_mult);
        let out = base * self.manufacturer_crit_bonus_mult() * if skill.is_finite() && skill > 0.0 { skill } else { 1.0 };
        if out.is_finite() && out >= 0.0 { out } else { 0.0 }
    }

    /// Manufacturer innate elemental splash damage bonus multiplier (`1.20` for Maliwan, `1.0` otherwise;
    /// `UNVERIFIED` host tuning).
    pub const fn manufacturer_elemental_splash_bonus_scale(&self) -> f64 {
        match self.manufacturer_feel {
            WeaponManufacturerFeel::Maliwan => MALIWAN_ELEMENTAL_SPLASH_BONUS,
            _ => 1.0,
        }
    }

    /// Computes effective elemental splash damage for `base_damage` using this weapon's sanitized `impact_splash`
    /// and [`Self::manufacturer_elemental_splash_bonus_scale`] (returns `0.0` when non-elemental splash is absent
    /// or `base_damage` is non-finite/negative; `UNVERIFIED` host rule).
    pub fn effective_maliwan_splash_damage(&self, base_damage: f64) -> f64 {
        if !(base_damage.is_finite() && base_damage >= 0.0) {
            return 0.0;
        }
        let profile = self.effective_firing_profile();
        let Some(splash) = profile.impact_splash.and_then(SplashSpec::sanitized) else {
            return 0.0;
        };
        if !splash.element.has_status_effect() {
            return 0.0;
        }
        let out = base_damage * splash.damage_scale * self.manufacturer_elemental_splash_bonus_scale();
        if out.is_finite() && out >= 0.0 { out } else { 0.0 }
    }

    /// Returns a [`TorgueGyrojetDescriptor`] when this weapon's effective firing profile is an accelerating
    /// explosive gyrojet/rocket (`UNVERIFIED` host descriptor).
    pub fn torgue_gyrojet_descriptor(&self) -> Option<TorgueGyrojetDescriptor> {
        self.effective_firing_profile().torgue_gyrojet_descriptor()
    }

    /// Effective elemental status proc chance in `[0.0, 1.0]` combining the weapon's [`StatusEffectSpec`],
    /// Maliwan manufacturer proc bonus ([`Self::manufacturer_status_chance_scale`]), and
    /// [`WeaponSkillModifiers::elemental_chance_mult`] (`UNVERIFIED` host rule).
    pub fn effective_elemental_status_chance(&self, level_scale: f64, radius_scale: f64) -> f64 {
        let Ok(stats) = &self.stats else {
            return 0.0;
        };
        let Some(status) = stats.firing_profile.status else {
            return 0.0;
        };
        let eff_radius = if status.element == DamageElement::Slag { 1.0 } else { radius_scale };
        let base = status.effective_chance(level_scale, eff_radius);
        let mult = f64::from(self.skill_modifiers.elemental_chance_mult) * self.manufacturer_status_chance_scale();
        if base.is_finite() && base > 0.0 && mult.is_finite() && mult > 0.0 {
            (base * mult).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Evaluates full native elemental status proc chance (`NATIVE_WEAPON_FIRING.md` section 4.2,
    /// `NATIVE_WEAPON_TRIGGER_AMMO.md` section 8; UNVERIFIED live) combining this weapon's [`StatusEffectSpec`],
    /// live fire interval (`effective_fire_interval_seconds()`), [`WeaponSkillModifiers::elemental_chance_mult`],
    /// target/level/radius modifiers, and Slag's `bNoStatusEffectChanceFalloff = true`.
    #[allow(clippy::too_many_arguments)]
    pub fn effective_elemental_status_chance_full(
        &self,
        target_modifier: f64,
        weapon_base_modifier: f64,
        weapon_chance_modifier: f64,
        type_base_fire_interval: f64,
        short_interval_power: f64,
        long_interval_power: f64,
        instigator_level: i32,
        target_level: i32,
        level_scale_rows: &[LevelChanceScale],
        radius_scale: f64,
        instigator_element_modifier: f64,
    ) -> f64 {
        let Ok(stats) = &self.stats else {
            return 0.0;
        };
        let Some(status) = stats.firing_profile.status else {
            return 0.0;
        };
        let factors = StatusProcFactors {
            base_chance_percent: status.base_chance * 100.0,
            target_modifier,
            friendly_modifier: 1.0,
            weapon_base_modifier,
            weapon_chance_modifier,
            current_fire_interval: self.effective_fire_interval_seconds(),
            type_base_fire_interval,
            short_interval_power,
            long_interval_power,
            instigator_level,
            target_level,
            level_scale_rows,
            radius_scale,
            no_radius_chance_falloff: status.element == DamageElement::Slag,
            instigator_all_modifier: f64::from(self.skill_modifiers.elemental_chance_mult),
            instigator_element_modifier,
            element: status.element,
        };
        evaluate_full_status_chance(&factors)
    }

    /// Number of listed projectiles fired per shot, clamped to `1..=MAX_HOST_PELLETS`.
    pub fn listed_pellet_count(&self) -> usize {
        self.stats.as_ref().map_or(1, WeaponStats::listed_pellet_count)
    }

    /// Per-pellet base damage plus a flat Amp Shield bonus split evenly across [`Self::listed_pellet_count`]
    /// following Borderlands 2's verified per-pellet flat-addition split rule (`WEAPON_PROJECTILES.md` section 3
    /// row "Per-pellet damage"; `amp_bonus_total / pellet_count` per pellet so total Amp across all pellets == `1x`).
    pub fn effective_pellet_damage_with_amp(&self, amp_bonus_total: f64) -> Result<f64, NotYet> {
        let base_damage = self.effective_damage()?;
        let per_pellet_amp = amp_bonus_per_pellet(amp_bonus_total, self.listed_pellet_count());
        Ok(base_damage + per_pellet_amp)
    }

    /// Computes effective single-pellet damage against `surface` with optional Slag amplification (`2.0x` on
    /// non-Slag elements) and critical hit scaling (`base_crit_mult * skill_modifiers.crit_damage_mult`;
    /// `UNVERIFIED` host rule).
    pub fn compute_shot_damage_against(
        &self,
        surface: DefenseSurface,
        target_is_slagged: bool,
        is_crit: bool,
        base_crit_mult: f64,
    ) -> Result<f64, NotYet> {
        self.compute_shot_damage_with_amp(surface, target_is_slagged, is_crit, base_crit_mult, 0.0)
    }

    /// Computes effective single-pellet damage against `surface` after applying Borderlands 2's per-pellet Amp
    /// Shield flat-bonus split (`amp_bonus_total / listed_pellet_count` per pellet) alongside elemental, Slag,
    /// and critical hit scaling (`UNVERIFIED` host elemental/crit wiring; per-pellet flat split confirmed live).
    pub fn compute_shot_damage_with_amp(
        &self,
        surface: DefenseSurface,
        target_is_slagged: bool,
        is_crit: bool,
        base_crit_mult: f64,
        amp_bonus_total: f64,
    ) -> Result<f64, NotYet> {
        let base_damage = self.effective_pellet_damage_with_amp(amp_bonus_total)?;
        let element = self
            .stats
            .as_ref()
            .map(|s| ElementalType::from_damage_element(s.firing_profile.element))
            .unwrap_or(ElementalType::NonElemental);
        let crit_mult = if is_crit {
            let clean_base = if base_crit_mult.is_finite() && base_crit_mult > 0.0 {
                base_crit_mult
            } else {
                2.0
            };
            Some(clean_base * f64::from(self.skill_modifiers.crit_damage_mult))
        } else {
            None
        };
        Ok(compute_elemental_damage(
            base_damage,
            element,
            surface,
            target_is_slagged,
            crit_mult,
        ))
    }

    /// Effective [`WeaponFiringProfile`] with manufacturer projectile defaults (Torgue gyrojet & Maliwan elemental
    /// splash when a synthetic weapon lacks an explicit cooked projectile mode), [`WeaponSkillModifiers::projectile_speed_mult`],
    /// and strict finite bounds sanitization (**UNVERIFIED**).
    pub fn effective_firing_profile(&self) -> WeaponFiringProfile {
        let mut profile = self
            .stats
            .as_ref()
            .map(|s| s.firing_profile.clone())
            .unwrap_or_else(|_| WeaponFiringProfile::default_hitscan());
        if self.manufacturer_feel == WeaponManufacturerFeel::Torgue
            && profile.fire_kind == WeaponFireKind::InstantHit
        {
            match self.weapon_family {
                WeaponFamily::Launcher => {
                    profile.fire_kind = WeaponFireKind::RocketProjectile;
                    profile.speed_uu_s = crate::projectiles::COOKED_TORGUE_ROCKET_SPEED_UU_S;
                    profile.element = DamageElement::Explosive;
                    if profile.impact_splash.is_none() {
                        profile.impact_splash = Some(SplashSpec {
                            radius: 300.0,
                            damage_scale: 1.0,
                            full_damage: false,
                            falloff: crate::projectiles::EXPLOSIVE_FALLOFF,
                            momentum: crate::projectiles::COOKED_ROCKET_SPLASH_MOMENTUM,
                            element: DamageElement::Explosive,
                        });
                    }
                }
                WeaponFamily::Pistol => {
                    let gyro = WeaponFiringProfile::torgue_gyrojet(
                        crate::projectiles::COOKED_TORGUE_PISTOL_GYROJET_SPEED_UU_S,
                        crate::projectiles::COOKED_TORGUE_PISTOL_AIR_FRICTION,
                        120.0,
                        0.85,
                    );
                    profile.fire_kind = gyro.fire_kind;
                    profile.speed_uu_s = gyro.speed_uu_s;
                    profile.air_friction = gyro.air_friction;
                    profile.element = gyro.element;
                    if profile.impact_splash.is_none() {
                        profile.impact_splash = gyro.impact_splash;
                    }
                }
                WeaponFamily::Shotgun => {
                    let gyro = WeaponFiringProfile::torgue_gyrojet(
                        crate::projectiles::COOKED_TORGUE_SHOTGUN_GYROJET_SPEED_UU_S,
                        crate::projectiles::COOKED_TORGUE_SHOTGUN_AIR_FRICTION,
                        140.0,
                        0.85,
                    );
                    profile.fire_kind = gyro.fire_kind;
                    profile.speed_uu_s = gyro.speed_uu_s;
                    profile.air_friction = gyro.air_friction;
                    profile.element = gyro.element;
                    if profile.impact_splash.is_none() {
                        profile.impact_splash = gyro.impact_splash;
                    }
                }
                WeaponFamily::AssaultRifle | WeaponFamily::Smg | WeaponFamily::SniperRifle => {
                    let gyro = WeaponFiringProfile::torgue_gyrojet(
                        crate::projectiles::COOKED_TORGUE_AR_GYROJET_SPEED_UU_S,
                        crate::projectiles::COOKED_TORGUE_AR_AIR_FRICTION,
                        100.0,
                        1.0,
                    );
                    profile.fire_kind = gyro.fire_kind;
                    profile.speed_uu_s = gyro.speed_uu_s;
                    profile.air_friction = gyro.air_friction;
                    profile.element = gyro.element;
                    if profile.impact_splash.is_none() {
                        profile.impact_splash = gyro.impact_splash;
                    }
                }
            }
        } else if self.manufacturer_feel == WeaponManufacturerFeel::Maliwan
            && profile.element.has_status_effect()
            && profile.impact_splash.is_none()
        {
            let (radius, scale) = match self.weapon_family {
                WeaponFamily::Pistol => (MALIWAN_PISTOL_IMPACT_SPLASH_RADIUS_UU, MALIWAN_PISTOL_IMPACT_SPLASH_SCALE),
                _ => (96.0, 0.50),
            };
            profile.impact_splash = Some(SplashSpec {
                radius,
                damage_scale: scale,
                full_damage: true,
                falloff: ow_combat::firing::Falloff::default(),
                momentum: 0.0,
                element: profile.element,
            });
            if profile.fire_kind == WeaponFireKind::InstantHit {
                profile.fire_kind = WeaponFireKind::LightBullet;
                profile.speed_uu_s = crate::weapon_firing_data::DEFAULT_LIGHT_BULLET_SPEED_UU_S;
            }
        }
        let speed_mult = f64::from(self.skill_modifiers.projectile_speed_mult);
        if (speed_mult - 1.0).abs() > 1e-6 {
            let base_speed = if profile.speed_uu_s.is_finite() && profile.speed_uu_s > 0.0 {
                profile.speed_uu_s
            } else if profile.fire_kind == WeaponFireKind::RocketProjectile {
                crate::weapon_firing_data::DEFAULT_ROCKET_SPEED_UU_S
            } else {
                crate::weapon_firing_data::DEFAULT_LIGHT_BULLET_SPEED_UU_S
            };
            profile.speed_uu_s = (base_speed * speed_mult).min(crate::projectiles::MAX_PROJECTILE_SPEED_UU_S);
        }
        profile.sanitized()
    }

    pub fn ammo(&self) -> Option<AmmoState> {
        self.ammo
    }

    /// Updates the current magazine count (clamped to `0..=clip_size`) and optional finite reserve ammo in place,
    /// used to keep inactive loadout slots synchronized with live ammo tracking when switching weapons (lane G4).
    pub fn sync_ammo(&mut self, in_clip: i32, total_ammo: Option<i32>) {
        if let Some(ammo) = self.ammo.as_mut() {
            ammo.in_clip = in_clip.clamp(0, ammo.clip_size);
            if let Some(total) = total_ammo {
                ammo.total_ammo = Some(total.max(0));
            }
        }
    }

    pub fn reload_state(&self) -> Option<ReloadState> {
        self.reloading
    }

    pub fn is_reloading(&self) -> bool {
        self.reloading.is_some()
    }

    pub fn burst(&self) -> Burst {
        self.burst
    }

    pub fn pattern_index(&self) -> i32 {
        self.pattern_index
    }

    pub fn spin_percent(&self) -> f64 {
        self.spin_percent
    }

    /// Current discrete barrel spin-up state (`Idle`, `SpinningUp`, `FullySpunUp`, `SpinningDown`;
    /// `NATIVE_WEAPON_FIRING.md` section 1.5, UNVERIFIED live).
    pub fn barrel_spin_state(&self) -> BarrelSpinState {
        let pct = if self.spin_percent.is_finite() {
            self.spin_percent.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if pct <= 1e-9 {
            BarrelSpinState::Idle
        } else if pct >= 1.0 - 1e-9 {
            BarrelSpinState::FullySpunUp
        } else if self.last_spinning_up {
            BarrelSpinState::SpinningUp
        } else {
            BarrelSpinState::SpinningDown
        }
    }

    pub fn aiming_down_sights(&self) -> bool {
        self.aiming_down_sights
    }

    /// Updates ADS stance (`ClientStartZoom` / `ClientStopZoom`).
    ///
    /// When exiting ADS (`true -> false`) mid-burst on a weapon whose ADS burst mode differs from hipfire (e.g.
    /// Dahl `ZoomWeaponAttributeEffects` removing zoomed `AutomaticBurstCount` on `RemoveAllZoomWeaponAttributeEffects`),
    /// cleanly stops the owed ADS burst so no leftover burst rounds fire after unzooming (script-read, UNVERIFIED live).
    pub fn set_aiming_down_sights(&mut self, ads: bool) {
        let was_ads = self.aiming_down_sights;
        if was_ads && !ads {
            let ads_burst = self.effective_burst_count();
            self.aiming_down_sights = false;
            self.zoom_effect = 0.0;
            let hip_burst = self.effective_burst_count();
            if ads_burst > 1 && hip_burst != ads_burst {
                self.current_burst_shot_count = 0;
                self.in_inter_burst_pause = false;
                if hip_burst == 0 {
                    // Hipfire is full-auto: drop any owed ADS burst rounds and clear `done` so full-auto hipfire
                    // is never wedged if the player un-ADSs mid-burst or right after a burst while holding fire.
                    self.burst.reset();
                } else if self.burst.active() {
                    // Hipfire is semi-auto (e.g. Dahl pistol/sniper): stop burst until next trigger press.
                    self.burst.interrupt();
                }
            }
            return;
        }
        self.aiming_down_sights = ads;
        self.zoom_effect = if ads { 1.0 } else { 0.0 };
    }

    /// Synchronizes both discrete ADS stance and smooth continuous `blend_01` (`0.0..=1.0`, e.g. from
    /// [`AdsState::zoom_effect`]) without snapping `zoom_effect` to binary `0.0` / `1.0` (`UNVERIFIED`).
    pub fn sync_ads_blend(&mut self, aiming: bool, blend_01: f32) {
        if self.aiming_down_sights != aiming {
            self.set_aiming_down_sights(aiming);
        }
        if blend_01.is_finite() {
            self.zoom_effect = f64::from(blend_01.clamp(0.0, 1.0));
        }
    }

    /// True ONLY on the single simulation step where the trigger transitioned `false -> true` on an empty or
    /// insufficient magazine while not reloading (zero held-trigger spam; `UNVERIFIED` host edge detector).
    pub const fn dry_fire_clicked(&self) -> bool {
        self.dry_fire_clicked
    }

    /// Cumulative count of rising-edge dry-fire clicks recorded on this weapon.
    pub const fn dry_fire_click_count(&self) -> u64 {
        self.dry_fire_click_count
    }

    /// True while a multi-round burst (e.g. Dahl ADS burst) is waiting out its distinct inter-burst pause.
    pub const fn is_in_burst_pause(&self) -> bool {
        self.in_inter_burst_pause
    }

    /// Builds a finite, bounds-clamped [`ReticleFeedbackState`] reflecting this weapon's live crosshair spread,
    /// ADS blend, recoil pitch/yaw kick, dry-fire edge click, Hyperion stabilization, Vladof spin, and burst pause
    /// (`UNVERIFIED` host feedback snapshot).
    pub fn reticle_feedback(&self) -> ReticleFeedbackState {
        let (pitch_deg, yaw_deg) = self.current_kick_degrees();
        let ads_blend = if self.zoom_effect.is_finite() {
            self.zoom_effect.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        ReticleFeedbackState {
            spread_degrees: self.effective_total_spread_degrees(),
            base_spread_degrees: self.effective_spread_degrees(),
            bloom_degrees: self.bloom_degrees(),
            ads_blend,
            recoil_pitch_deg: pitch_deg,
            recoil_yaw_deg: yaw_deg,
            dry_fire_clicked: self.dry_fire_clicked,
            manufacturer: self.manufacturer_feel,
            hyperion_stabilization: self.hyperion_stabilization(),
            barrel_spin_percent: if self.spin_percent.is_finite() {
                self.spin_percent.clamp(0.0, 1.0)
            } else {
                0.0
            },
            in_burst_pause: self.in_inter_burst_pause,
        }
        .sanitized()
    }

    /// Builds a finite, bounds-clamped [`ReticleFeedbackState`] combining live weapon spread/kick/dry-fire state
    /// with an external smooth [`AdsState`] (`UNVERIFIED` host feedback snapshot).
    pub fn reticle_feedback_with_ads(&self, ads: &AdsState) -> ReticleFeedbackState {
        let ads_blend = ads.zoom_effect();
        let zoom_keep = f64::from((1.0 - ads_blend).clamp(0.0, 1.0));
        let base_spread = self.effective_spread_degrees();
        let bloom = self.bloom_degrees();
        let (pitch_deg, yaw_deg) = self.current_kick_degrees();
        ReticleFeedbackState {
            spread_degrees: base_spread + bloom * zoom_keep,
            base_spread_degrees: base_spread,
            bloom_degrees: bloom,
            ads_blend,
            recoil_pitch_deg: pitch_deg,
            recoil_yaw_deg: yaw_deg,
            dry_fire_clicked: self.dry_fire_clicked,
            manufacturer: self.manufacturer_feel,
            hyperion_stabilization: self.hyperion_stabilization(),
            barrel_spin_percent: if self.spin_percent.is_finite() {
                self.spin_percent.clamp(0.0, 1.0)
            } else {
                0.0
            },
            in_burst_pause: self.in_inter_burst_pause,
        }
        .sanitized()
    }

    /// Configures `AccuracyPool` bounds and recovery rate/delay (`AccuracyMinValue`, `AccuracyMaxValue`,
    /// `AccuracyRecoveryRate`, `AccuracyRecoveryDelay`) and resets pool value cleanly.
    pub fn configure_accuracy_pool(
        &mut self,
        min_value: f64,
        max_value: f64,
        recovery_rate: f64,
        recovery_delay: f64,
        start_at_max: bool,
    ) {
        if !(min_value.is_finite()
            && max_value.is_finite()
            && recovery_rate.is_finite()
            && recovery_delay.is_finite())
        {
            return;
        }
        let (lo, hi) = if min_value <= max_value {
            (min_value.max(0.0), max_value.max(0.0))
        } else {
            (max_value.max(0.0), min_value.max(0.0))
        };
        self.accuracy_pool.min_value = lo;
        self.accuracy_pool.max_value = hi;
        self.accuracy_pool.idle_rate = recovery_rate;
        self.accuracy_pool.idle_delay = recovery_delay.max(0.0);
        self.accuracy_pool.reset(start_at_max);
    }

    /// Current `BurstShotAccuracyImpulseScale` applied to shots `1..N-1` inside an `N`-round burst
    /// (`WillowWeapon.FireAmmunition`, default `1.0`; UNVERIFIED live).
    pub fn burst_shot_accuracy_impulse_scale(&self) -> f64 {
        self.burst_shot_accuracy_impulse_scale
    }

    /// Sets `BurstShotAccuracyImpulseScale` (`WillowWeapon.FireAmmunition`, clamped to finite `>= 0.0`).
    pub fn set_burst_shot_accuracy_impulse_scale(&mut self, scale: f64) {
        if scale.is_finite() && scale >= 0.0 {
            self.burst_shot_accuracy_impulse_scale = scale;
        }
    }

    /// Current `CurrentBurstShotCount` inside an active multi-round burst (`0` when idle or between bursts).
    pub fn current_burst_shot_count(&self) -> i32 {
        self.current_burst_shot_count
    }

    /// True when Hyperion `bAlternativeKickEnabled` (`AlternativeWeaponKick` driven directly by `AccuracyPool.value`)
    /// is active (`WillowWeapon.FireAmmunition`, `Startup.upk`; UNVERIFIED live).
    pub fn is_alternative_kick_enabled(&self) -> bool {
        self.alternative_kick_enabled
    }

    /// Enables or disables Hyperion `bAlternativeKickEnabled` (`AlternativeWeaponKick` reading `AccuracyPool.value`).
    pub fn set_alternative_kick_enabled(&mut self, enabled: bool) {
        self.alternative_kick_enabled = enabled;
    }

    /// True when Jakobs semi-auto ("fires as fast as you pull the trigger": `AutomaticBurstCount = 1`, ignores
    /// `BurstInterval`) is active on this gun.
    pub fn is_jakobs_semi_auto(&self) -> bool {
        self.jakobs_semi_auto_override.unwrap_or_else(|| {
            self.stats
                .as_ref()
                .is_ok_and(|s| s.firing_profile.quirks.jakobs_semi_auto)
        })
    }

    /// Explicitly enables or disables Jakobs semi-auto trigger gating on this gun without mutating `stats`.
    pub fn set_jakobs_semi_auto(&mut self, enabled: bool) {
        self.jakobs_semi_auto_override = Some(enabled);
    }

    /// Read-only access to the weapon's live [`AccuracyPool`] (`ow_combat::firing::AccuracyPool`).
    pub fn accuracy_pool(&self) -> &AccuracyPool {
        &self.accuracy_pool
    }

    /// Mutable access to the weapon's [`AccuracyPool`] for applying weapon-type external accuracy slot scales.
    pub fn accuracy_pool_mut(&mut self) -> &mut AccuracyPool {
        &mut self.accuracy_pool
    }

    /// Read-only access to the weapon's live [`Kick`] state (`ow_combat::firing::Kick`).
    pub fn kick(&self) -> &Kick {
        &self.kick
    }

    /// Active [`KickData`] parameters (`WeaponKickSpeed`, `WeaponKickRecoveryTime`, directional weights).
    pub fn kick_data(&self) -> &KickData {
        &self.kick_data
    }

    /// Configures per-weapon [`KickData`] parameters.
    pub fn set_kick_data(&mut self, data: KickData) {
        self.kick_data = data;
    }

    /// Sets `PerShotAccuracyImpulse` in degrees (non-finite inputs ignored).
    pub fn set_per_shot_accuracy_impulse(&mut self, impulse_deg: f64) {
        if impulse_deg.is_finite() {
            self.per_shot_accuracy_impulse = impulse_deg;
        }
    }

    /// Updates continuous `ZoomEffect` in `0.0..=1.0` (`0.0` hip, `1.0` fully zoomed where accuracy pool cone vanishes).
    pub fn set_zoom_effect(&mut self, zoom_effect: f64) {
        if zoom_effect.is_finite() {
            self.zoom_effect = zoom_effect.clamp(0.0, 1.0);
        }
    }

    /// Updates `(current_fov_deg, default_fov_deg)` used to compute `AddWeaponKick`'s exact
    /// `fov_ratio = tan(current_fov_rad * 0.5) / tan(default_fov_rad * 0.5)` (`NATIVE_WEAPON_FIRING.md` section 1.6).
    pub fn set_fov_deg(&mut self, current_fov_deg: f64, default_fov_deg: f64) {
        if current_fov_deg.is_finite() && current_fov_deg > 1.0 && current_fov_deg < 179.0 {
            self.current_fov_deg = current_fov_deg;
        }
        if default_fov_deg.is_finite() && default_fov_deg > 1.0 && default_fov_deg < 179.0 {
            self.default_fov_deg = default_fov_deg;
        }
    }

    /// Current `AddWeaponKick` FOV scale `tan(current_fov_rad * 0.5) / tan(default_fov_rad * 0.5)`.
    pub fn kick_fov_ratio(&self) -> f64 {
        kick_fov_ratio(self.current_fov_deg, self.default_fov_deg)
    }

    /// Advances [`AccuracyPool`], [`Kick`], and continuous ADS sway time by `dt` seconds without advancing trigger
    /// cooldowns.
    pub fn tick_accuracy_and_kick(&mut self, dt: f64) {
        if dt.is_finite() && dt > 0.0 {
            self.weapon_time_s = wrap_time_add(self.weapon_time_s, dt, ADS_SWAY_TIME_WRAP_S);
        }
        self.accuracy_pool.tick(dt);
        self.kick.tick(dt, &self.kick_data);
    }

    /// Computes one shot's accuracy-pool aim offset in rotator units (`ow_combat::firing::accuracy_offset`, vanishing
    /// at full ADS by `1.0 - zoom_effect`).
    pub fn accuracy_pool_offset(&self, r1: f64, r2: f64) -> Offset {
        accuracy_offset(self.accuracy_pool.value, self.zoom_effect, r1, r2)
    }

    /// Current view kick `(pitch_deg, yaw_deg)` converted from rotator units (`182.0444` ru/deg).
    pub fn current_kick_degrees(&self) -> (f64, f64) {
        (
            self.kick.current_pitch * (360.0 / 65536.0),
            self.kick.current_yaw * (360.0 / 65536.0),
        )
    }

    /// Active weapon archetype family used for deterministic ADS breathing sway evaluation.
    pub const fn weapon_family(&self) -> WeaponFamily {
        self.weapon_family
    }

    /// Updates the weapon archetype family used for ADS breathing sway evaluation.
    pub fn set_weapon_family(&mut self, family: WeaponFamily) {
        self.weapon_family = family;
    }

    /// Sets continuous crouch blend in `0.0..=1.0` (`0.0` standing, `1.0` crouched) for ADS sway damping.
    pub fn set_crouch_factor(&mut self, crouch_factor: f32) {
        self.crouch_factor = if crouch_factor.is_finite() {
            crouch_factor.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Sets binary crouched stance for ADS sway damping (`true` -> `1.0`, `false` -> `0.0`).
    pub fn set_crouched(&mut self, crouched: bool) {
        self.crouch_factor = if crouched { 1.0 } else { 0.0 };
    }

    /// Smooth deterministic ADS breathing sway `(yaw_rad, pitch_rad)` driven by continuous weapon time,
    /// scaled by `zoom_effect` (`0.0` at hipfire) and `crouch_factor` (`UNVERIFIED` host feel).
    pub fn ads_sway_offsets_rad(&self) -> (f32, f32) {
        self.ads_sway_offsets_rad_with_crouch(self.crouch_factor)
    }

    /// Smooth deterministic ADS breathing sway `(yaw_rad, pitch_rad)` with an explicit `crouch_factor` in
    /// `0.0..=1.0` (`UNVERIFIED` host feel).
    pub fn ads_sway_offsets_rad_with_crouch(&self, crouch_factor: f32) -> (f32, f32) {
        let blend = if self.zoom_effect.is_finite() {
            self.zoom_effect.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        evaluate_ads_sway_rad(self.weapon_family, blend, self.weapon_time_s, crouch_factor)
    }

    pub fn hyperion_sustained_shots(&self) -> u32 {
        self.hyperion_sustained_shots
    }

    /// True when Hyperion reverse-recoil accuracy stabilization is active on this gun.
    pub fn is_hyperion_reverse_recoil(&self) -> bool {
        self.hyperion_override.unwrap_or_else(|| {
            self.stats
                .as_ref()
                .is_ok_and(|s| s.firing_profile.quirks.hyperion_reverse_recoil)
        })
    }

    /// Explicitly enables or disables Hyperion reverse-recoil stabilization on this gun (idempotent when unchanged;
    /// reconfigures `accuracy_pool` direction and resting value when switching modes; `UNVERIFIED` curve).
    pub fn set_hyperion_reverse_recoil(&mut self, enabled: bool) {
        let was = self.is_hyperion_reverse_recoil();
        self.hyperion_override = Some(enabled);
        if was != enabled {
            self.hyperion_sustained_shots = 0;
            self.hyperion_decay_accum = 0.0;
            self.accuracy_pool = if enabled {
                hyperion_reverse_accuracy_pool()
            } else {
                standard_accuracy_pool()
            };
        }
    }

    /// Effective continuous Hyperion sustained-shot count in `0.0..=HYPERION_RAMP_SHOTS`: exact integer shot count
    /// while firing (`decay_accum == 0.0`), and smoothly decaying at `1 / HYPERION_DECAY_STEP_S` shots/s on stop so
    /// relaxation is smooth and framerate-consistent across 60/144/240 Hz (`UNVERIFIED` host curve).
    fn hyperion_effective_shots(&self) -> f64 {
        if !self.is_hyperion_reverse_recoil() || self.hyperion_sustained_shots == 0 {
            return 0.0;
        }
        let frac = if self.hyperion_decay_accum.is_finite() && self.hyperion_decay_accum > 0.0 {
            (self.hyperion_decay_accum / HYPERION_DECAY_STEP_S).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (f64::from(self.hyperion_sustained_shots) - frac).clamp(0.0, HYPERION_RAMP_SHOTS)
    }

    /// Normalized Hyperion stabilization progress in `0.0..=1.0` (`0.0` initial wide bloom, `1.0` fully stabilized).
    pub fn hyperion_stabilization(&self) -> f64 {
        if !self.is_hyperion_reverse_recoil() {
            return 0.0;
        }
        (self.hyperion_effective_shots() / HYPERION_RAMP_SHOTS).clamp(0.0, 1.0)
    }

    /// Laser-tight minimum spread floor (`base * HYPERION_MIN_SPREAD_SCALE`) for a Hyperion reverse-recoil weapon
    /// (returns `base` for non-Hyperion weapons; `UNVERIFIED` host curve).
    pub fn hyperion_min_spread_degrees(&self) -> f64 {
        let Ok(stats) = &self.stats else {
            return 0.0;
        };
        let base = if stats.spread_degrees.is_finite() && stats.spread_degrees > 0.0 {
            stats.spread_degrees
        } else {
            0.0
        };
        if self.is_hyperion_reverse_recoil() {
            base * HYPERION_MIN_SPREAD_SCALE
        } else {
            base
        }
    }

    /// Current dynamic bloom in degrees above `accuracy_pool.min_value` (`(value - min_value).max(0.0)`).
    ///
    /// For Hyperion reverse-recoil weapons, starts wide (`max_value - min_value = 10°`) and narrows monotonically
    /// toward `0°` on consecutive shots before recovering on pause; for non-Hyperion weapons, starts at `0°` and
    /// blooms outward on sustained fire (`UNVERIFIED` host curve).
    pub fn bloom_degrees(&self) -> f64 {
        let val = if self.accuracy_pool.value.is_finite() {
            self.accuracy_pool.value
        } else {
            self.accuracy_pool.min_value
        };
        let min = if self.accuracy_pool.min_value.is_finite() {
            self.accuracy_pool.min_value
        } else {
            0.0
        };
        (val - min).max(0.0)
    }

    /// Combined effective spread in degrees (`effective_spread_degrees() + bloom_degrees() * (1.0 - zoom_effect)`).
    ///
    /// Strictly tightens on sustained fire for Hyperion weapons (from wide initial bloom down toward
    /// [`Self::hyperion_min_spread_degrees`]) and widens outward for non-Hyperion weapons (`UNVERIFIED` host curve).
    pub fn effective_total_spread_degrees(&self) -> f64 {
        let zoom_keep = if self.zoom_effect.is_finite() {
            (1.0 - self.zoom_effect.clamp(0.0, 1.0)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let total = self.effective_spread_degrees() + self.bloom_degrees() * zoom_keep;
        if total.is_finite() && total >= 0.0 { total } else { 0.0 }
    }

    /// True when Tediore reload-throw is active on this gun (either via `stats.firing_profile` or explicit override).
    pub fn is_tediore_reload_throw_enabled(&self) -> bool {
        self.tediore_override.unwrap_or_else(|| {
            self.stats
                .as_ref()
                .is_ok_and(|s| s.firing_profile.quirks.tediore_reload_throw.enabled)
        })
    }

    /// Explicitly enables or disables Tediore reload-throw on this gun without mutating `stats`.
    pub fn set_tediore_reload_throw_enabled(&mut self, enabled: bool) {
        self.tediore_override = Some(enabled);
    }

    /// True when Vladof automatic spin-up fire-rate ramping (`0.65x -> 1.15x` over `0.9 s`, UNVERIFIED) is active.
    pub fn is_vladof_spin_up(&self) -> bool {
        self.vladof_spin_up
    }

    /// Enables or disables Vladof automatic spin-up fire-rate ramping (`0.65x -> 1.15x` over `0.9 s`, UNVERIFIED).
    pub fn set_vladof_spin_up(&mut self, enabled: bool) {
        self.vladof_spin_up = enabled;
        if !enabled
            && !self
                .stats
                .as_ref()
                .is_ok_and(|s| s.firing_profile.spin_up.spins_up_to_full_rate)
        {
            self.spin_percent = 0.0;
        }
    }

    /// Configures Hyperion reverse recoil, Tediore reload-throw, and Vladof automatic spin-up flags from a
    /// manufacturer name (case-insensitive; `UNVERIFIED` host feel defaults).
    pub fn set_manufacturer(&mut self, manufacturer: Option<&str>) {
        let lower = manufacturer.map(|m| m.trim().to_ascii_lowercase()).unwrap_or_default();
        self.set_hyperion_reverse_recoil(lower.contains("hyperion"));
        self.set_tediore_reload_throw_enabled(lower.contains("tediore") || lower.contains("tedior"));
        let is_auto = self.effective_burst_count() == 0;
        self.set_vladof_spin_up(lower.contains("vladof") && is_auto);
    }

    /// Configures manufacturer gunplay mechanics and [`WeaponFamily`] together: enables Vladof spin-up for automatic
    /// Vladof Assault Rifles, Pistols, and Shotguns (excluding Snipers/Launchers), Hyperion reverse recoil, and
    /// Tediore reload-throw (`UNVERIFIED` host feel defaults).
    pub fn set_manufacturer_for_family(&mut self, manufacturer: Option<&str>, family: WeaponFamily) {
        self.weapon_family = family;
        let lower = manufacturer.map(|m| m.trim().to_ascii_lowercase()).unwrap_or_default();
        self.set_hyperion_reverse_recoil(lower.contains("hyperion"));
        self.set_tediore_reload_throw_enabled(lower.contains("tediore") || lower.contains("tedior"));
        let vladof_spin_family = matches!(
            family,
            WeaponFamily::AssaultRifle | WeaponFamily::Pistol | WeaponFamily::Shotgun
        );
        let is_auto = self.effective_burst_count() == 0;
        self.set_vladof_spin_up(lower.contains("vladof") && vladof_spin_family && is_auto);
    }

    /// Applies the full first-hour per-manufacturer gun-feel profile (recoil/recovery [`KickData`],
    /// Jakobs semi-auto snappy kick, Maliwan elemental feel, Dahl 3-round ADS burst + burst impulse scaling,
    /// Tediore fast reload + throw prep, Vladof rapid spin-up, Bandit large magazine + heavy rattle, and
    /// Hyperion reverse recoil; `UNVERIFIED` host gun-feel calibration).
    pub fn apply_manufacturer_feel_profile(
        &mut self,
        manufacturer: Option<&str>,
        family: WeaponFamily,
    ) -> ManufacturerGunFeelProfile {
        self.weapon_family = family;
        let mfr = WeaponManufacturerFeel::from_name(manufacturer);
        let profile = manufacturer_gun_feel_profile(mfr, family);
        self.manufacturer_feel = mfr;
        self.kick_data = profile.kick_data;
        self.per_shot_accuracy_impulse = profile.per_shot_accuracy_impulse_deg;
        self.burst_shot_accuracy_impulse_scale = profile.burst_shot_accuracy_impulse_scale;
        self.manufacturer_reload_scale = profile.reload_time_scale.clamp(0.25, 3.0);
        let prev_mag_scale = self.manufacturer_mag_scale;
        self.manufacturer_mag_scale = profile.mag_size_scale.clamp(0.25, 4.0);
        self.dahl_ads_burst_override = if profile.ads_burst_count > 1 {
            Some(profile.ads_burst_count)
        } else {
            None
        };
        self.set_jakobs_semi_auto(profile.jakobs_semi_auto);
        self.set_hyperion_reverse_recoil(profile.hyperion_reverse_recoil);
        self.set_alternative_kick_enabled(profile.hyperion_reverse_recoil);
        self.set_tediore_reload_throw_enabled(profile.tediore_throw_prep);
        let is_auto = self.effective_burst_count() == 0;
        self.set_vladof_spin_up(profile.vladof_spin_up && is_auto);
        if let (Ok(stats), Some(ammo)) = (&self.stats, self.ammo.as_mut())
            && let Some(base_clip) = stats.clip_size.filter(|&c| c > 0)
            && ((self.manufacturer_mag_scale - 1.0).abs() > 1e-6
                || (self.manufacturer_mag_scale - prev_mag_scale).abs() > 1e-6)
        {
            let skill_mult = f64::from(self.skill_modifiers.mag_size_mult);
            let scaled = (f64::from(base_clip) * self.manufacturer_mag_scale * skill_mult)
                .round()
                .clamp(1.0, f64::from(i32::MAX)) as i32;
            let was_full = ammo.in_clip >= ammo.clip_size;
            ammo.clip_size = scaled;
            if was_full {
                ammo.in_clip = match ammo.total_ammo {
                    Some(t) => scaled.min(t),
                    None => scaled,
                };
            } else if ammo.in_clip > scaled {
                ammo.in_clip = scaled;
            }
        }
        profile
    }

    /// Active [`WeaponManufacturerFeel`] configured on this gun.
    pub const fn manufacturer_feel(&self) -> WeaponManufacturerFeel {
        self.manufacturer_feel
    }

    /// Active per-manufacturer reload duration multiplier (`1.0` default; `0.68` Tediore, `1.25` Bandit; `UNVERIFIED`).
    pub const fn manufacturer_reload_scale(&self) -> f64 {
        self.manufacturer_reload_scale
    }

    /// Computes the active fire interval in seconds before `skill_modifiers.fire_rate_mult`, applying either a cooked
    /// `SpinUpSpec` or Vladof's `0.65x -> 1.15x` spin-up curve, plus `ZoomWeaponAttributeEffects`
    /// `zoom_fire_interval_scale` when aiming down sights (`UNVERIFIED`).
    fn current_base_fire_interval(&self, stats: &WeaponStats) -> f64 {
        let spin = stats.firing_profile.spin_up;
        let spin_pct = if self.spin_percent.is_finite() {
            self.spin_percent.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let safe_base_interval = if stats.fire_interval.is_finite() && stats.fire_interval > 0.0 {
            stats.fire_interval
        } else {
            0.0
        };
        let mut interval = if spin.spins_up_to_full_rate {
            let start_mult = if spin.start_multiplier.is_finite() && spin.start_multiplier >= 1.0 {
                spin.start_multiplier
            } else {
                1.0
            };
            let raw_interval = ow_combat::firing::fire_interval(
                safe_base_interval,
                true,
                start_mult,
                spin_pct,
            );
            if raw_interval.is_finite() && raw_interval >= 0.0 {
                raw_interval
            } else {
                safe_base_interval
            }
        } else if self.vladof_spin_up && self.effective_burst_count() == 0 {
            let rate_scale = VLADOF_SPIN_UP_MIN_RATE_SCALE
                + (VLADOF_SPIN_UP_MAX_RATE_SCALE - VLADOF_SPIN_UP_MIN_RATE_SCALE) * spin_pct;
            if rate_scale.is_finite() && rate_scale > 1e-6 && safe_base_interval > 0.0 {
                safe_base_interval / rate_scale
            } else {
                safe_base_interval
            }
        } else {
            safe_base_interval
        };
        if self.aiming_down_sights {
            let z_scale = stats.firing_profile.zoom_fire_interval_scale;
            if z_scale.is_finite() && z_scale > 0.0 && (z_scale - 1.0).abs() > 1e-9 {
                interval = (interval * z_scale).max(0.0);
            }
        }
        if interval.is_finite() && interval >= 0.0 { interval } else { 0.0 }
    }

    /// Current spin-up fire-rate multiplier (`0.65..=1.15` for Vladof spin-up, `base / interval` for cooked
    /// `SpinUpSpec`, `1.0` otherwise; `UNVERIFIED`).
    pub fn spin_fire_rate_scale(&self) -> f64 {
        let Ok(stats) = &self.stats else {
            return 1.0;
        };
        let base = stats.fire_interval;
        if !(base.is_finite() && base > 0.0) {
            return 1.0;
        }
        let cur = self.current_base_fire_interval(stats);
        if cur.is_finite() && cur > 1e-6 {
            base / cur
        } else {
            1.0
        }
    }

    /// Current effective fire interval in seconds after barrel spin-up and [`WeaponSkillModifiers::fire_rate_mult`].
    pub fn effective_fire_interval_seconds(&self) -> f64 {
        let Ok(stats) = &self.stats else {
            return 0.0;
        };
        let base_cur = self.current_base_fire_interval(stats);
        let fire_rate_mult = f64::from(self.skill_modifiers.fire_rate_mult);
        let out = if (fire_rate_mult - 1.0).abs() > 1e-6 && fire_rate_mult.is_finite() && fire_rate_mult > 0.0 {
            (base_cur / fire_rate_mult).max(1e-4)
        } else {
            base_cur
        };
        if out.is_finite() && out >= 0.0 { out } else { 0.0 }
    }

    /// Effective fire-rate multiplier combining barrel spin-up and [`WeaponSkillModifiers::fire_rate_mult`].
    pub fn effective_fire_rate_multiplier(&self) -> f64 {
        self.spin_fire_rate_scale() * f64::from(self.skill_modifiers.fire_rate_mult)
    }

    /// Effective burst count for the current stance (Dahl uses `dahl_ads_burst_count` / `dahl_ads_burst_override`
    /// when ADS and falls back to its non-ADS burst count when hip-firing; Jakobs uses semi-auto `1`; otherwise
    /// `WeaponStats::automatic_burst_count`).
    pub fn effective_burst_count(&self) -> i32 {
        let Ok(stats) = &self.stats else {
            return 0;
        };
        let quirks = &stats.firing_profile.quirks;
        if self.aiming_down_sights {
            if quirks.dahl_ads_burst_count > 0 {
                return quirks.dahl_ads_burst_count;
            }
            if let Some(dahl_burst) = self.dahl_ads_burst_override
                && dahl_burst > 0
            {
                return dahl_burst;
            }
        }
        if self.is_jakobs_semi_auto() && stats.automatic_burst_count == 0 {
            1
        } else {
            stats.automatic_burst_count
        }
    }

    /// Effective inter-burst pause in seconds after completing a multi-round burst (`BurstCount > 1`):
    /// uses cooked/configured `WeaponStats::burst_interval` scaled by live fire interval when `> 0.0`, or falls back
    /// to Dahl's crisp default pause (`(cur_interval * 2.8).max(0.22 s)`, `UNVERIFIED` host tuning) when Dahl ADS
    /// burst is active without an explicit `burst_interval`.
    pub fn effective_burst_interval_seconds(&self) -> f64 {
        let Ok(stats) = &self.stats else {
            return 0.0;
        };
        let cur_interval = self.effective_fire_interval_seconds();
        if stats.burst_interval.is_finite() && stats.burst_interval > 0.0 {
            let bi = ow_combat::firing::burst_interval(stats.burst_interval, cur_interval, stats.fire_interval);
            if bi.is_finite() && bi >= 0.0 {
                return bi;
            }
        }
        if self.effective_burst_count() > 1
            && (self.manufacturer_feel == WeaponManufacturerFeel::Dahl || self.dahl_ads_burst_override.is_some())
        {
            return (cur_interval * DAHL_DEFAULT_INTER_BURST_PAUSE_MULT).max(DAHL_MIN_INTER_BURST_PAUSE_S);
        }
        cur_interval
    }

    /// Effective spread in degrees after applying Hyperion reverse-recoil narrowing (`~20%` floor over sustained fire,
    /// UNVERIFIED host model) and cooked `ZoomWeaponAttributeEffects` `zoom_spread_scale` when aiming down sights
    /// (neutral `1.0` when unset).
    pub fn effective_spread_degrees(&self) -> f64 {
        let Ok(stats) = &self.stats else {
            return 0.0;
        };
        let base = if stats.spread_degrees.is_finite() && stats.spread_degrees > 0.0 {
            stats.spread_degrees
        } else {
            0.0
        };
        if base <= 0.0 {
            return 0.0;
        }
        let mut spread = if self.is_hyperion_reverse_recoil() {
            let progress = (self.hyperion_effective_shots() / HYPERION_RAMP_SHOTS).clamp(0.0, 1.0);
            let scale = 1.0 - (1.0 - HYPERION_MIN_SPREAD_SCALE) * progress;
            base * scale
        } else {
            base
        };
        if self.aiming_down_sights {
            let z_scale = stats.firing_profile.zoom_spread_scale;
            if z_scale.is_finite() && z_scale > 0.0 && (z_scale - 1.0).abs() > 1e-9 {
                let z = if self.zoom_effect.is_finite() {
                    self.zoom_effect.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                spread *= 1.0 + (z_scale - 1.0) * z;
            }
        }
        spread.max(0.0)
    }

    /// Starts a manual reload (`BeginManualReload`, NATIVE_WEAPON_TRIGGER_AMMO.md section 7) when magazine tracking is
    /// active, the clip is not full, spare ammo exists, and no reload is already running. Interrupts any active burst.
    /// For a Tediore weapon with rounds remaining in the clip, empties the clip and queues a [`TedioreThrowRequest`]
    /// retrievable via [`Gun::take_pending_tediore_throw`] (or call [`Gun::tediore_throw_on_reload`] directly).
    pub fn begin_reload(&mut self) -> bool {
        self.start_reload(true)
    }

    /// Starts a manual reload and immediately returns `(started, Option<TedioreThrowRequest>)`.
    pub fn begin_reload_with_throw(&mut self) -> (bool, Option<TedioreThrowRequest>) {
        let started = self.start_reload(true);
        let throw_req = if started { self.pending_tediore_throw.take() } else { None };
        (started, throw_req)
    }

    /// Starts a manual reload on a Tediore weapon and returns the [`TedioreThrowRequest`] when rounds remain in the
    /// magazine (emptying the magazine so reload draws a full fresh clip; damage split confirmed live at
    /// `WEAPON_PROJECTILES.md:73`, ammo-deduction refill rule UNVERIFIED at `WEAPON_PROJECTILES.md:74`).
    pub fn tediore_throw_on_reload(&mut self) -> Option<TedioreThrowRequest> {
        self.begin_reload_with_throw().1
    }

    /// Drains any pending [`TedioreThrowRequest`] queued by [`Gun::begin_reload`].
    pub fn take_pending_tediore_throw(&mut self) -> Option<TedioreThrowRequest> {
        self.pending_tediore_throw.take()
    }

    /// Cancels an active reload (`StopReloading`, NATIVE_WEAPON_TRIGGER_AMMO.md section 7). If `AmmoReloaded` has not
    /// yet fired (`!refilled`), the magazine stays unrefilled; otherwise the refilled magazine is kept. Also clears any
    /// unconsumed pending Tediore throw request.
    pub fn abort_reload(&mut self) -> bool {
        self.pending_tediore_throw = None;
        if self.reloading.take().is_some() {
            self.auto_reload_pending = false;
            self.current_burst_shot_count = 0;
            self.in_inter_burst_pause = false;
            true
        } else {
            false
        }
    }

    /// Applies Borderlands 2's exact reload/weapon-action interrupt rules for `reason`
    /// (`docs/verification/REALGAME_GROUND_TRUTH.md` + `WillowGame.upk` `StopReloading` call sites):
    /// - `PhaselockCast` (**confirmed live**): aborts active reload and interrupts active burst.
    /// - `WeaponSwap` (`WillowWeapon.TryPutDown`, script-read): aborts active reload, resets burst, unzooms.
    /// - `Melee` / `GrenadeThrow` (`WillowPlayerController.PerformSharedWeaponActions`, script-read): aborts active
    ///   reload, forces unzoom, interrupts active burst, and marks `needs_post_action_reload_check` (caller invokes
    ///   [`Self::check_auto_reload_after_action`] on `WeaponActionComplete`).
    /// - `Sprint` (`WillowPlayerController.BeginSprint` / `CanSprint`, script-read): does **NOT** cancel active reload
    ///   (forces unzoom if currently ADS).
    /// - `Zoom` / `Fire` (`WeaponReloading` state, script-read): does **NOT** cancel active reload.
    pub fn interrupt_for_action(&mut self, reason: ReloadInterruptReason) -> ReloadInterruptOutcome {
        let mut out = ReloadInterruptOutcome::default();
        match reason {
            ReloadInterruptReason::PhaselockCast => {
                out.reload_canceled = self.abort_reload();
                if self.burst.active() {
                    self.burst.interrupt();
                    self.current_burst_shot_count = 0;
                    out.burst_interrupted = true;
                }
            }
            ReloadInterruptReason::WeaponSwap => {
                out.reload_canceled = self.abort_reload();
                if self.aiming_down_sights {
                    self.set_aiming_down_sights(false);
                    out.unzoomed = true;
                }
                if self.burst.active() || self.burst.done {
                    out.burst_interrupted = self.burst.active();
                    self.burst.reset();
                    self.current_burst_shot_count = 0;
                }
                // Putting a weapon away resets Hyperion reverse-recoil stabilization, barrel spin-up spool,
                // view kick, and stale trigger/refire state so switching back starts cleanly (UNVERIFIED live).
                self.hyperion_sustained_shots = 0;
                self.hyperion_decay_accum = 0.0;
                self.accuracy_pool.reset(self.is_hyperion_reverse_recoil());
                self.spin_percent = 0.0;
                self.last_spinning_up = false;
                self.kick = Kick::default();
                self.auto_reload_pending = false;
                self.held_before = false;
                self.cooldown = 0.0;
                self.dry_fire_clicked = false;
                self.in_inter_burst_pause = false;
            }
            ReloadInterruptReason::Melee | ReloadInterruptReason::GrenadeThrow => {
                out.reload_canceled = self.abort_reload();
                if self.aiming_down_sights {
                    self.set_aiming_down_sights(false);
                    out.unzoomed = true;
                }
                if self.burst.active() {
                    self.burst.interrupt();
                    self.current_burst_shot_count = 0;
                    out.burst_interrupted = true;
                }
                out.needs_post_action_reload_check = true;
            }
            ReloadInterruptReason::Sprint => {
                // BL2 script (`BeginSprint` / `CanSprint`): sprinting never calls `StopReloading()`, though ADS is
                // cleared when entering sprint.
                if self.aiming_down_sights {
                    self.set_aiming_down_sights(false);
                    out.unzoomed = true;
                }
            }
            ReloadInterruptReason::Zoom | ReloadInterruptReason::Fire => {}
        }
        out
    }

    /// Mirrors `WillowPlayerController.WeaponActionComplete` -> `CheckReload()`: after a shared weapon action (melee
    /// or grenade throw) completes, starts an automatic reload if the magazine has no active ammo and spare ammo
    /// remains (script-read, UNVERIFIED live).
    pub fn check_auto_reload_after_action(&mut self) -> bool {
        if self.reloading.is_some() {
            return false;
        }
        let Some(ammo) = self.ammo else {
            return false;
        };
        if !ammo.has_active_ammo() && ammo.has_spare_ammo() {
            self.start_reload(false)
        } else {
            false
        }
    }

    fn start_reload(&mut self, manual: bool) -> bool {
        if self.reloading.is_some() {
            return false;
        }
        let Ok(stats) = &self.stats else {
            return false;
        };
        let Some(ammo) = self.ammo else {
            return false;
        };
        if ammo.in_clip >= ammo.clip_size || !ammo.has_spare_ammo() {
            return false;
        }

        // Clear any unconsumed previous throw request before evaluating this reload.
        self.pending_tediore_throw = None;
        // Tediore reload throw (`WEAPON_PROJECTILES.md:73` mid-mag damage split confirmed live; `:74` refill ammo rule
        // & empty-mag base-damage throw `base * (1 + remaining_rounds)` UNVERIFIED): triggers on BOTH mid-mag manual
        // reload AND empty-mag reload (`rounds_left == 0`). Any remaining magazine rounds leave with the thrown gun
        // (deducted from reserve) so digistruct draws a fresh magazine.
        if self.is_tediore_reload_throw_enabled() {
            let mut tediore = stats.firing_profile.quirks.tediore_reload_throw;
            if !tediore.enabled {
                tediore = tediore_throw_spec_for_family(self.weapon_family);
            }
            tediore = tediore.sanitized();
            let rounds_left = ammo.in_clip.max(0);
            let empty_mag = rounds_left == 0;
            if rounds_left > 0
                && let Some(ref mut live_ammo) = self.ammo
            {
                live_ammo.in_clip = 0;
                if let Some(ref mut total) = live_ammo.total_ammo {
                    *total = (*total).saturating_sub(rounds_left).max(0);
                }
            }
            let raw_card_damage = self.effective_damage().unwrap_or(stats.damage);
            let card_damage = if raw_card_damage.is_finite() && raw_card_damage >= 0.0 {
                raw_card_damage
            } else {
                0.0
            };
            let total_throw_damage = tediore_throw_damage(card_damage, rounds_left);
            self.pending_tediore_throw = Some(TedioreThrowRequest {
                rounds_left,
                card_damage,
                total_throw_damage,
                empty_mag,
                element: stats.firing_profile.element,
                status: stats.firing_profile.status,
                spec: tediore,
            });
        }

        let raw_base_duration = stats.reload_time.filter(|t| t.is_finite() && *t > 0.0).unwrap_or(DEFAULT_RELOAD_TIME);
        let mfr_scale = if self.manufacturer_reload_scale.is_finite() && self.manufacturer_reload_scale > 0.0 {
            self.manufacturer_reload_scale.clamp(0.25, 3.0)
        } else {
            1.0
        };
        let base_duration = (raw_base_duration * mfr_scale).max(0.05);
        let reload_mult = f64::from(self.skill_modifiers.reload_speed_mult);
        let duration = if (reload_mult - 1.0).abs() > 1e-6 {
            (base_duration / reload_mult).max(0.05)
        } else {
            base_duration
        };
        let pct = if stats.reload_complete_percent.is_finite() {
            stats.reload_complete_percent.clamp(0.0, 1.0)
        } else {
            DEFAULT_RELOAD_COMPLETE_PERCENT
        };
        let raw_refill = (duration * pct).clamp(0.0, duration);
        let refill_at = if raw_refill <= 0.0 { duration } else { raw_refill };
        self.burst.interrupt();
        self.current_burst_shot_count = 0;
        self.in_inter_burst_pause = false;
        self.auto_reload_pending = false;
        self.last_spinning_up = false;
        self.dry_fire_clicked = false;
        self.reloading = Some(ReloadState { elapsed: 0.0, duration, refill_at, refilled: false, manual });
        true
    }

    /// Advances reload timer, spin-up, Hyperion decay, cooldown, auto-reload, trigger/burst gating, and magazine
    /// deduction for one step. Returns `Some(ammo_spent)` if a shot fires on this step.
    fn advance_trigger(&mut self, held: bool, dt: f64) -> Option<i32> {
        self.dry_fire_clicked = false;
        if !(dt.is_finite() && dt >= 0.0) {
            return None;
        }
        if dt > 0.0 {
            self.weapon_time_s = wrap_time_add(self.weapon_time_s, dt, ADS_SWAY_TIME_WRAP_S);
        }
        let pressed = held && !self.held_before;
        self.held_before = held;
        if pressed {
            self.burst.press();
        }

        let is_hyperion = self.is_hyperion_reverse_recoil();
        let burst_count = self.effective_burst_count();
        // Tick barrel spin-up (`ow_combat::firing::tick_spin`, NATIVE_WEAPON_FIRING.md section 1.5, UNVERIFIED)
        // for both cooked `SpinUpSpec` barrels and Vladof automatic spin-up (`0.65x -> 1.15x` over `0.9 s`).
        if let Ok(stats) = &self.stats {
            let spin = stats.firing_profile.spin_up;
            let spin_durations = if spin.spins_up_to_full_rate {
                let up_dur = if spin.spin_up_duration.is_finite() && spin.spin_up_duration >= 0.0 {
                    spin.spin_up_duration
                } else {
                    0.0
                };
                let down_dur = if spin.spin_down_duration.is_finite() && spin.spin_down_duration >= 0.0 {
                    spin.spin_down_duration
                } else {
                    0.0
                };
                Some((up_dur, down_dur))
            } else if self.vladof_spin_up && burst_count == 0 {
                Some((VLADOF_SPIN_UP_DURATION_S, VLADOF_SPIN_DOWN_DURATION_S))
            } else {
                None
            };
            if let Some((up_dur, down_dur)) = spin_durations {
                let ammo_ok = self.ammo.is_none_or(|a| a.has_active_ammo() && a.has_ammo());
                let spinning = self.reloading.is_none() && ammo_ok && self.burst.wants_fire(held);
                self.last_spinning_up = spinning;
                let next_spin = ow_combat::firing::tick_spin(
                    if self.spin_percent.is_finite() { self.spin_percent } else { 0.0 },
                    dt,
                    spinning,
                    up_dur,
                    down_dur,
                );
                self.spin_percent = if next_spin.is_finite() { next_spin.clamp(0.0, 1.0) } else { 0.0 };
            } else {
                self.last_spinning_up = false;
            }
            // Decay Hyperion reverse-recoil counter when trigger is released or reloading (UNVERIFIED host model).
            if is_hyperion
                && self.hyperion_sustained_shots > 0
                && (self.reloading.is_some() || (!held && !self.burst.active()))
            {
                if !self.hyperion_decay_accum.is_finite() || self.hyperion_decay_accum < 0.0 {
                    self.hyperion_decay_accum = 0.0;
                }
                self.hyperion_decay_accum += dt;
                while self.hyperion_decay_accum >= HYPERION_DECAY_STEP_S && self.hyperion_sustained_shots > 0 {
                    self.hyperion_decay_accum -= HYPERION_DECAY_STEP_S;
                    self.hyperion_sustained_shots -= 1;
                }
                if self.hyperion_sustained_shots == 0 || !self.hyperion_decay_accum.is_finite() {
                    self.hyperion_decay_accum = 0.0;
                }
            }
        }

        // Advance active reload timer first. Player `AccuracyPool` and `Kick` continue recovering during reload for
        // all weapons (`WillowPlayerController`, script-read / live-consistent).
        if let Some(ref mut reload) = self.reloading {
            if dt > 0.0 {
                self.accuracy_pool.tick(dt);
                self.kick.tick(dt, &self.kick_data);
            }
            reload.elapsed += dt;
            if !reload.refilled && reload.elapsed + READY >= reload.refill_at {
                reload.refilled = true;
                if let Some(ref mut ammo) = self.ammo {
                    ammo.in_clip = match ammo.total_ammo {
                        Some(total) => ammo.clip_size.min(total),
                        None => ammo.clip_size,
                    };
                }
            }
            if reload.elapsed + READY >= reload.duration {
                self.reloading = None;
                self.pending_tediore_throw = None;
                self.cooldown = 0.0;
            }
            return None;
        }

        if !self.cooldown.is_finite() {
            self.cooldown = 0.0;
        }
        if self.cooldown > 0.0 {
            self.cooldown -= dt;
        }
        if !self.cooldown.is_finite() {
            self.cooldown = 0.0;
        }
        if self.cooldown <= READY {
            self.in_inter_burst_pause = false;
        }

        if dt > 0.0 && dt.is_finite() {
            // For Hyperion reverse recoil, recover bloom upward ONLY after firing stops so slow-firing
            // Hyperion shotguns/snipers stay stabilized while holding the trigger (UNVERIFIED host curve).
            if !is_hyperion || (!held && !self.burst.active()) {
                self.accuracy_pool.tick(dt);
            }
            self.kick.tick(dt, &self.kick_data);
        }

        // Auto-reload on the refire tick after an emptying shot (`AbortRefireShared`).
        if self.auto_reload_pending && self.cooldown <= READY {
            self.auto_reload_pending = false;
            if self.start_reload(false) {
                return None;
            }
        }

        let ammo_ok = self.ammo.is_none_or(|a| a.has_active_ammo() && a.has_ammo());
        let fires = match &self.stats {
            Ok(_) => ammo_ok && self.burst.wants_fire(held) && self.cooldown <= READY,
            Err(_) => pressed,
        };
        if !fires {
            if pressed && self.stats.is_ok() && !ammo_ok {
                self.dry_fire_clicked = true;
                self.dry_fire_click_count = self.dry_fire_click_count.saturating_add(1);
            }
            // Jakobs semi-auto zero trigger-delay: releasing the trigger between pulls clears remaining refire
            // cooldown on non-bolt-action Jakobs weapons so the next fresh pull fires immediately (`UNVERIFIED`).
            if !held && !self.burst.active() {
                if self.is_jakobs_semi_auto() && self.weapon_family != WeaponFamily::SniperRifle {
                    self.cooldown = 0.0;
                } else if self.cooldown < 0.0 {
                    // A trigger let go does not bank refire time (when not inside a burst).
                    self.cooldown = 0.0;
                }
            }
            return None;
        }

        let mut ammo_spent = 0i32;
        if self.stats.is_ok() {
            let cur_interval = self.effective_fire_interval_seconds();
            // Track `CurrentBurstShotCount` (`WillowWeapon.FireAmmunition`, script-read, UNVERIFIED live):
            // inside a multi-round burst, shots `1..N-1` scale `PerShotAccuracyImpulse` by
            // `BurstShotAccuracyImpulseScale`; the final burst shot applies full impulse and resets the counter.
            let burst_impulse_scale = if burst_count > 1 {
                self.current_burst_shot_count = self.current_burst_shot_count.saturating_add(1);
                if self.current_burst_shot_count < burst_count {
                    self.burst_shot_accuracy_impulse_scale
                } else {
                    1.0
                }
            } else {
                self.current_burst_shot_count = 0;
                1.0
            };
            let ended_multi_burst = self.burst.shot(burst_count);
            if ended_multi_burst || !self.burst.active() {
                self.current_burst_shot_count = 0;
            }
            let next_delay = if ended_multi_burst {
                self.effective_burst_interval_seconds()
            } else {
                cur_interval
            };
            self.in_inter_burst_pause = ended_multi_burst && next_delay > cur_interval + 1e-6;
            // On a fresh semi-auto trigger pull (e.g. Jakobs), do not bank stale negative wait time from a prior frame.
            if burst_count == 1 && pressed && self.cooldown < 0.0 {
                self.cooldown = next_delay;
            } else {
                self.cooldown += next_delay;
            }

            let raw_impulse = self.per_shot_accuracy_impulse * burst_impulse_scale;
            let impulse = if raw_impulse.is_finite() { raw_impulse } else { 0.0 };
            if is_hyperion {
                // Hyperion reverse recoil: initial shots kick wider and each consecutive shot tightens bloom
                // and view kick monotonically down toward the laser-tight floor (UNVERIFIED host curve;
                // `alternative_kick_enabled` reads live `AccuracyPool.value` per `WillowWeapon.FireAmmunition`).
                let stab_before = (f64::from(self.hyperion_sustained_shots) / HYPERION_RAMP_SHOTS).clamp(0.0, 1.0);
                let kick_scale = HYPERION_INITIAL_KICK_SCALE
                    - (HYPERION_INITIAL_KICK_SCALE - HYPERION_STABILIZED_KICK_SCALE) * stab_before;
                self.hyperion_sustained_shots =
                    self.hyperion_sustained_shots.saturating_add(1).min(HYPERION_MAX_SUSTAINED_SHOTS);
                self.hyperion_decay_accum = 0.0;
                self.accuracy_pool.impulse(-impulse.abs());
                let kick_ru = if self.alternative_kick_enabled {
                    Kick::amount(self.accuracy_pool.value, self.zoom_effect, self.kick_data.zoom_multiplier)
                } else {
                    Kick::amount(impulse.abs() * kick_scale, self.zoom_effect, self.kick_data.zoom_multiplier)
                };
                let fov_ratio = self.kick_fov_ratio();
                let r2 = if self.kick_shot_seq.is_multiple_of(2) { 0.75 } else { 0.25 };
                self.kick_shot_seq = self.kick_shot_seq.wrapping_add(1);
                self.kick.add(kick_ru, &self.kick_data, fov_ratio, 0.85, r2);
            } else {
                self.accuracy_pool.impulse(impulse);
                let kick_ru = Kick::amount(impulse, self.zoom_effect, self.kick_data.zoom_multiplier);
                let fov_ratio = self.kick_fov_ratio();
                let r2 = if self.kick_shot_seq.is_multiple_of(2) { 0.75 } else { 0.25 };
                self.kick_shot_seq = self.kick_shot_seq.wrapping_add(1);
                self.kick.add(kick_ru, &self.kick_data, fov_ratio, 0.85, r2);
            }

            if let Some(ref mut ammo) = self.ammo {
                if ammo.shot_cost > 0 {
                    let avail = match ammo.total_ammo {
                        Some(t) => ammo.clip_size.min(t),
                        None => ammo.clip_size,
                    };
                    ammo.in_clip = ammo.in_clip.min(avail).saturating_sub(ammo.shot_cost).max(0);
                    if let Some(ref mut total) = ammo.total_ammo {
                        *total = (*total).saturating_sub(ammo.shot_cost).max(0);
                    }
                    ammo_spent = ammo.shot_cost;
                }
                if !ammo.has_active_ammo() {
                    self.burst.interrupt();
                    self.current_burst_shot_count = 0;
                    if ammo.has_spare_ammo() {
                        self.auto_reload_pending = true;
                    }
                }
            }
        }

        Some(ammo_spent)
    }

    fn trace_range(&self) -> (f64, RangeSource) {
        match self.stats.as_ref().ok().and_then(|s| s.range) {
            Some(r) => (r, RangeSource::Weapon),
            None => (PROBE_RANGE, RangeSource::Probe),
        }
    }

    /// One simulation step of `dt` with the trigger `held`, the eye at `eye` looking along `view` (backwards-compatible
    /// H4-WEAPON entry point used by `play.rs`). `Some` when it fired.
    pub fn step(
        &mut self,
        world: &CollisionWorld,
        held: bool,
        eye: V3,
        view: Rotator,
        dt: f64,
        step: u64,
    ) -> Option<Shot> {
        let _ammo_spent = self.advance_trigger(held, dt)?;
        let direction = rotator_axes(view)[0];
        let (range, range_source) = self.trace_range();
        let trace = world.trace(&RAY, eye, add(eye, scale(direction, range)));
        let hit = trace.brush.map(|brush| ShotHit {
            point: trace.end,
            normal: trace.normal,
            brush,
            distance: trace.fraction * range,
        });
        Some(Shot {
            step,
            origin: eye,
            direction,
            range,
            range_source,
            hit,
            damage: self.effective_damage(),
            projectiles: self.stats.as_ref().ok().and_then(|s| s.projectiles),
        })
    }

    /// Full H4-WEAPON2 combat simulation step: trigger/burst/ammo/reload gating, deterministic `GameRng` spread per
    /// pellet (`CrtStream::FiringSpread` + `ow_combat::firing::spread_offset`), and composed raycasting against H4
    /// `CollisionWorld` and world [`PawnTarget`] bounds.
    #[allow(clippy::too_many_arguments)]
    pub fn step_combat(
        &mut self,
        collision: &CollisionWorld,
        targets: &[PawnTarget],
        rng: &mut GameRng,
        held: bool,
        eye: V3,
        view: Rotator,
        dt: f64,
        step: u64,
    ) -> Option<CombatShot> {
        let ammo_spent = self.advance_trigger(held, dt)?;
        let aim_direction = rotator_axes(view)[0];
        let (range, range_source) = self.trace_range();
        let spread_degrees = self.effective_spread_degrees();
        let (pellet_count, trace_extent_uu, pattern) = match &self.stats {
            Ok(s) => {
                let count = s
                    .projectiles
                    .map_or(1, |p| {
                        if p.is_finite() {
                            usize::try_from(trunc_i32_f64(p).max(1)).unwrap_or(1)
                        } else {
                            1
                        }
                    })
                    .min(MAX_HOST_PELLETS);
                let extent = if s.firing_profile.trace_extent_uu.is_finite() && s.firing_profile.trace_extent_uu > 0.0 {
                    s.firing_profile.trace_extent_uu
                } else {
                    0.0
                };
                let pat = if s.firing_profile.pattern.lines.is_empty() {
                    None
                } else {
                    Some(s.firing_profile.pattern.clone())
                };
                (count, extent, pat)
            }
            Err(_) => (1, 0.0, None),
        };
        let mut pellets = Vec::with_capacity(pellet_count);
        for pellet_index in 0..pellet_count {
            let pat_offset = if let Some(ref pat) = pattern {
                let stream = rng.crt(CrtStream::FiringSpread);
                let pick = if pat.fire_randomly { f64::from(frand_f32(stream)) } else { 0.0 };
                let t = f64::from(frand_f32(stream));
                ow_combat::firing::pattern_offset(pat, spread_degrees, &mut self.pattern_index, pick, t)
            } else {
                Offset::default()
            };
            let spr_offset = if spread_degrees > 0.0 {
                let stream = rng.crt(CrtStream::FiringSpread);
                let r1 = f64::from(frand_f32(stream));
                let r2 = f64::from(frand_f32(stream));
                ow_combat::firing::spread_offset(spread_degrees, r1, r2)
            } else {
                Offset::default()
            };
            let spread_offset = Offset {
                pitch: pat_offset.pitch + spr_offset.pitch,
                yaw: pat_offset.yaw + spr_offset.yaw,
            };
            let direction = apply_spread_to_aim(view, spread_offset);
            let target = if trace_extent_uu > 0.0 {
                sweep_segment_world_and_pawns(collision, targets, eye, direction, range, trace_extent_uu, None)
            } else {
                trace_world_and_pawns(collision, targets, eye, direction, range)
            };
            pellets.push(PelletShot { pellet_index, direction, spread_offset, target });
        }
        Some(CombatShot {
            step,
            origin: eye,
            aim_direction,
            range,
            range_source,
            pellets,
            damage: self.effective_damage(),
            ammo_spent,
            ammo_after: self.ammo,
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Combat hit dispatch bridge into ow-combat (lane H4-WEAPON2, supports slice Links 3, 5, 8)
// ---------------------------------------------------------------------------------------------------------------

/// World context supplied to [`dispatch_pawn_hit`] and [`dispatch_combat_shot`].
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CombatHitContext {
    /// Instigating controller (`WillowPlayerController`, passed as `InstigatedBy` to `TakeDamage`).
    pub instigator: Option<ObjRef>,
    /// Shooting pawn (`WillowPlayerPawn`, passed to `ow_combat::hit::shot::plan_shot` for multi-pellet rules).
    pub shooter_pawn: Option<ObjRef>,
    /// Active `WillowWeapon` object (damage causer; also drives `plan_shot` / `process_instant_hit_bullet`).
    pub weapon: Option<ObjRef>,
    /// Optional `FiringModeDefinition` for `ow_combat::hit::shot::process_instant_hit_bullet` routing.
    pub firing_mode: Option<ObjRef>,
    /// Damage type definition (`DamageTypeDef`) when dispatching directly via `ow_combat::hit::hit_with`.
    pub damage_type: Option<ObjRef>,
    /// Damage source class (`WillowDmgSource_*`) when dispatching directly via `ow_combat::hit::hit_with`.
    pub damage_source: Option<ClassId>,
    /// Optional impact definition (`ImpactDefinition`) when dispatching directly via `ow_combat::hit::hit_with`.
    pub impact_definition: Option<ObjRef>,
}

/// Result of dispatching one traced pawn hit through `ow-combat`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PawnHitDispatch {
    pub victim: ObjRef,
    /// Host stand-in head/crit zone flag from [`PawnShotHit`] (UNVERIFIED).
    pub is_crit: bool,
    pub bone_name: Option<String>,
    /// Report from `ow_combat::hit::hit_with`, or `None` when a firing mode suppressed regular damage (e.g.
    /// `mode == None` in Off or `ImpactResponses[idx].bDisableRegularBulletDamage == true`).
    pub report: Option<HitReport>,
    /// True if the hit reduced health from `> 0` to `<= 0` or destroyed the victim.
    pub killed: bool,
    /// Outcome from `ow_combat::hit::shot::process_instant_hit_bullet` when routed through a weapon firing mode.
    pub bullet_outcome: Option<BulletImpactOutcome>,
}

/// Strictly read-only, load-free preflight before dispatching a hit to `ow-combat`.
fn preflight_pawn_hit(vm: &Vm, hit: &PawnShotHit, damage: f64, ctx: &CombatHitContext) -> Result<(), VmError> {
    const WHAT: &str = "dispatch_pawn_hit";
    if !(damage.is_finite() && damage >= 0.0) {
        return Err(bad_weapon(WHAT, format!("damage must be finite and >= 0, got {damage}")));
    }
    if !(hit.distance.is_finite() && hit.distance >= 0.0 && is_finite(hit.point) && is_finite(hit.normal)) {
        return Err(bad_weapon(WHAT, "hit geometry contains non-finite or negative values"));
    }
    if vm.service::<CombatState>().is_none() {
        return Err(NotYet::layer_absent("the combat state", "ow-combat (hit::Pack)", RECORD_H4_WEAPON2).into());
    }
    let victim_obj = vm.space.heap.get(hit.pawn)?;
    if victim_obj.destroyed {
        return Err(bad_weapon(WHAT, "hit pawn is already destroyed"));
    }
    if vm.parity == ParityMode::Off {
        check_resident_read_only(vm, hit.pawn, WHAT)?;
        for opt in [ctx.instigator, ctx.shooter_pawn, ctx.weapon, ctx.firing_mode, ctx.damage_type, ctx.impact_definition] {
            if let Some(o) = opt {
                check_resident_read_only(vm, o, WHAT)?;
            }
        }
        if vm.space.classes.by_path("WillowGame.WillowDamagePipeline").is_none() {
            return Err(NotYet::not_read(
                format!("{WHAT}: WillowGame.WillowDamagePipeline is not loaded (a load is a write)"),
                RECORD_H4_WEAPON2,
            )
            .into());
        }
        for method in ["TakeDamage", "GetHealth"] {
            match vm.find_loaded_method(victim_obj.class, method, None) {
                None => {
                    return Err(NotYet::not_read(
                        format!(
                            "{WHAT}: code of {method} on {} is not loaded (a load is a write)",
                            ow_attr::eval::class_path(&vm.space, hit.pawn)
                        ),
                        RECORD_H4_WEAPON2,
                    )
                    .into());
                }
                Some(None) => {
                    return Err(bad_weapon(
                        WHAT,
                        format!("{} has no {method}", ow_attr::eval::class_path(&vm.space, hit.pawn)),
                    ));
                }
                Some(Some(_)) => {}
            }
        }
    }
    Ok(())
}

fn use_weapon_shot_route(ctx: &CombatHitContext) -> bool {
    ctx.weapon.is_some() && (ctx.firing_mode.is_some() || ctx.damage_source.is_none())
}

/// Dispatches a single traced pawn impact into `ow-combat`'s hit/damage/kill pipeline (`TakeDamage -> AdjustDamage ->
/// SetHealth -> NotifyTakeHit -> Died`).
///
/// - When `ctx.weapon` is `Some` and (`ctx.firing_mode.is_some()` or `ctx.damage_source.is_none()`), routes through
///   `ow_combat::hit::shot::plan_shot` + `process_instant_hit_bullet`, delegating regular bullet damage to
///   `ow_combat::hit::hit_with`. In `ParityMode::Off`, `firing_mode == None` returns cleanly with zero writes and
///   `report: None`; in `ParityMode::Reference`, `plan_shot` preserves the Reference `NotRead` refusal unchanged.
/// - Otherwise routes directly through `ow_combat::hit::hit_with` using `damage`, `ctx.damage_type`,
///   `ctx.damage_source` and `ShotParts::new(ctx.impact_definition, ctx.weapon)`.
/// - In `ParityMode::Off`, preflight runs strictly write-free and load-free before any heap write, and any post-write
///   refusal carries `"stopped after partial writes: "` via `ow_world::pools::after_counted_writes`.
pub fn dispatch_pawn_hit(
    world: &mut World,
    hit: &PawnShotHit,
    damage: f64,
    ctx: &CombatHitContext,
) -> Result<PawnHitDispatch, VmError> {
    preflight_pawn_hit(&world.vm, hit, damage, ctx)?;
    let before = Counters::read(&world.vm);
    let wrap = |vm: &Vm, e: VmError| {
        if vm.parity == ParityMode::Off {
            after_counted_writes(vm, before, e)
        } else {
            e
        }
    };
    dispatch_pawn_hit_inner(&mut world.vm, hit, damage, ctx).map_err(|e| wrap(&world.vm, e))
}

fn dispatch_pawn_hit_inner(
    vm: &mut Vm,
    hit: &PawnShotHit,
    damage: f64,
    ctx: &CombatHitContext,
) -> Result<PawnHitDispatch, VmError> {
    if use_weapon_shot_route(ctx)
        && let Some(weapon) = ctx.weapon
    {
        let Some(batch) = plan_shot(vm, weapon, ctx.firing_mode, ctx.shooter_pawn)? else {
            return Ok(PawnHitDispatch {
                victim: hit.pawn,
                is_crit: hit.is_crit,
                bone_name: hit.bone_name.clone(),
                report: None,
                killed: false,
                bullet_outcome: None,
            });
        };
        let impact = ImpactRecord::new(Some(hit.pawn), None, None);
        let mut hit_report: Option<HitReport> = None;
        let outcome = process_instant_hit_bullet(
            vm,
            weapon,
            ctx.firing_mode,
            Some(&batch.shot),
            &impact,
            Some(weapon),
            ctx.shooter_pawn.or(ctx.instigator),
            Some(hit.pawn),
            None,
            |vm, s| {
                let r = hit_with(vm, hit.pawn, ctx.instigator, s.damage, s.damage_type, Some(s.source), s.parts)?;
                hit_report = Some(r);
                Ok(())
            },
        )?;
        let destroyed = vm.space.heap.get(hit.pawn).map(|o| o.destroyed).unwrap_or(true);
        let killed = destroyed || hit_report.as_ref().is_some_and(|r| r.health_before > 0.0 && r.health_after <= 0.0);
        return Ok(PawnHitDispatch {
            victim: hit.pawn,
            is_crit: hit.is_crit,
            bone_name: hit.bone_name.clone(),
            report: hit_report,
            killed,
            bullet_outcome: Some(outcome),
        });
    }

    let parts = ShotParts::new(ctx.impact_definition, ctx.weapon);
    let report = hit_with(vm, hit.pawn, ctx.instigator, damage, ctx.damage_type, ctx.damage_source, parts)?;
    let destroyed = vm.space.heap.get(hit.pawn).map(|o| o.destroyed).unwrap_or(true);
    let killed = destroyed || (report.health_before > 0.0 && report.health_after <= 0.0);
    Ok(PawnHitDispatch {
        victim: hit.pawn,
        is_crit: hit.is_crit,
        bone_name: hit.bone_name.clone(),
        report: Some(report),
        killed,
        bullet_outcome: None,
    })
}

/// Dispatches every pawn hit in `shot` through [`dispatch_pawn_hit`] in pellet order.
///
/// Preflights `shot.damage` and every traced pawn hit BEFORE mutating any pawn so malformed targets refuse write-free;
/// once dispatching starts, any post-write refusal in `ParityMode::Off` carries `"stopped after partial writes: "`.
pub fn dispatch_combat_shot(
    world: &mut World,
    shot: &CombatShot,
    ctx: &CombatHitContext,
) -> Result<Vec<PawnHitDispatch>, VmError> {
    let damage = match &shot.damage {
        Ok(d) => *d,
        Err(ny) => return Err(VmError::NotYet(ny.clone())),
    };
    let pawn_hits: Vec<&PawnShotHit> = shot
        .pellets
        .iter()
        .filter_map(|p| match &p.target {
            Some(TraceTarget::Pawn(h)) => Some(h),
            _ => None,
        })
        .collect();
    if pawn_hits.is_empty() {
        return Ok(Vec::new());
    }
    for hit in &pawn_hits {
        preflight_pawn_hit(&world.vm, hit, damage, ctx)?;
    }
    let before = Counters::read(&world.vm);
    let mut outcomes = Vec::with_capacity(pawn_hits.len());
    for hit in pawn_hits {
        // If an earlier pellet destroyed this pawn, stop damaging the destroyed actor.
        if world.vm.space.heap.get(hit.pawn).is_ok_and(|o| o.destroyed) {
            continue;
        }
        let outcome = dispatch_pawn_hit_inner(&mut world.vm, hit, damage, ctx).map_err(|e| {
            if world.vm.parity == ParityMode::Off {
                after_counted_writes(&world.vm, before, e)
            } else {
                e
            }
        })?;
        outcomes.push(outcome);
    }
    Ok(outcomes)
}

// ---------------------------------------------------------------------------------------------------------------
// Aim Down Sights (ADS) & Melee Strike (lane WD1; UNVERIFIED host stand-in)
// ---------------------------------------------------------------------------------------------------------------

/// Fraction of the `0.20 s` ADS raise transition over which world FOV narrows from hip FOV to
/// `ZoomedEndFOV` (final 35% of the raise; confirmed in running `Borderlands2.exe` 2026-12-13
/// `bl-sdk` 16 ms zoom trace & `WeaponPartDefinition.ZoomedFOVLerpPct = 0.35`).
pub const ADS_FOV_LERP_PCT: f32 = 0.35;

/// Per-grade divisor slope for `AttributeSlotUpgrades.WeaponZoomFOV` (`ZoomedEndFOV = base / (1 + 0.13 * grade)`).
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe to 4 decimal places):
/// - `Pistol_Sight_Dahl` (`grade = 7`): `50.0 / (1 + 7 * 0.13) = 26.1780°`
/// - `Pistol_Sight_Hyperion` (`grade = 18`): `50.0 / (1 + 18 * 0.13) = 14.9701°`
/// - `SG_Sight_Hyperion` (`grade = 18`): `60.0 / (1 + 18 * 0.13) = 17.9641°`
pub const WEAPON_ZOOM_FOV_GRADE_SLOPE: f32 = 0.13;

/// ADS transition duration when raising sights, seconds.
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe): `WillowWeapon.GetZoomTime()`
/// and `WeaponTypeDefinition.ZoomTime` report `0.2` across all loaded weapon families (AR, Pistol,
/// Shotgun, SMG, Sniper, Launcher).
pub const ADS_IN_DURATION_S: f32 = 0.20;

/// ADS transition duration when lowering back to hip-fire, seconds.
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe): `WeaponTypeDefinition.ZoomTime`
/// is `0.2` with `ZoomedRate = 1.0`.
pub const ADS_OUT_DURATION_S: f32 = 0.20;

/// Running Borderlands 2 vertical `DefaultFOV` at profile FOV setting `90°`, degrees
/// (`docs/verification/WEAPON_VISUALS.md` section 24: `77.552°`).
pub const BL2_LIVE_DEFAULT_FOV_DEG: f32 = 77.552;

/// Global `GD_Globals.DefaultFOV` reference angle, degrees (`NATIVE_PLAYER_MOVEMENT.md` section 18).
pub const BL2_GLOBAL_DEFAULT_FOV_DEG: f32 = 70.0;

/// Reference profile FOV setting at which [`BL2_LIVE_DEFAULT_FOV_DEG`] was measured, degrees.
pub const BL2_REFERENCE_FOV_SETTING_DEG: f32 = 90.0;

/// Default 16:9 viewport aspect ratio for [`AdsState::effective_fov_deg`].
pub const BL2_DEFAULT_ASPECT_RATIO: f32 = 16.0 / 9.0;

/// Default zoomed recoil animation scale (`WeaponTypeDefinition.ZoomedRecoilAnimScale = 0.1`,
/// `docs/verification/NATIVE_WEAPON_TRIGGER_AMMO.md` section 5).
pub const DEFAULT_ZOOMED_RECOIL_ANIM_SCALE: f32 = 0.1;

/// Maliwan weapon zoomed recoil animation scale (`ZoomedRecoilAnimScale = 0.9`).
pub const MALIWAN_ZOOMED_RECOIL_ANIM_SCALE: f32 = 0.9;

/// Accuracy pool cone multiplier at full ADS (`1.0 - ZoomEffect = 0.0`, `NATIVE_WEAPON_TRIGGER_AMMO.md` section 4A).
pub const ADS_SPREAD_MIN_MULT: f32 = 0.0;

/// Default recoil animation multiplier at full ADS (`DEFAULT_ZOOMED_RECOIL_ANIM_SCALE = 0.1`).
pub const ADS_RECOIL_MIN_MULT: f32 = DEFAULT_ZOOMED_RECOIL_ANIM_SCALE;

/// Melee strike windup time before the active hit window opens, seconds.
///
/// Confirmed in running `Borderlands2.exe` (`docs/verification/CONTROLS.md`, 2026-11-07 `bl-sdk` sessions):
/// the hit behaviour ran `0.29..=0.30 s` after pressing `V` on `15/15` swings.
pub const MELEE_WINDUP_S: f32 = 0.30;

/// Melee strike recovery time after the hit window before another swing may start, seconds
/// (`0.70 s` total lockout minus `0.30 s` windup = `0.40 s`, matching 21 keys / 30 fps `Melee` clip;
/// `docs/verification/CONTROLS.md`).
pub const MELEE_RECOVERY_S: f32 = 0.40;

/// Total melee swing lockout duration (`MELEE_WINDUP_S + MELEE_RECOVERY_S = 0.70 s`), confirmed across `15/15`
/// live swings in `Borderlands2.exe` (`docs/verification/CONTROLS.md`).
pub const MELEE_TOTAL_DURATION_S: f32 = MELEE_WINDUP_S + MELEE_RECOVERY_S;

/// Melee strike reach in Unreal Units (host stand-in, UNVERIFIED).
pub const MELEE_RANGE_UU: f32 = 185.0;

/// Live-confirmed horizontal melee knockback momentum (`10,000` away from Maya; `docs/verification/CONTROLS.md`).
pub const MELEE_KNOCKBACK_MOMENTUM: f32 = 10_000.0;

/// Reference pawn mass for converting [`MELEE_KNOCKBACK_MOMENTUM`] into velocity (`10,000 / 100 = 100 uu/s`).
pub const MELEE_DEFAULT_TARGET_MASS: f32 = 100.0;

/// Horizontal melee knockback velocity at [`MELEE_DEFAULT_TARGET_MASS`] (`100.0 uu/s`).
pub const MELEE_KNOCKBACK_VELOCITY_UU_PER_S: f32 =
    MELEE_KNOCKBACK_MOMENTUM / MELEE_DEFAULT_TARGET_MASS;

/// Melee strike knockback impulse velocity at standard mass (`100.0 uu/s` from `10,000` momentum / Mass `100`,
/// `docs/verification/CONTROLS.md`).
pub const MELEE_KNOCKBACK_UU: f32 = MELEE_KNOCKBACK_VELOCITY_UU_PER_S;

/// Whether melee swings remain usable while downed in Fight For Your Life (`true`, live-confirmed 2/2 swings ~6 s
/// after Maya went down; `docs/verification/CONTROLS.md`).
pub const MELEE_USABLE_WHILE_DOWNED: bool = true;

/// Computes Borderlands 2's horizontal camera FOV at full ADS zoom while preserving BL2's exact vertical-tangent
/// magnification ratio `tan(zoom_fov_deg / 2) / tan(70° / 2)` relative to the caller's horizontal hip FOV
/// `base_fov_deg` (`docs/verification/WEAPON_VISUALS.md` section 24):
///
/// `target_hfov_deg = 2.0 * atan(tan(base_fov_deg / 2) * tan(zoom_fov_deg / 2) / tan(70° / 2))`
///
/// Because `base_fov_deg` is already a horizontal FOV at viewport `aspect`, scaling its tangent by
/// `tan(zoom_fov_deg / 2) / tan(70° / 2)` preserves BL2's exact magnification across every aspect ratio and hip FOV
/// without the 110° baseline mismatch that previously caused Shotguns (`60°`) to zoom OUT at `base_fov_deg = 90°`:
/// - At `base_fov_deg = 90°`: Shotgun (`60°`) -> `~79.0°` (`1.21x`), Pistol (`50°`) -> `~67.3°` (`1.50x`),
///   AR/SMG/Launcher (`45°`) -> `~61.2°` (`1.69x`), Jakobs Sniper (`32°`) -> `~44.6°` (`2.44x`).
/// - At BL2's 16:9 horizontal hip FOV (`~109.9°`, matching `77.552°` vertical at 16:9): AR (`45°`) -> `~80.4°`
///   and Shotgun (`60°`) -> `~99.3°` (matching live 4° turn captures in `WEAPON_VISUALS.md` section 24).
/// - Clamped strictly `< base_fov_deg` whenever `zoom_fov_deg < 70°`; falls back to `fallback_deg` when any angle
///   is outside `(1, 180)` or non-finite, or `aspect <= 0`.
pub fn aimed_fov_deg_vertical_tangent(
    zoom_fov_deg: f32,
    aspect: f32,
    base_fov_deg: f32,
    fallback_deg: f32,
) -> f32 {
    let is_angle = |deg: f32| deg.is_finite() && deg > 1.0 && deg < 180.0;
    if !is_angle(zoom_fov_deg)
        || !is_angle(base_fov_deg)
        || !aspect.is_finite()
        || aspect <= 0.0
    {
        return fallback_deg;
    }
    let tan_half = |deg: f64| tan_f64(deg.to_radians() * 0.5);
    let ratio = tan_half(f64::from(zoom_fov_deg)) / tan_half(f64::from(BL2_GLOBAL_DEFAULT_FOV_DEG));
    let horiz_rad = 2.0 * atan_f64(tan_half(f64::from(base_fov_deg)) * ratio);
    let mut deg = horiz_rad.to_degrees() as f32;
    if zoom_fov_deg < BL2_GLOBAL_DEFAULT_FOV_DEG && deg >= base_fov_deg {
        deg = (base_fov_deg - 1e-3).max(1.0);
    }
    if is_angle(deg) {
        deg
    } else {
        fallback_deg
    }
}

/// Base melee damage multiplier constant for [`melee_base_damage`].
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe): Level 8 Maya
/// `D_Attributes.Weapon.WeaponMeleeDamage = 53.16888`, matching `20.0 * 1.13^8 = 53.16888`
/// to 5 decimal places.
pub const MELEE_BASE_LEVEL1_DAMAGE: f32 = 20.0;

/// Per-level exponential scaling base (`1.13^level`) for [`melee_base_damage`].
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe): `20.0 * 1.13^8 = 53.16888`.
pub const MELEE_LEVEL_SCALE_BASE: f32 = 1.13;

fn smoothstep_01(t: f32) -> f32 {
    let x = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    x * x * (3.0 - 2.0 * x)
}

/// Optical sight category of a held weapon for ADS zoom, scope overlay fade-in, and viewmodel hiding
/// (lane WE1; **UNVERIFIED** host stand-in presentation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponOpticKind {
    #[default]
    IronSights,
    ReflexSight,
    MagnifyingScope,
}

/// Infers a weapon's [`WeaponOpticKind`] from its [`WeaponFamily`] and an optional sight part name or title hint.
///
/// Calibrated against `WeaponPartDefinition.bScoped` across all 40 loaded sight parts in running `Borderlands2.exe`
/// (2026-12-13 `bl-sdk` live probe):
/// - [`WeaponFamily::SniperRifle`] resolves to [`WeaponOpticKind::IronSights`] for unscoped unique sniper sights
///   (`Sniper_Sight_None_Buffalo`, `Sniper_Sight_None_Longbow`, `bScoped = false`) and
///   [`WeaponOpticKind::MagnifyingScope`] otherwise.
/// - [`WeaponFamily::Launcher`] resolves to [`WeaponOpticKind::ReflexSight`] for `Torgue` sight (`RL_Sight_Torgue`,
///   `bScoped = false`), and [`WeaponOpticKind::MagnifyingScope`] otherwise (`RL_Sight_{Bandit,Maliwan,Tediore,Vladof}`).
/// - Explicit `"sight_none"` / `"ironsight"` hints resolve to [`WeaponOpticKind::IronSights`] for non-sniper/launcher.
/// - Explicit `"scope"` hints resolve to [`WeaponOpticKind::MagnifyingScope`] for every family.
/// - Explicit `"reflex"` / `"holo"` / `"reddot"` hints resolve to [`WeaponOpticKind::ReflexSight`].
/// - Manufacturer sight parts follow the confirmed per-family `bScoped` split across all 40 loaded sights:
///   - `AssaultRifle`: `Torgue` / `Vladof` -> `ReflexSight` (`bScoped = false`), other manufacturers -> `MagnifyingScope`.
///   - `Smg`: `Bandit` / `Tediore` (`Tedior`) -> `MagnifyingScope` (`bScoped = true`),
///     `Dahl` / `Hyperion` / `Maliwan` -> `ReflexSight` (`bScoped = false`).
///   - `Pistol`: `Bandit` / `Hyperion` / `Tediore` / `Vladof` -> `MagnifyingScope` (`bScoped = true`),
///     `Dahl` / `Jakobs` / `Maliwan` / `Torgue` -> `ReflexSight` (`bScoped = false`).
///   - `Shotgun`: `Bandit` / `Hyperion` / `Jakobs` / `Tediore` -> `MagnifyingScope` (`bScoped = true`),
///     `Torgue` (and others) -> `ReflexSight` (`bScoped = false`).
/// - Defaults to [`WeaponOpticKind::IronSights`] when no sight hint is given for Pistol/Shotgun/SMG/AR.
pub fn infer_weapon_optic_kind(
    family: WeaponFamily,
    sight_part_or_title_hint: Option<&str>,
) -> WeaponOpticKind {
    match family {
        WeaponFamily::SniperRifle => {
            if let Some(raw) = sight_part_or_title_hint {
                let lower = raw.trim().to_ascii_lowercase();
                if lower.contains("sight_none_buffalo")
                    || lower.contains("sight_none_longbow")
                    || (lower.contains("sight_none")
                        && (lower.contains("buffalo") || lower.contains("longbow")))
                {
                    return WeaponOpticKind::IronSights;
                }
            }
            return WeaponOpticKind::MagnifyingScope;
        }
        WeaponFamily::Launcher => {
            if let Some(raw) = sight_part_or_title_hint {
                let lower = raw.trim().to_ascii_lowercase();
                if !lower.contains("scope")
                    && lower.contains("torgue")
                    && (lower.contains("sight") || lower.contains("reflex"))
                {
                    return WeaponOpticKind::ReflexSight;
                }
            }
            return WeaponOpticKind::MagnifyingScope;
        }
        WeaponFamily::Pistol
        | WeaponFamily::Shotgun
        | WeaponFamily::Smg
        | WeaponFamily::AssaultRifle => {}
    }

    let Some(raw_hint) = sight_part_or_title_hint else {
        return WeaponOpticKind::IronSights;
    };
    let lower = raw_hint.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return WeaponOpticKind::IronSights;
    }

    if lower.contains("sight_none") || lower.contains("ironsight") || lower.contains("iron_sight") {
        return WeaponOpticKind::IronSights;
    }

    if lower.contains("scope") {
        return WeaponOpticKind::MagnifyingScope;
    }

    if lower.contains("reflex")
        || lower.contains("holo")
        || lower.contains("reddot")
        || lower.contains("red_dot")
    {
        return WeaponOpticKind::ReflexSight;
    }

    const MANUFACTURERS: [&str; 8] = [
        "hyperion", "jakobs", "dahl", "maliwan", "vladof", "torgue", "tediore", "bandit",
    ];
    let has_sight_prefix = lower.contains("sight_");
    let has_mfg = MANUFACTURERS.iter().any(|m| lower.contains(m)) || lower.contains("tedior");
    if has_sight_prefix || (has_mfg && lower.contains("sight")) {
        return match family {
            WeaponFamily::AssaultRifle => {
                if lower.contains("torgue") || lower.contains("vladof") {
                    WeaponOpticKind::ReflexSight
                } else {
                    WeaponOpticKind::MagnifyingScope
                }
            }
            WeaponFamily::Smg => {
                if lower.contains("bandit") || lower.contains("tedior") {
                    WeaponOpticKind::MagnifyingScope
                } else {
                    WeaponOpticKind::ReflexSight
                }
            }
            WeaponFamily::Pistol => {
                if lower.contains("bandit")
                    || lower.contains("hyperion")
                    || lower.contains("tedior")
                    || lower.contains("vladof")
                {
                    WeaponOpticKind::MagnifyingScope
                } else {
                    WeaponOpticKind::ReflexSight
                }
            }
            WeaponFamily::Shotgun => {
                if lower.contains("bandit")
                    || lower.contains("hyperion")
                    || lower.contains("jakobs")
                    || lower.contains("tedior")
                {
                    WeaponOpticKind::MagnifyingScope
                } else {
                    WeaponOpticKind::ReflexSight
                }
            }
            WeaponFamily::SniperRifle | WeaponFamily::Launcher => WeaponOpticKind::MagnifyingScope,
        };
    }

    WeaponOpticKind::IronSights
}

/// Returns the confirmed Borderlands 2 `AttributeSlotUpgrades.WeaponZoomFOV` `GradeIncrease` for a
/// weapon family and optional sight part name (confirmed across all 40 loaded sights in running
/// `Borderlands2.exe` 2026-12-13 `bl-sdk` probe).
pub fn sight_zoom_grade_increase(family: WeaponFamily, sight_part_hint: Option<&str>) -> u32 {
    let Some(raw) = sight_part_hint else {
        return 0;
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return 0;
    }
    if !(lower.contains("sight") || lower.contains("scope")) {
        return 0;
    }
    if lower.contains("fremington") {
        return 25;
    }
    if lower.contains("sight_none_buffalo")
        || lower.contains("sight_none_longbow")
        || (lower.contains("sight_none")
            && (lower.contains("buffalo") || lower.contains("longbow")))
    {
        return 6;
    }
    if lower.contains("sight_none") || lower.contains("ironsight") || lower.contains("iron_sight") {
        return 0;
    }
    if lower.contains("hyperion") {
        18
    } else if lower.contains("jakobs") {
        14
    } else if lower.contains("maliwan") {
        if family == WeaponFamily::Launcher {
            12
        } else {
            11
        }
    } else if lower.contains("vladof") {
        8
    } else if lower.contains("dahl") {
        7
    } else if lower.contains("tedior") {
        6
    } else if lower.contains("torgue") {
        4
    } else if lower.contains("bandit") {
        3
    } else {
        0
    }
}

/// Computes exact Borderlands 2 `WillowWeapon.ZoomedEndFOV` in degrees from `(family, sight_part_hint)`:
/// `WeaponType.ZoomedEndFOV / (1.0 + 0.13 * GradeIncrease)`, clamped to `10.0..=120.0`.
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe):
/// - `Pistol_Sight_None` (`grade = 0`): `50.0°`
/// - `Pistol_Sight_Dahl` (`grade = 7`): `26.178°`
/// - `Pistol_Sight_Hyperion` (`grade = 18`): `14.970°`
/// - `SG_Sight_Hyperion` (`grade = 18`): `17.964°`
pub fn zoom_fov_for_sight(family: WeaponFamily, sight_part_hint: Option<&str>) -> f32 {
    zoom_fov_for_sight_and_manufacturer(family, None, sight_part_hint)
}

/// Computes exact Borderlands 2 `WillowWeapon.ZoomedEndFOV` in degrees using per-manufacturer Sniper base FOVs
/// (Hyperion `30°`, Jakobs `32°`, Maliwan `34°`, Dahl `36°`, Vladof `38°`; cooked `Startup.upk`) divided by
/// `1.0 + 0.13 * GradeIncrease`, clamped to `10.0..=120.0`.
pub fn zoom_fov_for_sight_and_manufacturer(
    family: WeaponFamily,
    manufacturer: Option<&str>,
    sight_part_hint: Option<&str>,
) -> f32 {
    let base = AdsState::default_zoom_fov_for_manufacturer(family, manufacturer);
    let grade = sight_zoom_grade_increase(family, sight_part_hint);
    let divisor = 1.0 + WEAPON_ZOOM_FOV_GRADE_SLOPE * (grade as f32);
    let fov = base / divisor;
    if fov.is_finite() {
        fov.clamp(10.0, 120.0)
    } else {
        base
    }
}

/// Returns `ZoomedRecoilAnimScale` for a weapon manufacturer (`0.9` for Maliwan per `WEAPON_VISUALS.md` section 23;
/// class default `0.1` otherwise).
pub fn zoomed_recoil_anim_scale_for_manufacturer(manufacturer: Option<&str>) -> f32 {
    if manufacturer.is_some_and(|m| m.to_ascii_lowercase().contains("maliwan")) {
        MALIWAN_ZOOMED_RECOIL_ANIM_SCALE
    } else {
        DEFAULT_ZOOMED_RECOIL_ANIM_SCALE
    }
}

/// Returns the live-confirmed Borderlands 2 ADS foot-speed attribute modifier
/// (`ZoomExternalAttributeEffects`) for an optional weapon sight part name.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (`lane/wf1-native-scopes-and-ads-parity`).
///
/// Confirmed in running `Borderlands2.exe` (`docs/verification/WAVE_DE_REALGAME_PARITY.md`,
/// 2026-12-13 `bl-sdk` live probe across all 40 loaded sight parts):
/// - `-3.0` on `FremingtonsEdge` (`Sniper_Sight_Hyperion_FremingtonsEdge`)
/// - `-1.0` on `Buffalo` / `Longbow` (`Sniper_Sight_None_Buffalo`, `Sniper_Sight_None_Longbow`)
/// - `0.0` on iron sights / `None` (`*_Sight_None`, `IronSight`, non-sight parts, or `None`)
/// - `-2.0` on all other standard sights / scopes
pub fn ads_foot_speed_modifier(sight_part: Option<&str>) -> f32 {
    let Some(raw) = sight_part else {
        return 0.0;
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || !(lower.contains("sight") || lower.contains("scope")) {
        return 0.0;
    }
    if lower.contains("fremington") {
        return -3.0;
    }
    if lower.contains("buffalo") || lower.contains("longbow") {
        return -1.0;
    }
    if lower.contains("sight_none") || lower.contains("ironsight") || lower.contains("iron_sight") {
        return 0.0;
    }
    -2.0
}

/// Maps [`ads_foot_speed_modifier`] onto a safe host movement-speed multiplier clamped in
/// `0.25..=1.0` (`1.0` for iron/none `0.0`, `0.75` for Buffalo/Longbow `-1.0`, `0.50` for
/// standard sights `-2.0`, `0.25` for Fremington's Edge `-3.0`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1.
///
/// **Status (`AGENTS.md` rule 7):** Underlying modifier values (`0.0`, `-1.0`, `-2.0`, `-3.0`)
/// are live-confirmed (`docs/verification/WAVE_DE_REALGAME_PARITY.md`); this linear host
/// movement-speed scale curve (`(1.0 + 0.25 * modifier).clamp(0.25, 1.0)`) is **UNVERIFIED**
/// in the running game.
pub fn ads_foot_speed_scale(sight_part: Option<&str>) -> f32 {
    let modifier = ads_foot_speed_modifier(sight_part);
    if !modifier.is_finite() {
        return 1.0;
    }
    (1.0 + 0.25 * modifier).clamp(0.25, 1.0)
}

/// Returns the live-confirmed Borderlands 2 ADS weapon spread attribute modifier
/// (`ZoomWeaponAttributeEffects`) for an optional weapon sight part name.
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Lane WF1 (`lane/wf1-native-scopes-and-ads-parity`).
///
/// Confirmed in running `Borderlands2.exe` (`docs/verification/WAVE_DE_REALGAME_PARITY.md`,
/// 2026-12-13 `bl-sdk` live probe across all 40 loaded sight parts):
/// - Jakobs sights: `-0.5`
/// - Hyperion sights (including `FremingtonsEdge`): `-0.4`
/// - Dahl sights: `-0.3`
/// - Shotgun Bandit (`SG_Sight_Bandit`) and `SG_Sight_None`: `-0.25`
/// - Maliwan and Torgue sights: `-0.2`
/// - Vladof sights: `-0.15`
/// - `0.0` otherwise (`None`, empty, non-sight parts, other `*_Sight_None`, non-shotgun Bandit, Tediore)
pub fn ads_spread_modifier(sight_part: Option<&str>) -> f32 {
    let Some(raw) = sight_part else {
        return 0.0;
    };
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || !(lower.contains("sight") || lower.contains("scope")) {
        return 0.0;
    }
    let is_shotgun = lower.contains("sg_") || lower.contains("shotgun");
    if lower.contains("sight_none") || lower.contains("ironsight") || lower.contains("iron_sight") {
        return if is_shotgun && lower.contains("sight_none") {
            -0.25
        } else {
            0.0
        };
    }
    if lower.contains("jakobs") {
        -0.5
    } else if lower.contains("hyperion") || lower.contains("fremington") {
        -0.4
    } else if lower.contains("dahl") {
        -0.3
    } else if is_shotgun && lower.contains("bandit") {
        -0.25
    } else if lower.contains("maliwan") || lower.contains("torgue") {
        -0.2
    } else if lower.contains("vladof") {
        -0.15
    } else {
        0.0
    }
}

/// Cooked horizontal `GlobalsDefinition.UnarmedFirstPersonFOV` in degrees
/// (`docs/verification/NATIVE_WEAPON_VISUALS.md` section 4).
pub const UNARMED_FIRST_PERSON_FOV_DEG: f32 = 60.0;

/// First-person foreground weapon/arms FOV (`WeaponTypeDefinition.FirstPersonMeshFOV`) in degrees for each
/// Borderlands 2 [`WeaponFamily`].
///
/// **Verification status (`AGENTS.md` rule 7):**
/// - `WeaponFamily::Pistol` (`45.0°`), `WeaponFamily::Shotgun` (`45.0°`), `WeaponFamily::AssaultRifle` (`45.0°`),
///   and `WeaponFamily::Smg` (`50.0°`): read from cooked `Startup.upk` `WeaponTypeDefinition.FirstPersonMeshFOV`
///   and live-confirmed `ForegroundFOV` (`docs/verification/WEAPON_VISUALS.md` section 10,
///   `docs/verification/NATIVE_WEAPON_VISUALS.md` section 4).
/// - `WeaponFamily::SniperRifle` (`45.0°`) and `WeaponFamily::Launcher` (`45.0°`): **UNVERIFIED** host defaults
///   matching base weapon `FirstPersonMeshFOV`.
pub const fn foreground_fov_deg_for_family(family: WeaponFamily) -> f32 {
    match family {
        WeaponFamily::Pistol | WeaponFamily::Shotgun | WeaponFamily::AssaultRifle => 45.0,
        WeaponFamily::Smg => 50.0,
        // UNVERIFIED host defaults matching base weapon FirstPersonMeshFOV.
        WeaponFamily::SniperRifle | WeaponFamily::Launcher => 45.0,
    }
}

/// Sniper rifle ADS breathing sway peak horizontal yaw amplitude, degrees (`UNVERIFIED` host feel).
pub const ADS_SWAY_SNIPER_YAW_DEG: f64 = 0.45;
/// Sniper rifle ADS breathing sway peak vertical pitch amplitude, degrees (`UNVERIFIED` host feel).
pub const ADS_SWAY_SNIPER_PITCH_DEG: f64 = 0.42;
/// Crouch damping multiplier applied to ADS breathing sway at full crouch (`0.45` = 55% damping; `UNVERIFIED`).
pub const ADS_SWAY_CROUCH_SCALE: f64 = 0.45;
/// Periodic wrap modulus for continuous ADS sway time, seconds, keeping long sessions numerically tight (`UNVERIFIED`).
pub const ADS_SWAY_TIME_WRAP_S: f64 = 10_000.0;

/// Peak ADS breathing sway `(yaw_deg, pitch_deg)` for each weapon family (`UNVERIFIED` host feel):
/// - Sniper rifles: gentle figure-8 breathing sway (`~0.42..0.45 deg` peak);
/// - Launchers / ARs / Shotguns / SMGs / Pistols: subtle micro-sway (`~0.04..0.08 deg` peak).
pub const fn ads_sway_peak_deg_for_family(family: WeaponFamily) -> (f64, f64) {
    match family {
        WeaponFamily::SniperRifle => (ADS_SWAY_SNIPER_YAW_DEG, ADS_SWAY_SNIPER_PITCH_DEG),
        WeaponFamily::Launcher => (0.08, 0.07),
        WeaponFamily::AssaultRifle => (0.06, 0.055),
        WeaponFamily::Shotgun => (0.06, 0.055),
        WeaponFamily::Smg => (0.05, 0.048),
        WeaponFamily::Pistol => (0.045, 0.043),
    }
}

/// Fundamental ADS breathing sway frequency in Hz for each weapon family (`UNVERIFIED` host feel).
pub const fn ads_sway_freq_hz_for_family(family: WeaponFamily) -> f64 {
    match family {
        WeaponFamily::SniperRifle => 0.25,
        WeaponFamily::Launcher => 0.28,
        WeaponFamily::AssaultRifle | WeaponFamily::Shotgun => 0.30,
        WeaponFamily::Smg | WeaponFamily::Pistol => 0.32,
    }
}

/// Deterministic smooth ADS / sniper scope breathing sway evaluator returning `(yaw_rad, pitch_rad)`
/// driven by continuous `time_s` via `ow_core::num::{sin_f64, cos_f64}` (`UNVERIFIED` host feel).
///
/// - Returns exact `(0.0, 0.0)` when `ads_blend <= 0.0` (hipfire) or on non-finite inputs.
/// - Smoothly scales amplitude by `smoothstep(ads_blend)` during ADS entry/exit and damps further by
///   `crouch_factor` (`0.0` standing -> `1.0x`, `1.0` crouched -> [`ADS_SWAY_CROUCH_SCALE`]).
/// - Uses a Lissajous figure-8 breathing wave (`yaw = sin(theta)`, `pitch = 0.85 * sin(2*theta) + 0.15 * cos(3*theta)`),
///   strictly bounded within `±ads_sway_peak_deg_for_family(family)`.
pub fn evaluate_ads_sway_rad(
    family: WeaponFamily,
    ads_blend: f32,
    time_s: f64,
    crouch_factor: f32,
) -> (f32, f32) {
    if !ads_blend.is_finite() || ads_blend <= 0.0 || !time_s.is_finite() {
        return (0.0, 0.0);
    }
    let blend = f64::from(smoothstep_01(ads_blend));
    if blend <= 0.0 {
        return (0.0, 0.0);
    }
    let crouch = if crouch_factor.is_finite() {
        f64::from(crouch_factor.clamp(0.0, 1.0))
    } else {
        0.0
    };
    let crouch_scale = 1.0 - (1.0 - ADS_SWAY_CROUCH_SCALE) * crouch;
    let (yaw_deg, pitch_deg) = ads_sway_peak_deg_for_family(family);
    let freq = ads_sway_freq_hz_for_family(family);
    let phase_turns = (time_s.rem_euclid(ADS_SWAY_TIME_WRAP_S) * freq).rem_euclid(1.0);
    let theta = phase_turns * std::f64::consts::TAU;
    let yaw_wave = sin_f64(theta);
    let pitch_wave = 0.85 * sin_f64(2.0 * theta) + 0.15 * cos_f64(3.0 * theta);
    let yaw_rad = yaw_deg.to_radians() * blend * crouch_scale * yaw_wave;
    let pitch_rad = pitch_deg.to_radians() * blend * crouch_scale * pitch_wave;
    let yaw_f32 = if yaw_rad.is_finite() { yaw_rad as f32 } else { 0.0 };
    let pitch_f32 = if pitch_rad.is_finite() { pitch_rad as f32 } else { 0.0 };
    (yaw_f32, pitch_f32)
}

/// Smooth Aim Down Sights (ADS) zoom, accuracy-pool scaling, recoil-anim scaling, breathing sway, and scoped-lens
/// overlay controller (lanes WD1 / WE1 / P3-VIEWMODEL / WB-5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdsState {
    pub aiming: bool,
    /// Normalized ADS transition blend in `0.0..=1.0` (`0.0` = hip-fire, `1.0` = fully aimed).
    pub blend: f32,
    /// Weapon `ZoomedEndFOV` parameter in degrees when fully aimed.
    pub zoom_fov_deg: f32,
    weapon_family: WeaponFamily,
    optic_kind: WeaponOpticKind,
    /// Per-weapon `ZoomedRecoilAnimScale` (`0.1` class default, `0.9` Maliwan; `NATIVE_WEAPON_TRIGGER_AMMO.md` sec 5).
    zoomed_recoil_anim_scale: f32,
    /// Continuous weapon clock in seconds (wrapped modulo [`ADS_SWAY_TIME_WRAP_S`]) driving deterministic ADS sway.
    sway_time_s: f64,
    /// Continuous crouch blend in `0.0..=1.0` (`0.0` standing, `1.0` crouched) damping ADS breathing sway.
    crouch_factor: f32,
}

impl Default for AdsState {
    fn default() -> Self {
        Self::new(WeaponFamily::Pistol)
    }
}

impl AdsState {
    /// Creates an un-aimed [`AdsState`] initialized with the default zoom FOV and inferred optic kind for `family`.
    pub fn new(family: WeaponFamily) -> Self {
        let optic_kind = infer_weapon_optic_kind(family, None);
        Self {
            aiming: false,
            blend: 0.0,
            zoom_fov_deg: Self::zoom_fov_for(family, optic_kind),
            weapon_family: family,
            optic_kind,
            zoomed_recoil_anim_scale: DEFAULT_ZOOMED_RECOIL_ANIM_SCALE,
            sway_time_s: 0.0,
            crouch_factor: 0.0,
        }
    }

    /// Default ADS zoom FOV (`WeaponTypeDefinition.ZoomedEndFOV`) in degrees for each Borderlands 2 weapon family.
    ///
    /// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe & cooked `Startup.upk` across all 33
    /// `WeaponTypeDefinition`s): Shotgun `60.0`, Pistol `50.0`, AssaultRifle `45.0`, Smg `45.0`,
    /// Launcher `45.0`, SniperRifle `30.0..=38.0` (Jakobs default `32.0`; use [`Self::default_zoom_fov_for_manufacturer`]
    /// for per-brand Sniper base FOVs).
    pub const fn default_zoom_fov(family: WeaponFamily) -> f32 {
        match family {
            WeaponFamily::SniperRifle => 32.0,
            WeaponFamily::Launcher => 45.0,
            WeaponFamily::AssaultRifle => 45.0,
            WeaponFamily::Smg => 45.0,
            WeaponFamily::Pistol => 50.0,
            WeaponFamily::Shotgun => 60.0,
        }
    }

    /// Default ADS zoom FOV (`WeaponTypeDefinition.ZoomedEndFOV`) in degrees with per-manufacturer Sniper base FOVs
    /// from cooked `Startup.upk` (Hyperion `30°`, Jakobs `32°`, Maliwan `34°`, Dahl `36°`, Vladof `38°`).
    pub fn default_zoom_fov_for_manufacturer(family: WeaponFamily, manufacturer: Option<&str>) -> f32 {
        if family == WeaponFamily::SniperRifle
            && let Some(raw) = manufacturer
        {
            let lower = raw.trim().to_ascii_lowercase();
            if lower.contains("hyperion") {
                return 30.0;
            } else if lower.contains("jakobs") {
                return 32.0;
            } else if lower.contains("maliwan") {
                return 34.0;
            } else if lower.contains("dahl") {
                return 36.0;
            } else if lower.contains("vladof") {
                return 38.0;
            }
        }
        Self::default_zoom_fov(family)
    }

    /// ADS zoom FOV in degrees when a weapon mounts a [`WeaponOpticKind::MagnifyingScope`].
    ///
    /// Uses confirmed live `WeaponTypeDefinition.ZoomedEndFOV` baselines (`32.0` Sniper, `45.0` Launcher)
    /// and a slightly tighter scoped zoom for AR/SMG/Pistol/Shotgun (`UNVERIFIED` per-sight delta; base
    /// family `ZoomedEndFOV` confirmed in running `Borderlands2.exe` 2026-12-13).
    pub const fn scoped_zoom_fov(family: WeaponFamily) -> f32 {
        match family {
            WeaponFamily::SniperRifle => 32.0,
            WeaponFamily::AssaultRifle => 40.0,
            WeaponFamily::Smg => 42.0,
            WeaponFamily::Pistol => 45.0,
            WeaponFamily::Shotgun => 54.0,
            WeaponFamily::Launcher => 45.0,
        }
    }

    /// Resolves zoom FOV in degrees for `(family, optic_kind)`.
    pub const fn zoom_fov_for(family: WeaponFamily, kind: WeaponOpticKind) -> f32 {
        match kind {
            WeaponOpticKind::MagnifyingScope => Self::scoped_zoom_fov(family),
            WeaponOpticKind::IronSights | WeaponOpticKind::ReflexSight => {
                Self::default_zoom_fov(family)
            }
        }
    }

    /// Updates the weapon family. Same-family calls are a no-op so per-tick callers do not clobber a
    /// slot-configured [`WeaponOpticKind`]; changing family resets `optic_kind` to the new family's
    /// default and recomputes [`AdsState::zoom_fov_deg`].
    pub fn set_weapon_family(&mut self, family: WeaponFamily) {
        if self.weapon_family == family {
            return;
        }
        self.weapon_family = family;
        self.optic_kind = infer_weapon_optic_kind(family, None);
        self.zoom_fov_deg = Self::zoom_fov_for(family, self.optic_kind);
    }

    /// Atomically sets both weapon family and optical sight category, updating [`AdsState::zoom_fov_deg`]
    /// cleanly regardless of whether the family changed.
    pub fn set_weapon_family_and_optic(&mut self, family: WeaponFamily, kind: WeaponOpticKind) {
        self.weapon_family = family;
        self.optic_kind = kind;
        self.zoom_fov_deg = Self::zoom_fov_for(family, kind);
    }

    /// Active optical sight category for this weapon (defaults to [`WeaponOpticKind::IronSights`] for non-sniper
    /// / non-launcher weapons).
    pub const fn optic_kind(&self) -> WeaponOpticKind {
        self.optic_kind
    }

    /// Sets the active optical sight category and tightens [`AdsState::zoom_fov_deg`] to
    /// [`AdsState::scoped_zoom_fov`] when [`WeaponOpticKind::MagnifyingScope`] is active (restoring
    /// [`AdsState::default_zoom_fov`] for iron/reflex sights; **UNVERIFIED** host stand-in).
    pub fn set_optic_kind(&mut self, kind: WeaponOpticKind) {
        self.optic_kind = kind;
        self.zoom_fov_deg = Self::zoom_fov_for(self.weapon_family, kind);
    }

    /// Sets an explicit zoom FOV in degrees (finite values clamped to `10.0..=120.0`).
    pub fn set_zoom_fov_deg(&mut self, fov_deg: f32) {
        if fov_deg.is_finite() {
            self.zoom_fov_deg = fov_deg.clamp(10.0, 120.0);
        }
    }

    /// Sets whether the player is currently holding/toggling Aim Down Sights.
    pub fn set_aiming(&mut self, aiming: bool) {
        self.aiming = aiming;
    }

    /// Advances [`AdsState::blend`] smoothly over `dt` seconds (`0.20 s` in, `0.20 s` out; NaN/Inf-safe) and
    /// increments continuous ADS breathing sway time.
    pub fn step(&mut self, dt: f32) {
        let cur = if self.blend.is_finite() { self.blend.clamp(0.0, 1.0) } else { 0.0 };
        if !(dt.is_finite() && dt > 0.0) {
            self.blend = cur;
            return;
        }
        self.sway_time_s = wrap_time_add(self.sway_time_s, f64::from(dt), ADS_SWAY_TIME_WRAP_S);
        let next = if self.aiming {
            cur + dt / ADS_IN_DURATION_S
        } else {
            cur - dt / ADS_OUT_DURATION_S
        };
        self.blend = if next.is_finite() { next.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// Active [`WeaponFamily`] configured on this ADS controller.
    pub const fn weapon_family(&self) -> WeaponFamily {
        self.weapon_family
    }

    /// Continuous ADS sway phase clock in seconds.
    pub fn sway_time_s(&self) -> f64 {
        self.sway_time_s
    }

    /// Updates continuous crouch blend in `0.0..=1.0` (`0.0` standing, `1.0` crouched) for ADS breathing sway damping.
    pub fn set_crouch_factor(&mut self, crouch_factor: f32) {
        self.crouch_factor = if crouch_factor.is_finite() {
            crouch_factor.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// Updates binary crouch state (`true` -> `1.0`, `false` -> `0.0`) for ADS breathing sway damping.
    pub fn set_crouched(&mut self, crouched: bool) {
        self.crouch_factor = if crouched { 1.0 } else { 0.0 };
    }

    /// Current crouch damping blend in `0.0..=1.0`.
    pub fn crouch_factor(&self) -> f32 {
        self.crouch_factor
    }

    /// Smooth deterministic ADS breathing sway `(yaw_rad, pitch_rad)` driven by continuous weapon time
    /// (`0.0` at hipfire, figure-8 breathing sway on snipers, subtle micro-sway on other families; `UNVERIFIED`).
    pub fn ads_sway_offsets_rad(&self) -> (f32, f32) {
        self.ads_sway_offsets_rad_with_crouch(self.crouch_factor)
    }

    /// Smooth deterministic ADS breathing sway `(yaw_rad, pitch_rad)` with an explicit `crouch_factor` in `0.0..=1.0`
    /// (`UNVERIFIED` host feel).
    pub fn ads_sway_offsets_rad_with_crouch(&self, crouch_factor: f32) -> (f32, f32) {
        evaluate_ads_sway_rad(self.weapon_family, self.blend, self.sway_time_s, crouch_factor)
    }

    /// Smooth deterministic ADS breathing sway `(yaw_ru, pitch_ru)` converted to UE3 rotator units (`65536 / TAU`)
    /// so `play.rs` / `camera.rs` can add it directly as a pure view offset (`UNVERIFIED` host feel).
    pub fn ads_sway_offsets_rotator_units(&self, crouch_factor: f32) -> (i32, i32) {
        let (yaw_rad, pitch_rad) = self.ads_sway_offsets_rad_with_crouch(crouch_factor);
        let rad_to_ru = 65_536.0 / std::f64::consts::TAU;
        let yaw_ru = trunc_i32_f64((f64::from(yaw_rad) * rad_to_ru).clamp(-16_384.0, 16_384.0).round());
        let pitch_ru = trunc_i32_f64((f64::from(pitch_rad) * rad_to_ru).clamp(-16_384.0, 16_384.0).round());
        (yaw_ru, pitch_ru)
    }

    /// Smoothstepped ADS blend weight in `0.0..=1.0`.
    pub fn smooth_blend(&self) -> f32 {
        smoothstep_01(self.blend)
    }

    /// Full-screen magnifying scope lens overlay opacity in `0.0..=1.0` (lane WE1; **UNVERIFIED** host stand-in).
    ///
    /// Returns `0.0` unless [`AdsState::optic_kind`] is [`WeaponOpticKind::MagnifyingScope`]; smoothly ramps
    /// `0.0 -> 1.0` via `smoothstep` as [`AdsState::blend`] traverses `0.72..=0.92`.
    pub fn scope_overlay_alpha(&self) -> f32 {
        if self.optic_kind != WeaponOpticKind::MagnifyingScope || !self.blend.is_finite() {
            return 0.0;
        }
        let t = ((self.blend - 0.72) / (0.92 - 0.72)).clamp(0.0, 1.0);
        smoothstep_01(t)
    }

    /// Whether the 1st-person arms + weapon viewmodel should be hidden while looking through a magnifying scope.
    ///
    /// Confirmed via `WillowWeapon.DisplayScope` in `WillowGame.upk`: when `IsScoped()` is true and zoom engages,
    /// both `Weapon.FirstPersonMesh.SetHidden(true)` and `WillowPlayerPawn.Arms.SetHidden(true)` hide together
    /// alongside `WeaponScopeGFxMovie.InitializeFromWeapon(self, true)`.
    pub fn should_hide_viewmodel(&self) -> bool {
        self.scope_overlay_alpha() >= 0.55
    }

    /// Whether the outer hip-fire crosshair (`p1.crosshairs.outer._visible`) should be hidden while aiming down sights.
    ///
    /// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` 16 ms zoom trace): `p1.crosshairs._visible`
    /// remains `true` while `p1.crosshairs.outer._visible` flips `false` once full ADS zoom completes
    /// (`ZST_Zoomed`, `self.blend >= 0.90`).
    pub fn should_hide_hip_crosshair(&self) -> bool {
        self.blend.is_finite() && self.blend >= 0.90
    }

    /// Optical magnification ratio `tan(GlobalDefaultFOV / 2) / tan(ZoomedEndFOV / 2)` eased along BL2's
    /// `ZoomedFOVLerpPct = 0.35` raise curve, clamped to `1.0..=12.0` (`docs/verification/WEAPON_VISUALS.md`
    /// section 24: matches live hip-to-zoom ratios `1.69x` Rifle `45°`, `1.21x` Shotgun `60°`, `1.50x` Pistol `50°`,
    /// `2.44x` Sniper `32°`).
    pub fn zoom_magnification(&self, base_fov_deg: f32) -> f32 {
        let _base = if base_fov_deg.is_finite() && base_fov_deg > 1.0 && base_fov_deg < 180.0 {
            base_fov_deg
        } else {
            BL2_REFERENCE_FOV_SETTING_DEG
        };
        let zoom = if self.zoom_fov_deg.is_finite() && self.zoom_fov_deg > 1.0 && self.zoom_fov_deg < 180.0 {
            self.zoom_fov_deg
        } else {
            return 1.0;
        };
        let b = self.zoom_effect();
        let start = 1.0 - ADS_FOV_LERP_PCT;
        let fov_t = ((b - start) / ADS_FOV_LERP_PCT).clamp(0.0, 1.0);
        let s = f64::from(smoothstep_01(fov_t));
        let tan_default = tan_f64(f64::from(BL2_GLOBAL_DEFAULT_FOV_DEG).to_radians() * 0.5);
        let tan_zoom = tan_f64(f64::from(zoom).to_radians() * 0.5);
        if !(tan_default.is_finite() && tan_zoom.is_finite() && tan_zoom > 1e-6) {
            return 1.0;
        }
        let full_mag = (tan_default / tan_zoom).clamp(1.0, 12.0);
        let ratio = (1.0 + (full_mag - 1.0) * s) as f32;
        if ratio.is_finite() {
            ratio.clamp(1.0, 12.0)
        } else {
            1.0
        }
    }

    /// Configures `ZoomedRecoilAnimScale` (`0.1` default, `0.9` Maliwan; `NATIVE_WEAPON_TRIGGER_AMMO.md` section 5).
    pub fn with_zoomed_recoil_anim_scale(mut self, scale: f32) -> Self {
        self.set_zoomed_recoil_anim_scale(scale);
        self
    }

    /// Updates `ZoomedRecoilAnimScale` in place (non-finite or negative values ignored).
    pub fn set_zoomed_recoil_anim_scale(&mut self, scale: f32) {
        if scale.is_finite() && scale >= 0.0 {
            self.zoomed_recoil_anim_scale = scale.clamp(0.0, 2.0);
        }
    }

    /// Active `ZoomedRecoilAnimScale` (`0.1` default, `0.9` Maliwan).
    pub const fn zoomed_recoil_anim_scale(&self) -> f32 {
        self.zoomed_recoil_anim_scale
    }

    /// Sets `ZoomedRecoilAnimScale` from a weapon manufacturer name (`0.9` Maliwan, `0.1` default;
    /// `WEAPON_VISUALS.md` section 23).
    pub fn set_manufacturer_recoil_scale(&mut self, manufacturer: Option<&str>) {
        self.set_zoomed_recoil_anim_scale(zoomed_recoil_anim_scale_for_manufacturer(manufacturer));
    }

    /// Linear `ZoomEffect` in `0.0..=1.0` over `ZoomTime` (`0.20 s`, `NATIVE_WEAPON_TRIGGER_AMMO.md` section 4A).
    pub fn zoom_effect(&self) -> f32 {
        if self.blend.is_finite() {
            self.blend.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Player accuracy-pool cone scale `1.0 - ZoomEffect`: `1.0` at hip, vanishing to `0.0` at full ADS
    /// (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 4A, `ow_combat::firing::accuracy_offset`).
    pub fn accuracy_pool_scale(&self) -> f32 {
        1.0 - self.zoom_effect()
    }

    /// Clamped dynamic accuracy-pool cone scale `(1.0 - ZoomEffect).clamp(0.0, 1.0)` for ADS spread wiring
    /// alongside `PlayWorld::effective_ads_spread_multiplier`.
    pub fn dynamic_accuracy_pool_scale(&self) -> f32 {
        (1.0 - self.zoom_effect()).clamp(0.0, 1.0)
    }

    /// Target horizontal world FOV at full ADS using Borderlands 2's vertical tangent-scale formula anchored to
    /// `base_fov_deg` ([`aimed_fov_deg_vertical_tangent`]; `WEAPON_VISUALS.md` section 24).
    pub fn aimed_fov_deg_vertical_tangent(&self, base_fov_deg: f32, aspect: f32) -> f32 {
        let base = if base_fov_deg.is_finite() && base_fov_deg > 1.0 && base_fov_deg < 180.0 {
            base_fov_deg
        } else {
            BL2_REFERENCE_FOV_SETTING_DEG
        };
        aimed_fov_deg_vertical_tangent(self.zoom_fov_deg, aspect, base, base)
    }

    /// Effective horizontal FOV in degrees for an explicit viewport `aspect`, following Borderlands 2's confirmed
    /// `ZoomedFOVLerpPct = 0.35` hold-then-narrow curve and vertical tangent-scale target
    /// ([`aimed_fov_deg_vertical_tangent`]; `WEAPON_VISUALS.md` section 24).
    pub fn effective_fov_deg_with_aspect(&self, base_fov_deg: f32, aspect: f32) -> f32 {
        let base = if base_fov_deg.is_finite() && base_fov_deg > 0.0 {
            base_fov_deg
        } else {
            BL2_REFERENCE_FOV_SETTING_DEG
        };
        let target_zoom = self.aimed_fov_deg_vertical_tangent(base, aspect);
        let b = self.zoom_effect();
        let start = 1.0 - ADS_FOV_LERP_PCT;
        let fov_t = ((b - start) / ADS_FOV_LERP_PCT).clamp(0.0, 1.0);
        let s = smoothstep_01(fov_t);
        base + (target_zoom - base) * s
    }

    /// Effective horizontal FOV in degrees at default 16:9 aspect (`BL2_DEFAULT_ASPECT_RATIO`), following
    /// Borderlands 2's confirmed `ZoomedFOVLerpPct = 0.35` curve and `70°`-baseline vertical tangent-scale target
    /// (every family with `zoom_fov_deg < 70°` zooms IN strictly below `base_fov_deg`).
    pub fn effective_fov_deg(&self, base_fov_deg: f32) -> f32 {
        self.effective_fov_deg_with_aspect(base_fov_deg, BL2_DEFAULT_ASPECT_RATIO)
    }

    /// UE3 `FOVScale` mouse sensitivity multiplier `tan(effective_fov / 2) / tan(base_fov / 2)` clamped to
    /// `0.05..=1.0`, so aiming down sights smoothly slows camera turn rate proportional to optical magnification.
    pub fn fov_sensitivity_scale(&self, base_fov_deg: f64) -> f64 {
        let base = if base_fov_deg.is_finite() && base_fov_deg > 1.0 && base_fov_deg < 180.0 {
            base_fov_deg
        } else {
            f64::from(BL2_REFERENCE_FOV_SETTING_DEG)
        };
        let eff = f64::from(self.effective_fov_deg(base as f32));
        let denom = tan_f64(base.to_radians() * 0.5);
        let numer = tan_f64(eff.to_radians() * 0.5);
        if !(denom.is_finite() && numer.is_finite() && denom > 1e-6) {
            return 1.0;
        }
        (numer / denom).clamp(0.05, 1.0)
    }

    /// Controller `GetFOVAngle()` in BL2's native un-widened angle space (`BL2_GLOBAL_DEFAULT_FOV_DEG = 70.0°` at
    /// hip down to `zoom_fov_deg` at full ADS over `ZoomedFOVLerpPct = 0.35`), for `AddWeaponKick`'s
    /// `fov_ratio = tan(FOV / 2) / tan(DefaultFOV / 2)` (`NATIVE_WEAPON_FIRING.md` section 1.6).
    pub fn bl2_fov_angle_deg(&self) -> f64 {
        let base = f64::from(BL2_GLOBAL_DEFAULT_FOV_DEG);
        let zoom = if self.zoom_fov_deg.is_finite() && self.zoom_fov_deg > 1.0 && self.zoom_fov_deg < 179.0 {
            f64::from(self.zoom_fov_deg)
        } else {
            return base;
        };
        let b = self.zoom_effect();
        let start = 1.0 - ADS_FOV_LERP_PCT;
        let fov_t = ((b - start) / ADS_FOV_LERP_PCT).clamp(0.0, 1.0);
        let s = f64::from(smoothstep_01(fov_t));
        base + (zoom - base) * s
    }

    /// Player accuracy-pool spread multiplier (`1.0 - ZoomEffect`: `1.0` at hip, vanishing to `0.0` at full ADS;
    /// `NATIVE_WEAPON_TRIGGER_AMMO.md` section 4A).
    pub fn spread_multiplier(&self) -> f32 {
        self.accuracy_pool_scale()
    }

    /// Zoomed recoil animation scale (`1.0 + (ZoomedRecoilAnimScale - 1.0) * ZoomEffect`: `1.0` at hip down to
    /// `0.1` default / `0.9` Maliwan at full ADS; `NATIVE_WEAPON_TRIGGER_AMMO.md` section 5).
    pub fn recoil_multiplier(&self) -> f32 {
        let z = self.zoom_effect();
        1.0 + (self.zoomed_recoil_anim_scale - 1.0) * z
    }
}

/// Phase of a first-person melee strike (`V`) cycle (lane WD1; **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MeleePhase {
    #[default]
    Ready,
    Windup,
    Active,
    Recovery,
}

/// Strike event emitted once when a [`MeleeState`] transitions from windup into its active hit window
/// (`docs/verification/CONTROLS.md`: windup `0.30 s`, lockout `0.70 s`, momentum `10,000`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeleeStrikeEvent {
    pub range_uu: f32,
    pub damage: f32,
    /// Horizontal knockback velocity at standard pawn mass (`100.0 uu/s` at Mass `100` from `10,000` momentum).
    pub knockback_uu: f32,
    /// Live-confirmed horizontal melee knockback momentum (`10,000.0`; `docs/verification/CONTROLS.md`).
    pub momentum: f32,
    pub stagger: bool,
}

impl MeleeStrikeEvent {
    /// Computes horizontal knockback velocity in uu/s for a victim of mass `target_mass` via
    /// `ow_combat::firing::momentum_velocity` (`momentum / mass`, e.g. `10,000 / 100 = 100 uu/s`).
    pub fn knockback_velocity_uu_per_s(&self, target_mass: f32) -> f32 {
        let m = if self.momentum.is_finite() && self.momentum >= 0.0 {
            f64::from(self.momentum)
        } else {
            f64::from(MELEE_KNOCKBACK_MOMENTUM)
        };
        let mass = if target_mass.is_finite() {
            f64::from(target_mass)
        } else {
            f64::from(MELEE_DEFAULT_TARGET_MASS)
        };
        let vel = momentum_velocity(&CombatVec3 { x: m, y: 0.0, z: 0.0 }, mass);
        vel.x as f32
    }
}

/// Borderlands 2 melee base damage formula:
/// `20.0 * 1.13^level * (1.0 + skill_melee_mult) * (1.0 + bladed_bonus)`.
///
/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe): Level 8 Maya
/// `D_Attributes.Weapon.WeaponMeleeDamage = 53.16888` (`20.0 * 1.13^8 = 53.16888`).
pub fn melee_base_damage(player_level: u8, skill_melee_mult: f32, bladed_bonus: f32) -> f32 {
    let level = player_level.clamp(1, 80);
    // Deterministic integer power loop (avoids libm `powi`/`powf` per rule N3).
    let mut level_scale = 1.0_f64;
    for _ in 0..level {
        level_scale *= f64::from(MELEE_LEVEL_SCALE_BASE);
    }
    let skill = if skill_melee_mult.is_finite() {
        f64::from(skill_melee_mult.max(0.0))
    } else {
        0.0
    };
    let bladed = if bladed_bonus.is_finite() {
        f64::from(bladed_bonus.max(0.0))
    } else {
        0.0
    };
    let dmg = (f64::from(MELEE_BASE_LEVEL1_DAMAGE) * level_scale * (1.0 + skill) * (1.0 + bladed)) as f32;
    if dmg.is_finite() && dmg >= 0.0 {
        dmg
    } else {
        MELEE_BASE_LEVEL1_DAMAGE
    }
}

/// First-person melee strike (`V`) state machine (`docs/verification/CONTROLS.md`).
///
/// Lifecycle: `Ready` -> `trigger()` -> `Windup` (`0.30 s`, live-confirmed 15/15 swings) -> `Active` (emits
/// [`MeleeStrikeEvent`] once with `10,000` momentum) -> `Recovery` (`0.40 s`, total `0.70 s` matching 21 keys / 30 fps
/// `Melee` clip) -> `Ready`. Refuses overlapping swings while active; remains usable while downed in FFYL.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeleeState {
    pub active_phase: MeleePhase,
    pub cooldown_remaining_s: f32,
    /// Normalized swing progress in `0.0..=1.0` (`0.0` while `Ready`).
    pub swing_t: f32,
    pub hit_pending: bool,
    elapsed_s: f32,
    pending_damage: f32,
    player_level: u8,
}

impl Default for MeleeState {
    fn default() -> Self {
        Self::new(1)
    }
}

impl MeleeState {
    /// Creates a ready [`MeleeState`] for `player_level` (clamped to `1..=80`).
    pub fn new(player_level: u8) -> Self {
        Self {
            active_phase: MeleePhase::Ready,
            cooldown_remaining_s: 0.0,
            swing_t: 0.0,
            hit_pending: false,
            elapsed_s: 0.0,
            pending_damage: 0.0,
            player_level: player_level.clamp(1, 80),
        }
    }

    pub fn player_level(&self) -> u8 {
        self.player_level
    }

    pub fn set_player_level(&mut self, player_level: u8) {
        self.player_level = player_level.clamp(1, 80);
    }

    pub fn is_swinging(&self) -> bool {
        self.active_phase != MeleePhase::Ready
    }

    /// Returns whether a new melee swing can start now, including while `downed` in Fight For Your Life
    /// (`MELEE_USABLE_WHILE_DOWNED == true`, confirmed live in `docs/verification/CONTROLS.md`).
    pub fn can_trigger(&self, downed: bool) -> bool {
        (!downed || MELEE_USABLE_WHILE_DOWNED)
            && self.active_phase == MeleePhase::Ready
            && self.cooldown_remaining_s <= 0.0
    }

    /// Starts a melee strike (usable both standing and downed in FFYL). Returns `false` if already swinging.
    pub fn trigger_with_ffyl(
        &mut self,
        downed: bool,
        bonus_damage_mult: f32,
        bladed_bonus: f32,
    ) -> bool {
        if !self.can_trigger(downed) {
            return false;
        }
        self.trigger_at_level(self.player_level, bonus_damage_mult, bladed_bonus)
    }

    /// Starts a melee strike using the stored `player_level`, `bonus_damage_mult` (skill melee bonus), and
    /// `bladed_bonus` (e.g. `0.5` for a `+50%` bladed bayonet). Returns `false` if already swinging.
    pub fn trigger(&mut self, bonus_damage_mult: f32, bladed_bonus: f32) -> bool {
        self.trigger_at_level(self.player_level, bonus_damage_mult, bladed_bonus)
    }

    /// Starts a melee strike at an explicit `player_level` (`1..=80`). Returns `false` if already swinging.
    pub fn trigger_at_level(&mut self, player_level: u8, bonus_damage_mult: f32, bladed_bonus: f32) -> bool {
        if self.active_phase != MeleePhase::Ready || self.cooldown_remaining_s > 0.0 {
            return false;
        }
        self.player_level = player_level.clamp(1, 80);
        self.active_phase = MeleePhase::Windup;
        self.elapsed_s = 0.0;
        self.cooldown_remaining_s = MELEE_TOTAL_DURATION_S;
        self.swing_t = 0.0;
        self.hit_pending = true;
        self.pending_damage = melee_base_damage(self.player_level, bonus_damage_mult, bladed_bonus);
        true
    }

    /// Advances the melee swing by `dt` seconds (NaN/Inf-safe). Emits [`MeleeStrikeEvent`] exactly once when windup
    /// (`0.30 s`) finishes and the active hit window opens.
    pub fn step(&mut self, dt: f32) -> Option<MeleeStrikeEvent> {
        if !(dt.is_finite() && dt > 0.0) {
            return None;
        }
        if self.active_phase == MeleePhase::Ready {
            self.cooldown_remaining_s = 0.0;
            self.swing_t = 0.0;
            self.hit_pending = false;
            return None;
        }

        self.elapsed_s += dt;
        self.cooldown_remaining_s = (MELEE_TOTAL_DURATION_S - self.elapsed_s).max(0.0);

        if self.elapsed_s < MELEE_WINDUP_S {
            self.active_phase = MeleePhase::Windup;
            self.swing_t = (self.elapsed_s / MELEE_TOTAL_DURATION_S).clamp(0.0, 1.0);
            return None;
        }

        let mut strike = None;
        if self.hit_pending {
            self.hit_pending = false;
            strike = Some(MeleeStrikeEvent {
                range_uu: MELEE_RANGE_UU,
                damage: self.pending_damage,
                knockback_uu: MELEE_KNOCKBACK_UU,
                momentum: MELEE_KNOCKBACK_MOMENTUM,
                stagger: true,
            });
            if self.elapsed_s < MELEE_TOTAL_DURATION_S {
                self.active_phase = MeleePhase::Active;
                self.swing_t = (self.elapsed_s / MELEE_TOTAL_DURATION_S).clamp(0.0, 1.0);
                return strike;
            }
        }

        if self.elapsed_s < MELEE_TOTAL_DURATION_S {
            self.active_phase = MeleePhase::Recovery;
            self.swing_t = (self.elapsed_s / MELEE_TOTAL_DURATION_S).clamp(0.0, 1.0);
        } else {
            self.active_phase = MeleePhase::Ready;
            self.cooldown_remaining_s = 0.0;
            self.swing_t = 0.0;
            self.elapsed_s = 0.0;
            self.hit_pending = false;
        }

        strike
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Normal-Mode Elemental Combat Matrix, DoT Accumulator & Deterministic Proc Helper (W2-GUNPLAY-VM; UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Default Burn (Fire) status-effect duration in seconds (`UNVERIFIED` host rule).
pub const BURN_DOT_DURATION_S: f64 = 5.0;

/// Default Electrocute (Shock) status-effect duration in seconds (`UNVERIFIED` host rule).
pub const ELECTROCUTE_DOT_DURATION_S: f64 = 2.0;

/// Default Corrode (Corrosive) status-effect duration in seconds (`UNVERIFIED` host rule).
pub const CORRODE_DOT_DURATION_S: f64 = 8.0;

/// Default Slag debuff duration in seconds (live-observed `8.0 s` in `docs/verification/WEAPON_PROJECTILES.md`
/// section 4; cooked recipe duration `UNVERIFIED`).
pub const SLAG_DEBUFF_DURATION_S: f64 = 8.0;

/// Incoming non-Slag damage amplification on a slagged target in Normal/True Vault Hunter Mode (`UNVERIFIED` host
/// rule; UVHM `3.0x` not modelled here).
pub const SLAG_AMPLIFICATION_NVHM: f64 = 2.0;

/// BL2 elemental DoT tick period in seconds (`0.33 s`, confirmed live on 94 ticks in
/// `docs/verification/WEAPON_PROJECTILES.md:69`).
pub const DOT_TICK_INTERVAL_S: f64 = DOT_PERIOD;

/// Hard cap on simultaneously active status-effect entries inside [`StatusEffectAccumulator`] (host bound,
/// `UNVERIFIED`).
pub const MAX_ELEMENTAL_DOT_STACKS: usize = 16;

/// Maximum clamped `dt` accepted by a single [`StatusEffectAccumulator::step`] call (host bound, `UNVERIFIED`).
pub const MAX_DOT_STEP_DT_S: f64 = 30.0;

/// Borderlands 2 elemental damage type for the Normal-Mode combat matrix (`UNVERIFIED` host taxonomy matching
/// [`DamageElement`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ElementalType {
    #[default]
    NonElemental,
    Fire,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl ElementalType {
    /// Lossless conversion from [`DamageElement`].
    pub const fn from_damage_element(element: DamageElement) -> Self {
        match element {
            DamageElement::Normal => Self::NonElemental,
            DamageElement::Fire => Self::Fire,
            DamageElement::Shock => Self::Shock,
            DamageElement::Corrosive => Self::Corrosive,
            DamageElement::Slag => Self::Slag,
            DamageElement::Explosive => Self::Explosive,
        }
    }

    /// Lossless conversion into [`DamageElement`].
    pub const fn to_damage_element(self) -> DamageElement {
        match self {
            Self::NonElemental => DamageElement::Normal,
            Self::Fire => DamageElement::Fire,
            Self::Shock => DamageElement::Shock,
            Self::Corrosive => DamageElement::Corrosive,
            Self::Slag => DamageElement::Slag,
            Self::Explosive => DamageElement::Explosive,
        }
    }

    /// Default status-effect duration in seconds (`Burn 5.0 s`, `Electrocute 2.0 s`, `Corrode 8.0 s`,
    /// `Slag 8.0 s`; `0.0` for non-status elements; `UNVERIFIED` host rules except Slag live observation).
    pub const fn default_dot_duration_s(self) -> f64 {
        match self {
            Self::Fire => BURN_DOT_DURATION_S,
            Self::Shock => ELECTROCUTE_DOT_DURATION_S,
            Self::Corrosive => CORRODE_DOT_DURATION_S,
            Self::Slag => SLAG_DEBUFF_DURATION_S,
            Self::NonElemental | Self::Explosive => 0.0,
        }
    }

    /// True if this element can apply a lingering status effect (`Fire`, `Shock`, `Corrosive`, or `Slag`).
    pub const fn has_status_effect(self) -> bool {
        matches!(self, Self::Fire | Self::Shock | Self::Corrosive | Self::Slag)
    }
}

impl From<DamageElement> for ElementalType {
    fn from(element: DamageElement) -> Self {
        Self::from_damage_element(element)
    }
}

impl From<ElementalType> for DamageElement {
    fn from(element: ElementalType) -> Self {
        element.to_damage_element()
    }
}

/// Target defensive surface layer evaluated by [`normal_mode_elemental_multiplier`] (`UNVERIFIED` host model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DefenseSurface {
    #[default]
    Flesh,
    Shield,
    Armor,
}

impl From<crate::projectiles::TargetSurface> for DefenseSurface {
    fn from(surface: crate::projectiles::TargetSurface) -> Self {
        match surface {
            crate::projectiles::TargetSurface::Flesh => Self::Flesh,
            crate::projectiles::TargetSurface::Shield => Self::Shield,
            crate::projectiles::TargetSurface::Armor => Self::Armor,
        }
    }
}

impl From<DefenseSurface> for crate::projectiles::TargetSurface {
    fn from(surface: DefenseSurface) -> Self {
        match surface {
            DefenseSurface::Flesh => Self::Flesh,
            DefenseSurface::Shield => Self::Shield,
            DefenseSurface::Armor => Self::Armor,
        }
    }
}

/// Borderlands 2 Normal Vault Hunter Mode elemental-vs-surface multiplier matrix (`UNVERIFIED` host table;
/// Fire vs Flesh `1.5x` is noted from live observations in `docs/verification/WEAPON_PROJECTILES.md:102`, while
/// Shield, Armor, Corrosive `0.8x` Flesh, Shock `2.0x` Shield, Explosive `0.8x` Shield, and NonElemental `0.8x`
/// Armor entries are `UNVERIFIED` host values).
pub const fn normal_mode_elemental_multiplier(element: ElementalType, surface: DefenseSurface) -> f64 {
    match (element, surface) {
        (ElementalType::NonElemental, DefenseSurface::Flesh) => 1.0,
        (ElementalType::NonElemental, DefenseSurface::Shield) => 1.0,
        (ElementalType::NonElemental, DefenseSurface::Armor) => 0.8,
        (ElementalType::Fire, DefenseSurface::Flesh) => 1.5,
        (ElementalType::Fire, DefenseSurface::Shield) => 0.75,
        (ElementalType::Fire, DefenseSurface::Armor) => 0.75,
        (ElementalType::Shock, DefenseSurface::Flesh) => 1.0,
        (ElementalType::Shock, DefenseSurface::Shield) => 2.0,
        (ElementalType::Shock, DefenseSurface::Armor) => 1.0,
        (ElementalType::Corrosive, DefenseSurface::Flesh) => 0.8,
        (ElementalType::Corrosive, DefenseSurface::Shield) => 0.75,
        (ElementalType::Corrosive, DefenseSurface::Armor) => 1.5,
        (ElementalType::Slag, DefenseSurface::Flesh) => 1.0,
        (ElementalType::Slag, DefenseSurface::Shield) => 1.0,
        (ElementalType::Slag, DefenseSurface::Armor) => 1.0,
        (ElementalType::Explosive, DefenseSurface::Flesh) => 1.0,
        (ElementalType::Explosive, DefenseSurface::Shield) => 0.8,
        (ElementalType::Explosive, DefenseSurface::Armor) => 1.0,
    }
}

/// Computes elemental hit damage for `base_damage` against `surface`, folding in Normal-Mode effectiveness,
/// Slag `2.0x` amplification on non-Slag elements, and an optional critical hit multiplier (`UNVERIFIED` host
/// rule). Returns `0.0` on non-finite or non-positive inputs.
pub fn compute_elemental_damage(
    base_damage: f64,
    element: ElementalType,
    surface: DefenseSurface,
    target_is_slagged: bool,
    crit_multiplier: Option<f64>,
) -> f64 {
    if !(base_damage.is_finite() && base_damage > 0.0) {
        return 0.0;
    }
    let surface_mult = normal_mode_elemental_multiplier(element, surface);
    let slag_mult = if target_is_slagged && element != ElementalType::Slag {
        SLAG_AMPLIFICATION_NVHM
    } else {
        1.0
    };
    let crit_mult = match crit_multiplier {
        Some(c) if c.is_finite() && c > 0.0 => c.clamp(0.0, 100.0),
        Some(_) => return 0.0,
        None => 1.0,
    };
    let out = base_damage * surface_mult * slag_mult * crit_mult;
    if out.is_finite() && out > 0.0 { out } else { 0.0 }
}

/// Deterministic elemental status-effect proc check from a pre-drawn unit roll in `[0.0, 1.0]` (`UNVERIFIED`
/// host rule). Non-finite or non-positive chance/scales return `false`.
pub fn deterministic_status_proc_from_unit(
    chance_01: f64,
    level_scale: f64,
    radius_scale: f64,
    skill_chance_mult: f64,
    unit_roll: f64,
) -> bool {
    if !(chance_01.is_finite()
        && chance_01 > 0.0
        && level_scale.is_finite()
        && level_scale > 0.0
        && radius_scale.is_finite()
        && radius_scale > 0.0
        && skill_chance_mult.is_finite()
        && skill_chance_mult > 0.0
        && unit_roll.is_finite())
    {
        return false;
    }
    let effective = (chance_01 * level_scale * radius_scale * skill_chance_mult).clamp(0.0, 1.0);
    if effective <= 1e-4 {
        return false;
    }
    if effective >= 1.0 {
        return true;
    }
    unit_roll.clamp(0.0, 1.0) <= effective
}

/// Deterministic elemental status-effect proc roll using `GameRng` (`CrtStream::FiringSpread`; `UNVERIFIED`
/// host rule).
pub fn deterministic_status_proc_roll(
    chance_01: f64,
    level_scale: f64,
    radius_scale: f64,
    skill_chance_mult: f64,
    rng: &mut GameRng,
) -> bool {
    if !(chance_01.is_finite()
        && chance_01 > 0.0
        && level_scale.is_finite()
        && level_scale > 0.0
        && radius_scale.is_finite()
        && radius_scale > 0.0
        && skill_chance_mult.is_finite()
        && skill_chance_mult > 0.0)
    {
        return false;
    }
    let roll = f64::from(frand_f32(rng.crt(CrtStream::FiringSpread)));
    deterministic_status_proc_from_unit(chance_01, level_scale, radius_scale, skill_chance_mult, roll)
}

/// One active elemental DoT or Slag debuff entry inside [`StatusEffectAccumulator`] (`UNVERIFIED` host rule).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveDotEntry {
    pub element: ElementalType,
    pub dps: f64,
    pub remaining_s: f64,
    pub clock_s: f64,
}

/// One DoT damage tick emitted by [`StatusEffectAccumulator::step`] (`UNVERIFIED` host rule).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DotTickOutput {
    pub element: ElementalType,
    /// Unscaled DoT damage for this tick (`dps * tick_dt`).
    pub raw_damage: f64,
    /// Damage scaled by [`normal_mode_elemental_multiplier`] and active Slag amplification (`2.0x` on non-Slag).
    pub surface_damage: f64,
    /// True if active Slag amplified this tick by [`SLAG_AMPLIFICATION_NVHM`].
    pub slagged_amplified: bool,
}

/// Per-target elemental status-effect & DoT tick accumulator for Maya's Cataclysm skills and Sanctuary's
/// 4-element Firing Range (`UNVERIFIED` host rule; uses live-confirmed `0.33 s` `DOT_PERIOD` from
/// `docs/verification/WEAPON_PROJECTILES.md:69`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusEffectAccumulator {
    entries: Vec<ActiveDotEntry>,
}

impl StatusEffectAccumulator {
    pub fn new() -> Self {
        Self { entries: Vec::new() }
    }

    /// Applies a status effect using its default duration (`Burn 5.0 s`, `Electrocute 2.0 s`,
    /// `Corrode 8.0 s`, `Slag 8.0 s`) or an explicit positive `duration_override_s`.
    ///
    /// - `Shock` and `Slag` refresh their single active entry (retaining existing clock for `Shock`;
    ///   `WEAPON_PROJECTILES.md:70`, `UNVERIFIED`).
    /// - `Fire` and `Corrosive` stack in parallel up to [`MAX_ELEMENTAL_DOT_STACKS`], evicting the entry
    ///   with the least remaining duration when full.
    pub fn apply(
        &mut self,
        element: ElementalType,
        dps: f64,
        duration_override_s: Option<f64>,
    ) -> bool {
        if !element.has_status_effect() {
            return false;
        }
        let duration_s = match duration_override_s {
            Some(d) if d.is_finite() && d > 0.0 => d.min(60.0),
            Some(_) => return false,
            None => element.default_dot_duration_s(),
        };
        if !(duration_s.is_finite() && duration_s > 0.0) {
            return false;
        }
        let clean_dps = if element == ElementalType::Slag {
            0.0
        } else if dps.is_finite() && dps >= 0.0 {
            dps
        } else {
            return false;
        };

        if matches!(element, ElementalType::Shock | ElementalType::Slag) {
            if let Some(existing) = self.entries.iter_mut().find(|e| e.element == element) {
                existing.remaining_s = duration_s;
                existing.dps = clean_dps;
                return true;
            }
        }

        if self.entries.len() >= MAX_ELEMENTAL_DOT_STACKS {
            if let Some((min_idx, _)) = self
                .entries
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.remaining_s.total_cmp(&b.remaining_s))
            {
                self.entries.remove(min_idx);
            }
        }

        self.entries.push(ActiveDotEntry {
            element,
            dps: clean_dps,
            remaining_s: duration_s,
            clock_s: 0.0,
        });
        true
    }

    /// Convenience bridge applying a [`StatusEffectSpec`] directly.
    pub fn apply_spec(&mut self, spec: StatusEffectSpec) -> bool {
        let element = ElementalType::from_damage_element(spec.element);
        let duration_override = if spec.duration_s.is_finite() && spec.duration_s > 0.0 {
            Some(spec.duration_s)
        } else {
            None
        };
        self.apply(element, spec.dps, duration_override)
    }

    /// True if a live Slag debuff is currently active.
    pub fn is_slagged(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.element == ElementalType::Slag && e.remaining_s > 1e-9)
    }

    /// Remaining seconds on the active Slag debuff (`0.0` if not slagged).
    pub fn slag_remaining_s(&self) -> f64 {
        self.entries
            .iter()
            .filter(|e| e.element == ElementalType::Slag && e.remaining_s > 0.0)
            .map(|e| e.remaining_s)
            .fold(0.0_f64, f64::max)
    }

    /// Returns [`SLAG_AMPLIFICATION_NVHM`] (`2.0`) when slagged and `incoming != Slag`, else `1.0` (`UNVERIFIED`).
    pub fn slag_multiplier_for(&self, incoming: ElementalType) -> f64 {
        if incoming != ElementalType::Slag && self.is_slagged() {
            SLAG_AMPLIFICATION_NVHM
        } else {
            1.0
        }
    }

    pub fn active_entries(&self) -> &[ActiveDotEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Advances all active status effects by `dt` seconds against `surface`, clamping NaN/Inf/negative `dt` safely
    /// to a no-op and substepping coarse steps at [`DOT_TICK_INTERVAL_S`] (`0.33 s`) so Slag expiry and DoT ticks
    /// interleave accurately (`UNVERIFIED` host rule).
    pub fn step(&mut self, dt: f64, surface: DefenseSurface) -> Vec<DotTickOutput> {
        let mut out = Vec::new();
        if !(dt.is_finite() && dt > 0.0) || self.entries.is_empty() {
            return out;
        }
        let mut rem = dt.min(MAX_DOT_STEP_DT_S);
        while rem > 1e-9 && !self.entries.is_empty() {
            let chunk = rem.min(DOT_TICK_INTERVAL_S);
            rem -= chunk;

            let slagged_for_chunk = self.is_slagged();
            let mut idx = 0;
            while idx < self.entries.len() {
                let eff = &mut self.entries[idx];
                let step_dt = chunk.min(eff.remaining_s.max(0.0));
                eff.remaining_s -= step_dt;

                if eff.dps > 0.0 && step_dt > 0.0 {
                    let tick_raw = dot_advance(&mut eff.clock_s, step_dt, eff.dps, DOT_TICK_INTERVAL_S);
                    if tick_raw > 0.0 {
                        let slagged_amplified = slagged_for_chunk && eff.element != ElementalType::Slag;
                        let surface_damage = compute_elemental_damage(
                            tick_raw,
                            eff.element,
                            surface,
                            slagged_amplified,
                            None,
                        );
                        out.push(DotTickOutput {
                            element: eff.element,
                            raw_damage: tick_raw,
                            surface_damage,
                            slagged_amplified,
                        });
                    }
                }

                if eff.remaining_s <= 1e-9 {
                    if eff.dps > 0.0 {
                        let final_raw = dot_finish(&mut eff.clock_s, eff.dps);
                        if final_raw > 0.0 {
                            let slagged_amplified =
                                slagged_for_chunk && eff.element != ElementalType::Slag;
                            let surface_damage = compute_elemental_damage(
                                final_raw,
                                eff.element,
                                surface,
                                slagged_amplified,
                                None,
                            );
                            out.push(DotTickOutput {
                                element: eff.element,
                                raw_damage: final_raw,
                                surface_damage,
                                slagged_amplified,
                            });
                        }
                    }
                    self.entries.remove(idx);
                } else {
                    idx += 1;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod firing_profile_tests {
    use super::*;
    use crate::weapon_firing_data::{SpinUpSpec, TedioreThrowSpec};
    use ow_combat::firing::{Pattern, PatternLine};

    const DT: f64 = 1.0 / 60.0;

    #[test]
    fn spin_up_ramps_fire_interval_faster_while_held() {
        let mut ws = WeaponStats::new(20.0, 0.1, Some(1.0), Some(3000.0));
        ws.firing_profile.spin_up = SpinUpSpec {
            spins_up_to_full_rate: true,
            start_multiplier: 3.0,
            spin_up_duration: 1.0,
            spin_down_duration: 0.5,
        };
        let mut gun = Gun::new(Ok(ws));
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(11, ParityMode::Off);
        let mut fire_steps = Vec::new();
        for step in 1..=120u64 {
            if gun
                .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                fire_steps.push(step);
            }
        }
        assert!(fire_steps.len() >= 10, "spin-up gun should fire repeatedly");
        assert!((gun.spin_percent() - 1.0).abs() < 1e-6, "fully spun up after 2 s");
        // Early gap (near 3x = 0.30 s ~ 18 steps) is strictly wider than late gap (1x = 0.10 s ~ 6 steps).
        let first_gap = fire_steps[1] - fire_steps[0];
        let last_gap = fire_steps[fire_steps.len() - 1] - fire_steps[fire_steps.len() - 2];
        assert!(first_gap > last_gap, "expected spin-up gap {first_gap} > spun-up gap {last_gap}");

        // Releasing trigger spins barrel back down.
        for step in 121..=180u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!((gun.spin_percent() - 0.0).abs() < 1e-6);
    }

    #[test]
    fn dahl_ads_burst_vs_hipfire_full_auto() {
        let mut ws = WeaponStats::new(15.0, 0.1, Some(1.0), Some(3000.0));
        ws.burst_interval = 0.3;
        ws.firing_profile.quirks.dahl_ads_burst_count = 3;
        let mut gun = Gun::new(Ok(ws));
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(12, ParityMode::Off);

        // Hip-fire: full auto (0) fires continuously while held.
        gun.set_aiming_down_sights(false);
        assert_eq!(gun.effective_burst_count(), 0);
        let mut hip_shots = 0;
        for step in 1..=35u64 {
            if gun
                .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                hip_shots += 1;
            }
        }
        assert!(hip_shots >= 5, "hip-fire Dahl should fire full-auto ({hip_shots})");

        // Release and switch to ADS: single press fires exactly 3-round burst even if released after step 1.
        let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), 0.5, 36);
        gun.set_aiming_down_sights(true);
        assert_eq!(gun.effective_burst_count(), 3);
        let mut ads_shots = 0;
        for step in 37..=80u64 {
            let held = step == 37; // tap once
            if gun
                .step_combat(&col, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                ads_shots += 1;
            }
        }
        assert_eq!(ads_shots, 3, "ADS Dahl single press should complete 3-round burst");
    }

    #[test]
    fn hyperion_reverse_recoil_narrows_spread_and_recovers_on_release() {
        let mut ws = WeaponStats::new(18.0, 0.05, Some(1.0), Some(3000.0));
        ws.spread_degrees = 10.0;
        ws.firing_profile.quirks.hyperion_reverse_recoil = true;
        let mut gun = Gun::new(Ok(ws));
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(13, ParityMode::Off);

        let initial_spread = gun.effective_spread_degrees();
        assert!((initial_spread - 10.0).abs() < 1e-9);

        // Fire 10 sustained shots.
        for step in 1..=60u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!(gun.hyperion_sustained_shots() >= 8);
        let narrowed = gun.effective_spread_degrees();
        assert!(
            (narrowed - 2.0).abs() < 1e-6,
            "Hyperion spread should narrow to 20% (2.0 deg), got {narrowed}"
        );

        // Release trigger for 2 s -> recovers back to initial 10.0 deg.
        for step in 61..=180u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert_eq!(gun.hyperion_sustained_shots(), 0);
        assert!((gun.effective_spread_degrees() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn tediore_reload_throws_remaining_rounds_and_refills_full_clip() {
        let mut ws = WeaponStats::new(25.891, 0.1, Some(1.0), Some(3000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(10);
        ws.initial_total_ammo = Some(50);
        ws.reload_time = Some(1.0);
        ws.firing_profile.quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();
        let mut gun = Gun::new(Ok(ws));
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(14, ParityMode::Off);

        let req = gun.tediore_throw_on_reload().expect("Tediore throw request expected");
        assert_eq!(req.rounds_left, 10);
        assert!((req.card_damage - 25.891).abs() < 1e-6);
        // Magazine emptied immediately and thrown rounds deducted from reserve (50 -> 40).
        let ammo_mid = gun.ammo().unwrap();
        assert_eq!(ammo_mid.in_clip, 0);
        assert_eq!(ammo_mid.total_ammo, Some(40));

        // Finish reload -> draws full fresh 12-round clip from remaining 40.
        for step in 1..=70u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!(!gun.is_reloading());
        let ammo_after = gun.ammo().unwrap();
        assert_eq!(ammo_after.in_clip, 12);
        assert_eq!(ammo_after.total_ammo, Some(40));
    }

    #[test]
    fn pattern_offset_advances_per_pellet_in_step_combat() {
        let mut ws = WeaponStats::new(20.0, 0.5, Some(2.0), Some(3000.0));
        ws.firing_profile.pattern = Pattern {
            lines: vec![
                PatternLine { start_pitch: 0, start_yaw: -455, end_pitch: 0, end_yaw: -455, start_only: true },
                PatternLine { start_pitch: 0, start_yaw: 455, end_pitch: 0, end_yaw: 455, start_only: true },
            ],
            ..Pattern::default()
        };
        let mut gun = Gun::new(Ok(ws));
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(15, ParityMode::Off);
        let shot = gun
            .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1)
            .expect("shot fired");
        assert_eq!(shot.pellets.len(), 2);
        assert!((shot.pellets[0].spread_offset.yaw - (-455.0)).abs() < 1e-6);
        assert!((shot.pellets[1].spread_offset.yaw - 455.0).abs() < 1e-6);
        assert_eq!(gun.pattern_index(), 0);
    }

    #[test]
    fn legacy_gun_step_digest_unchanged_with_default_stats() {
        let col = CollisionWorld::new(Vec::new());
        let mut gun = Gun::new(Ok(WeaponStats::new(12.5, 0.25, Some(1.0), Some(2000.0))));
        let mut steps_fired = Vec::new();
        for step in 1..=60u64 {
            if let Some(shot) = gun.step(&col, true, [0.0; 3], Rotator::default(), DT, step) {
                assert_eq!(shot.damage, Ok(12.5));
                assert_eq!(shot.range, 2000.0);
                steps_fired.push(step);
            }
        }
        // 0.25 s = 15 steps at 60 Hz -> fires at steps 1, 16, 31, 46.
        assert_eq!(steps_fired, vec![1, 16, 31, 46]);
    }

    #[test]
    fn tediore_pending_throw_is_cleared_on_abort_and_empty_reload() {
        let mut ws = WeaponStats::new(40.0, 0.1, Some(1.0), Some(3000.0));
        ws.clip_size = Some(10);
        ws.initial_clip = Some(6);
        ws.initial_total_ammo = Some(50);
        ws.reload_time = Some(1.0);
        ws.firing_profile.quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();
        let mut gun = Gun::new(Ok(ws));

        // Start reload without draining pending_tediore_throw, then abort while clip is now 0.
        assert!(gun.begin_reload());
        assert_eq!(gun.ammo().unwrap().in_clip, 0);
        assert!(gun.abort_reload());
        assert!(gun.take_pending_tediore_throw().is_none(), "abort_reload must clear stale throw");

        // Subsequent reload on empty clip emits an empty-mag base-damage Tediore throw (rounds_left == 0),
        // never re-emitting the aborted 6-round throw.
        let (started, req) = gun.begin_reload_with_throw();
        assert!(started);
        let empty_req = req.expect("empty-mag reload on a Tediore weapon must emit a base-damage throw");
        assert_eq!(empty_req.rounds_left, 0);
        assert!(empty_req.empty_mag);
        assert!((empty_req.card_damage - 40.0).abs() < 1e-6);
        assert!((empty_req.total_throw_damage - 40.0).abs() < 1e-6);
        assert_eq!(empty_req.effective_damage_multiplier(), 1);
    }

    #[test]
    fn dahl_semi_auto_hipfire_respects_automatic_burst_count_and_nan_spinup_is_safe() {
        let mut ws = WeaponStats::new(20.0, 0.2, Some(1.0), Some(3000.0));
        ws.automatic_burst_count = 1;
        ws.firing_profile.quirks.dahl_ads_burst_count = 3;
        ws.firing_profile.spin_up = SpinUpSpec {
            spins_up_to_full_rate: true,
            start_multiplier: f64::NAN,
            spin_up_duration: f64::NAN,
            spin_down_duration: f64::NAN,
        };
        let mut gun = Gun::new(Ok(ws));
        assert_eq!(gun.effective_burst_count(), 1, "hip-fire Dahl semi-auto must stay semi-auto (1)");
        gun.set_aiming_down_sights(true);
        assert_eq!(gun.effective_burst_count(), 3, "ADS Dahl uses ADS burst count (3)");

        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(99, ParityMode::Off);
        assert!(gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1).is_some());
        assert!(gun.spin_percent().is_finite());
    }

    #[test]
    fn weapon_skill_modifiers_scale_fire_rate_reload_mag_damage_and_projectile_speed_and_reset_on_respec() {
        let mut ws = WeaponStats::new(50.0, 0.25, Some(1.0), Some(3000.0));
        ws.clip_size = Some(10);
        ws.initial_clip = Some(10);
        ws.initial_total_ammo = Some(100);
        ws.reload_time = Some(2.0);
        ws.firing_profile.speed_uu_s = 10_000.0;
        let mut gun = Gun::new(Ok(ws));
        assert_eq!(gun.skill_modifiers(), WeaponSkillModifiers::default());
        assert_eq!(gun.ammo().unwrap().clip_size, 10);

        let mods = WeaponSkillModifiers {
            gun_damage_mult: 1.25,
            fire_rate_mult: 2.0,
            reload_speed_mult: 2.0,
            mag_size_mult: 1.5,
            projectile_speed_mult: 1.4,
            crit_damage_mult: 1.3,
            elemental_chance_mult: 1.2,
        };
        gun.set_skill_modifiers(mods);
        assert_eq!(gun.skill_modifiers(), mods);
        assert_eq!(gun.ammo().unwrap().clip_size, 15);
        assert_eq!(gun.ammo().unwrap().in_clip, 10);
        assert!((gun.effective_damage().unwrap() - 62.5).abs() < 1e-6);
        assert!((gun.effective_firing_profile().speed_uu_s - 14_000.0).abs() < 1e-3);

        // Reload fills up to scaled 15-round clip in half the base time (2.0 / 2.0 = 1.0 s).
        assert!(gun.begin_reload());
        assert!((gun.reload_state().unwrap().duration - 1.0).abs() < 1e-6);
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(77, ParityMode::Off);
        for step in 1..=65u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!(!gun.is_reloading());
        assert_eq!(gun.ammo().unwrap().in_clip, 15);

        // Fire rate 2.0x halves 0.25 s interval -> 0.125 s (~7.5 steps at 60 Hz) -> >= 4 shots in 30 steps.
        let mut fired_damages = Vec::new();
        for step in 66..=95u64 {
            if let Some(shot) = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step) {
                fired_damages.push(shot.damage.unwrap());
            }
        }
        assert!(
            fired_damages.len() >= 4,
            "2x fire rate should fire >= 4 shots in 0.5 s, got {}",
            fired_damages.len()
        );
        assert!(fired_damages.iter().all(|&d| (d - 62.5).abs() < 1e-6));

        // Respec back to default (1.0x) restores base 10-round cap and clamps in_clip cleanly if above 10.
        gun.sync_ammo(14, Some(90));
        gun.set_skill_modifiers(WeaponSkillModifiers::default());
        assert_eq!(gun.ammo().unwrap().clip_size, 10);
        assert_eq!(gun.ammo().unwrap().in_clip, 10);
        assert!((gun.effective_damage().unwrap() - 50.0).abs() < 1e-6);
        assert!((gun.effective_firing_profile().speed_uu_s - 10_000.0).abs() < 1e-3);

        // Non-finite modifiers are sanitized back to 1.0 safely.
        gun.set_skill_modifiers(WeaponSkillModifiers {
            gun_damage_mult: f32::NAN,
            fire_rate_mult: f32::INFINITY,
            reload_speed_mult: -5.0,
            mag_size_mult: f32::NAN,
            projectile_speed_mult: 0.0,
            crit_damage_mult: f32::NEG_INFINITY,
            elemental_chance_mult: 999.0,
        });
        let s = gun.skill_modifiers();
        assert_eq!(s.gun_damage_mult, 1.0);
        assert_eq!(s.fire_rate_mult, 1.0);
        assert_eq!(s.reload_speed_mult, 0.1);
        assert_eq!(s.mag_size_mult, 1.0);
        assert_eq!(s.projectile_speed_mult, 0.1);
        assert_eq!(s.crit_damage_mult, 1.0);
        assert_eq!(s.elemental_chance_mult, 10.0);
    }

    #[test]
    fn ads_state_smooth_transition_family_zoom_fov_and_multipliers() {
        assert_eq!(AdsState::default_zoom_fov(WeaponFamily::SniperRifle), 32.0);
        assert_eq!(AdsState::default_zoom_fov(WeaponFamily::Launcher), 45.0);
        assert_eq!(AdsState::default_zoom_fov(WeaponFamily::AssaultRifle), 45.0);
        assert_eq!(AdsState::default_zoom_fov(WeaponFamily::Smg), 45.0);
        assert_eq!(AdsState::default_zoom_fov(WeaponFamily::Pistol), 50.0);
        assert_eq!(AdsState::default_zoom_fov(WeaponFamily::Shotgun), 60.0);

        let mut ads = AdsState::new(WeaponFamily::SniperRifle);
        assert!(!ads.aiming);
        assert_eq!(ads.blend, 0.0);
        assert!((ads.effective_fov_deg(90.0) - 90.0).abs() < 1e-4);
        assert!((ads.spread_multiplier() - 1.0).abs() < 1e-4);
        assert!((ads.recoil_multiplier() - 1.0).abs() < 1e-4);

        // Halfway in (0.10 s of 0.20 s) -> blend == 0.50 (<= 0.65): weapon raises while world FOV still holds at hip FOV
        // per confirmed BL2 `ZoomedFOVLerpPct = 0.35`; accuracy pool cone (`1 - ZoomEffect = 0.5`) and recoil anim
        // scale (`1 + (0.1 - 1) * 0.5 = 0.55`) tighten linearly with ZoomEffect.
        ads.set_aiming(true);
        ads.step(0.10);
        assert!((ads.blend - 0.5).abs() < 1e-4);
        assert!((ads.effective_fov_deg(90.0) - 90.0).abs() < 1e-3);
        assert!((ads.spread_multiplier() - 0.5).abs() < 1e-3);
        assert!((ads.recoil_multiplier() - 0.55).abs() < 1e-3);

        // Midpoint of the final 35% FOV lerp (blend = 0.65 + 0.175 = 0.825 -> 0.065 s further) -> smoothstep(0.5) = 0.5.
        let sniper_full_fov = aimed_fov_deg_vertical_tangent(32.0, BL2_DEFAULT_ASPECT_RATIO, 90.0, 90.0);
        ads.step(0.065);
        assert!((ads.blend - 0.825).abs() < 1e-4);
        assert!((ads.effective_fov_deg(90.0) - (90.0 + sniper_full_fov) * 0.5).abs() < 1e-3);

        // Full ADS after remaining 0.035 s -> blend == 1.0.
        ads.step(0.035);
        assert!((ads.blend - 1.0).abs() < 1e-5);
        assert!((ads.effective_fov_deg(90.0) - sniper_full_fov).abs() < 1e-4);
        assert!((ads.spread_multiplier() - 0.0).abs() < 1e-4);
        assert!((ads.recoil_multiplier() - DEFAULT_ZOOMED_RECOIL_ANIM_SCALE).abs() < 1e-4);

        // Maliwan ZoomedRecoilAnimScale = 0.9 preserves 90% recoil animation amplitude at full ADS.
        ads.set_zoomed_recoil_anim_scale(MALIWAN_ZOOMED_RECOIL_ANIM_SCALE);
        assert!((ads.recoil_multiplier() - 0.9).abs() < 1e-4);

        // NaN/Inf/negative dt are safe no-ops.
        ads.step(f32::NAN);
        ads.step(f32::INFINITY);
        ads.step(-1.0);
        assert!((ads.blend - 1.0).abs() < 1e-5);

        // Release ADS: 0.10 s of 0.20 s -> blend == 0.5; another 0.10 s -> 0.0.
        ads.set_aiming(false);
        ads.step(0.10);
        assert!((ads.blend - 0.5).abs() < 1e-4);
        ads.step(0.10);
        assert!((ads.blend - 0.0).abs() < 1e-5);
        assert!((ads.effective_fov_deg(90.0) - 90.0).abs() < 1e-4);
    }

    #[test]
    fn melee_state_windup_hit_window_recovery_and_damage_scaling() {
        // Real BL2 formula (confirmed live 2026-12-13): 20.0 * 1.13^level.
        // Level 1 = 22.6; Level 8 = 53.16888; Level 10 = 20 * 1.13^10; skill +50% and bladed +100% multiply cleanly.
        assert!((melee_base_damage(1, 0.0, 0.0) - 22.6).abs() < 1e-4);
        assert!((melee_base_damage(8, 0.0, 0.0) - 53.16888).abs() < 1e-3);
        let mut scale_10 = 1.0_f64;
        for _ in 0..10 {
            scale_10 *= f64::from(MELEE_LEVEL_SCALE_BASE);
        }
        let expected_lv10 = (20.0_f64 * scale_10 * 1.5 * 2.0) as f32;
        assert!((melee_base_damage(10, 0.5, 1.0) - expected_lv10).abs() < 1e-3);
        assert!((melee_base_damage(0, f32::NAN, -5.0) - 22.6).abs() < 1e-4);

        let mut melee = MeleeState::new(10);
        assert_eq!(melee.active_phase, MeleePhase::Ready);
        assert!(!melee.is_swinging());
        assert!(melee.can_trigger(false));
        assert!(melee.can_trigger(true), "melee must remain usable while downed in FFYL");
        assert!(melee.trigger(0.5, 1.0));
        assert_eq!(melee.active_phase, MeleePhase::Windup);
        assert!(melee.hit_pending);
        assert!(melee.is_swinging());
        // Cannot re-trigger while swinging.
        assert!(!melee.trigger(0.5, 1.0));

        // During windup (< 0.30 s, live-confirmed 15/15 swings): no strike event yet.
        assert!(melee.step(0.20).is_none());
        assert_eq!(melee.active_phase, MeleePhase::Windup);
        assert!(melee.swing_t > 0.2 && melee.swing_t < 0.35);

        // Crossing 0.30 s opens active hit window and emits MeleeStrikeEvent once.
        let strike = melee.step(0.11).expect("strike emitted after 0.30 s windup");
        assert_eq!(melee.active_phase, MeleePhase::Active);
        assert!(!melee.hit_pending);
        assert!((strike.range_uu - 185.0).abs() < 1e-4);
        assert!((strike.momentum - 10_000.0).abs() < 1e-3);
        assert!((strike.knockback_uu - 100.0).abs() < 1e-4);
        assert!((strike.knockback_velocity_uu_per_s(100.0) - 100.0).abs() < 1e-4);
        assert!(strike.stagger);
        assert!((strike.damage - expected_lv10).abs() < 1e-3);

        // Subsequent steps enter Recovery (~0.40 s into swing) and emit no second strike; trigger stays refused.
        assert!(melee.step(0.10).is_none());
        assert_eq!(melee.active_phase, MeleePhase::Recovery);
        assert!(!melee.trigger(0.0, 0.0));

        // Non-finite dt is a safe no-op.
        assert!(melee.step(f32::NAN).is_none());
        assert_eq!(melee.active_phase, MeleePhase::Recovery);

        // Finish remaining recovery (total 0.70 s = 0.30 + 0.40) -> returns to Ready and allows next swing (even downed).
        assert!(melee.step(0.30).is_none());
        assert_eq!(melee.active_phase, MeleePhase::Ready);
        assert_eq!(melee.swing_t, 0.0);
        assert_eq!(melee.cooldown_remaining_s, 0.0);
        assert!(melee.trigger_with_ffyl(true, 0.0, 0.0));
    }

    #[test]
    fn infer_weapon_optic_kind_covers_all_families_and_sight_hints() {
        // Snipers and Launchers default to MagnifyingScope (with confirmed unscoped exceptions tested below).
        for family in [WeaponFamily::SniperRifle, WeaponFamily::Launcher] {
            assert_eq!(infer_weapon_optic_kind(family, None), WeaponOpticKind::MagnifyingScope);
            assert_eq!(infer_weapon_optic_kind(family, Some("Sight_None")), WeaponOpticKind::MagnifyingScope);
            assert_eq!(infer_weapon_optic_kind(family, Some("Sight_Jakobs")), WeaponOpticKind::MagnifyingScope);
        }

        // Default fallback with no hint is IronSights for Pistol/Shotgun/SMG/AR.
        for family in [
            WeaponFamily::Pistol,
            WeaponFamily::Shotgun,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
        ] {
            assert_eq!(infer_weapon_optic_kind(family, None), WeaponOpticKind::IronSights);
            assert_eq!(infer_weapon_optic_kind(family, Some("")), WeaponOpticKind::IronSights);
            assert_eq!(infer_weapon_optic_kind(family, Some("Sight_None")), WeaponOpticKind::IronSights);
            assert_eq!(infer_weapon_optic_kind(family, Some("AR_IronSight")), WeaponOpticKind::IronSights);
            // Non-sight manufacturer part names stay IronSights.
            assert_eq!(infer_weapon_optic_kind(family, Some("Body_Hyperion")), WeaponOpticKind::IronSights);
            assert_eq!(infer_weapon_optic_kind(family, Some("Bandit Receiver")), WeaponOpticKind::IronSights);
        }

        // Manufacturer sight parts match live BL2 `WeaponPartDefinition.bScoped` (2026-12-13 probe).
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Launcher, Some("RL_Sight_Torgue")), WeaponOpticKind::ReflexSight);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Launcher, Some("RL_Sight_Maliwan")), WeaponOpticKind::MagnifyingScope);
        for mfg in ["Bandit", "Dahl", "Jakobs"] {
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::AssaultRifle, Some(&format!("AR_Sight_{mfg}"))),
                WeaponOpticKind::MagnifyingScope,
                "AR {mfg} scoped"
            );
        }
        for mfg in ["Torgue", "Vladof"] {
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::AssaultRifle, Some(&format!("AR_Sight_{mfg}"))),
                WeaponOpticKind::ReflexSight,
                "AR {mfg} unscoped reflex"
            );
        }
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::SniperRifle, Some("Sniper_Sight_None_Buffalo")), WeaponOpticKind::IronSights);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::SniperRifle, Some("Sniper_Sight_None_Longbow")), WeaponOpticKind::IronSights);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Smg, Some("SMG_Sight_Dahl")), WeaponOpticKind::ReflexSight);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Smg, Some("SMG_Sight_Hyperion")), WeaponOpticKind::ReflexSight);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Smg, Some("SMG_Sight_Maliwan")), WeaponOpticKind::ReflexSight);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Smg, Some("SMG_Sight_Bandit")), WeaponOpticKind::MagnifyingScope);
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Smg, Some("SMG_Sight_Tedior")), WeaponOpticKind::MagnifyingScope);

        // Confirmed per-sight `WeaponZoomFOV` GradeIncrease & exact `ZoomedEndFOV = base / (1 + 0.13 * grade)`.
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::Pistol, Some("Pistol_Sight_None")), 0);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::Pistol, Some("Pistol_Sight_Dahl")), 7);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::Pistol, Some("Pistol_Sight_Hyperion")), 18);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::Launcher, Some("RL_Sight_Maliwan")), 12);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::Pistol, Some("Pistol_Sight_Maliwan")), 11);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::SniperRifle, Some("Sniper_Sight_Hyperion_FremingtonsEdge")), 25);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::SniperRifle, Some("Body_FremingtonsEdge")), 0);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::SniperRifle, Some("Sniper_Sight_None_Buffalo")), 6);
        assert_eq!(sight_zoom_grade_increase(WeaponFamily::SniperRifle, Some("Buffalo_Sight_None")), 6);
        assert!((zoom_fov_for_sight(WeaponFamily::Pistol, Some("Pistol_Sight_None")) - 50.0).abs() < 1e-3);
        assert!((zoom_fov_for_sight(WeaponFamily::Pistol, Some("Pistol_Sight_Dahl")) - 26.1780).abs() < 1e-3);
        assert!((zoom_fov_for_sight(WeaponFamily::Pistol, Some("Pistol_Sight_Hyperion")) - 14.9701).abs() < 1e-3);
        assert!((zoom_fov_for_sight(WeaponFamily::Shotgun, Some("SG_Sight_Hyperion")) - 17.9641).abs() < 1e-3);
        for mfg in ["Bandit", "Hyperion", "Tediore", "Vladof"] {
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::Pistol, Some(&format!("Pistol_Sight_{mfg}"))),
                WeaponOpticKind::MagnifyingScope,
                "Pistol {mfg} scoped"
            );
        }
        for mfg in ["Dahl", "Jakobs", "Maliwan", "Torgue"] {
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::Pistol, Some(&format!("Pistol_Sight_{mfg}"))),
                WeaponOpticKind::ReflexSight,
                "Pistol {mfg} unscoped reflex"
            );
        }
        for mfg in ["Bandit", "Hyperion", "Jakobs", "Tediore"] {
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::Shotgun, Some(&format!("SG_Sight_{mfg}"))),
                WeaponOpticKind::MagnifyingScope,
                "Shotgun {mfg} scoped"
            );
        }
        assert_eq!(infer_weapon_optic_kind(WeaponFamily::Shotgun, Some("SG_Sight_Torgue")), WeaponOpticKind::ReflexSight);

        // Explicit `scope` overrides Pistol/Shotgun to MagnifyingScope regardless of manufacturer.
        for mfg in ["Hyperion", "Jakobs", "Dahl", "Maliwan", "Vladof", "Torgue", "Tediore", "Bandit"] {
            let scope_name = format!("{mfg}_Scope");
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::Pistol, Some(&scope_name)),
                WeaponOpticKind::MagnifyingScope,
                "Pistol {scope_name}"
            );
            assert_eq!(
                infer_weapon_optic_kind(WeaponFamily::Shotgun, Some(&scope_name)),
                WeaponOpticKind::MagnifyingScope,
                "Shotgun {scope_name}"
            );
        }

        // Explicit reflex/holo hints resolve to ReflexSight.
        assert_eq!(
            infer_weapon_optic_kind(WeaponFamily::AssaultRifle, Some("Reflex_Sight")),
            WeaponOpticKind::ReflexSight
        );
    }

    #[test]
    fn ads_state_optic_kind_scope_alpha_viewmodel_hiding_crosshair_and_magnification() {
        // Default AdsState starts on Pistol IronSights.
        let default_ads = AdsState::default();
        assert_eq!(default_ads.optic_kind(), WeaponOpticKind::IronSights);
        assert_eq!(default_ads.scope_overlay_alpha(), 0.0);
        assert!(!default_ads.should_hide_viewmodel());
        assert!(!default_ads.should_hide_hip_crosshair());
        assert!((default_ads.zoom_magnification(90.0) - 1.0).abs() < 1e-5);

        // MagnifyingScope tightens zoom FOV per weapon family cleanly; switching back restores defaults.
        let expected_scoped = [
            (WeaponFamily::SniperRifle, 32.0),
            (WeaponFamily::AssaultRifle, 40.0),
            (WeaponFamily::Smg, 42.0),
            (WeaponFamily::Pistol, 45.0),
            (WeaponFamily::Shotgun, 54.0),
            (WeaponFamily::Launcher, 45.0),
        ];
        for (family, scoped_fov) in expected_scoped {
            let mut ads = AdsState::new(family);
            let initial_fov = ads.zoom_fov_deg;
            let initial_optic = ads.optic_kind();
            ads.set_optic_kind(initial_optic);
            assert_eq!(ads.zoom_fov_deg, initial_fov, "set_optic_kind(optic_kind()) must be idempotent for {family:?}");

            ads.set_optic_kind(WeaponOpticKind::MagnifyingScope);
            assert_eq!(ads.optic_kind(), WeaponOpticKind::MagnifyingScope);
            assert_eq!(ads.zoom_fov_deg, scoped_fov, "scoped FOV for {family:?}");

            // Per-tick same-family `set_weapon_family` must NOT clobber configured optic_kind or scoped FOV.
            ads.set_weapon_family(family);
            assert_eq!(ads.optic_kind(), WeaponOpticKind::MagnifyingScope);
            assert_eq!(ads.zoom_fov_deg, scoped_fov);

            ads.set_optic_kind(WeaponOpticKind::IronSights);
            assert_eq!(ads.optic_kind(), WeaponOpticKind::IronSights);
            assert_eq!(ads.zoom_fov_deg, AdsState::default_zoom_fov(family));
        }

        // Changing weapon family resets optic_kind to the new family default, while `set_weapon_family_and_optic`
        // updates both atomically regardless of call order.
        let mut order_ads = AdsState::new(WeaponFamily::Smg);
        order_ads.set_optic_kind(WeaponOpticKind::MagnifyingScope);
        assert_eq!(order_ads.zoom_fov_deg, 42.0);
        order_ads.set_weapon_family(WeaponFamily::Pistol);
        assert_eq!(order_ads.optic_kind(), WeaponOpticKind::IronSights);
        assert_eq!(order_ads.zoom_fov_deg, AdsState::default_zoom_fov(WeaponFamily::Pistol));
        order_ads.set_weapon_family_and_optic(WeaponFamily::AssaultRifle, WeaponOpticKind::MagnifyingScope);
        assert_eq!(order_ads.optic_kind(), WeaponOpticKind::MagnifyingScope);
        assert_eq!(order_ads.zoom_fov_deg, 40.0);

        // IronSights and ReflexSight never show scope overlay or hide viewmodel, even at full ADS.
        for kind in [WeaponOpticKind::IronSights, WeaponOpticKind::ReflexSight] {
            let mut ads = AdsState::new(WeaponFamily::Pistol);
            ads.set_optic_kind(kind);
            ads.blend = 1.0;
            assert_eq!(ads.scope_overlay_alpha(), 0.0);
            assert!(!ads.should_hide_viewmodel());
            assert!(ads.should_hide_hip_crosshair());
        }

        // MagnifyingScope ramps scope_overlay_alpha smoothly over blend 0.72..=0.92 and hides viewmodel at >= 0.55.
        let mut scoped = AdsState::new(WeaponFamily::AssaultRifle);
        scoped.set_optic_kind(WeaponOpticKind::MagnifyingScope);

        scoped.blend = 0.0;
        assert_eq!(scoped.scope_overlay_alpha(), 0.0);
        assert!(!scoped.should_hide_viewmodel());
        assert!(!scoped.should_hide_hip_crosshair());
        assert!((scoped.zoom_magnification(90.0) - 1.0).abs() < 1e-5);

        scoped.blend = 0.89;
        assert!(!scoped.should_hide_hip_crosshair());
        scoped.blend = 0.90;
        assert!(scoped.should_hide_hip_crosshair());

        scoped.blend = 0.72;
        assert_eq!(scoped.scope_overlay_alpha(), 0.0);
        assert!(!scoped.should_hide_viewmodel());
        assert!(!scoped.should_hide_hip_crosshair());

        scoped.blend = 0.82;
        assert!((scoped.scope_overlay_alpha() - 0.5).abs() < 1e-4);
        assert!(!scoped.should_hide_viewmodel());

        scoped.blend = 0.85;
        assert!(scoped.scope_overlay_alpha() >= 0.55);
        assert!(scoped.should_hide_viewmodel());

        scoped.blend = 0.92;
        assert!((scoped.scope_overlay_alpha() - 1.0).abs() < 1e-5);
        assert!(scoped.should_hide_viewmodel());

        scoped.blend = 1.0;
        assert!((scoped.scope_overlay_alpha() - 1.0).abs() < 1e-5);
        assert!(scoped.should_hide_viewmodel());
        let expected_mag =
            (tan_f64(35.0_f64.to_radians()) / tan_f64(20.0_f64.to_radians())) as f32;
        assert!((scoped.zoom_magnification(90.0) - expected_mag).abs() < 1e-4);

        // Magnification clamps cleanly to 1.0..=12.0.
        scoped.zoom_fov_deg = 2.0;
        assert_eq!(scoped.zoom_magnification(90.0), 12.0);
        scoped.zoom_fov_deg = 120.0;
        assert_eq!(scoped.zoom_magnification(90.0), 1.0);

        // Non-finite blend/FOV inputs remain finite and safe.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bad_ads = AdsState::new(WeaponFamily::SniperRifle);
            bad_ads.set_optic_kind(WeaponOpticKind::MagnifyingScope);
            bad_ads.blend = bad;
            assert_eq!(bad_ads.scope_overlay_alpha(), 0.0);
            assert!(!bad_ads.should_hide_viewmodel());
            assert!(!bad_ads.should_hide_hip_crosshair());
            let mag = bad_ads.zoom_magnification(bad);
            assert!(mag.is_finite() && (1.0..=12.0).contains(&mag));
        }
    }

    #[test]
    fn wf1_ads_foot_speed_modifier_and_scale_match_live_parity_and_edge_cases() {
        // Iron / None / empty / whitespace / non-sight parts -> 0.0 modifier, 1.0 scale.
        for iron in [
            None,
            Some(""),
            Some("   "),
            Some("Pistol_Sight_None"),
            Some("SG_Sight_None"),
            Some("AR_Sight_None"),
            Some("SMG_Sight_None"),
            Some("AR_IronSight"),
            Some("Iron_Sight"),
            Some("Body_Hyperion"),
            Some("Body_FremingtonsEdge"),
            Some("Barrel_Buffalo"),
        ] {
            assert_eq!(
                ads_foot_speed_modifier(iron),
                0.0,
                "expected 0.0 foot speed modifier for {iron:?}"
            );
            assert_eq!(
                ads_foot_speed_scale(iron),
                1.0,
                "expected 1.0 foot speed scale for {iron:?}"
            );
        }

        // Buffalo / Longbow unscoped sniper sights -> -1.0 modifier, 0.75 scale (case-insensitive).
        for unique_iron in [
            "Sniper_Sight_None_Buffalo",
            "sniper_sight_none_longbow",
            "  BUFFALO_SIGHT_NONE  ",
            "LONGBOW_SIGHT",
        ] {
            assert_eq!(ads_foot_speed_modifier(Some(unique_iron)), -1.0);
            assert!((ads_foot_speed_scale(Some(unique_iron)) - 0.75).abs() < 1e-6);
        }

        // Standard sights across all families -> -2.0 modifier, 0.50 scale.
        for std_sight in [
            "Pistol_Sight_Dahl",
            "PISTOL_SIGHT_HYPERION",
            "SG_Sight_Bandit",
            "sg_sight_jakobs",
            "AR_Sight_Torgue",
            "SMG_Sight_Tedior",
            "RL_Sight_Maliwan",
            "Sniper_Sight_Vladof",
            "Hyperion_Scope",
            "Reflex_Sight",
        ] {
            assert_eq!(
                ads_foot_speed_modifier(Some(std_sight)),
                -2.0,
                "expected -2.0 for {std_sight}"
            );
            assert!((ads_foot_speed_scale(Some(std_sight)) - 0.50).abs() < 1e-6);
        }

        // Fremington's Edge -> -3.0 modifier, 0.25 scale (clamped cleanly at lower bound).
        for frem in [
            "Sniper_Sight_Hyperion_FremingtonsEdge",
            "  sniper_sight_hyperion_fremingtonsedge  ",
            "Fremington_Scope",
        ] {
            assert_eq!(ads_foot_speed_modifier(Some(frem)), -3.0);
            assert!((ads_foot_speed_scale(Some(frem)) - 0.25).abs() < 1e-6);
        }

        // Scale always stays finite and within 0.25..=1.0.
        for sample in [
            None,
            Some("Pistol_Sight_None"),
            Some("Sniper_Sight_None_Buffalo"),
            Some("Pistol_Sight_Dahl"),
            Some("Sniper_Sight_Hyperion_FremingtonsEdge"),
        ] {
            let s = ads_foot_speed_scale(sample);
            assert!(s.is_finite() && (0.25..=1.0).contains(&s));
        }
    }

    #[test]
    fn wf1_ads_spread_modifier_matches_live_confirmed_manufacturers_and_shotgun_rules() {
        // Confirmed per-manufacturer spread modifiers (`WAVE_DE_REALGAME_PARITY.md`).
        assert!((ads_spread_modifier(Some("Sniper_Sight_Jakobs")) - (-0.5)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("  AR_SIGHT_JAKOBS  ")) - (-0.5)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("Pistol_Sight_Hyperion")) - (-0.4)).abs() < 1e-6);
        assert!(
            (ads_spread_modifier(Some("Sniper_Sight_Hyperion_FremingtonsEdge")) - (-0.4)).abs()
                < 1e-6
        );
        assert!((ads_spread_modifier(Some("dahl_scope")) - (-0.3)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("Pistol_Sight_Dahl")) - (-0.3)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("SG_Sight_Bandit")) - (-0.25)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("shotgun_sight_bandit")) - (-0.25)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("SG_Sight_None")) - (-0.25)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("  sg_sight_none  ")) - (-0.25)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("Shotgun_Sight_None")) - (-0.25)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("RL_Sight_Maliwan")) - (-0.2)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("SG_Sight_Torgue")) - (-0.2)).abs() < 1e-6);
        assert!((ads_spread_modifier(Some("AR_Sight_Vladof")) - (-0.15)).abs() < 1e-6);

        // Non-shotgun Bandit, Tediore, non-shotgun Sight_None, iron sights, and non-sight parts -> 0.0.
        for zero_case in [
            None,
            Some(""),
            Some("   "),
            Some("Pistol_Sight_None"),
            Some("AR_Sight_None"),
            Some("SMG_Sight_None"),
            Some("Sniper_Sight_None_Buffalo"),
            Some("Sniper_Sight_None_Longbow"),
            Some("AR_Sight_Bandit"),
            Some("Pistol_Sight_Bandit"),
            Some("SMG_Sight_Bandit"),
            Some("RL_Sight_Bandit"),
            Some("SMG_Sight_Tedior"),
            Some("Pistol_Sight_Tediore"),
            Some("Body_Jakobs"),
            Some("Grip_Hyperion"),
            Some("SG_Barrel_Bandit"),
            Some("AR_IronSight"),
        ] {
            assert_eq!(
                ads_spread_modifier(zero_case),
                0.0,
                "expected 0.0 spread modifier for {zero_case:?}"
            );
        }
    }

    #[test]
    fn wf1_foreground_fov_deg_for_family_matches_live_confirmed_and_unverified_bounds() {
        // Cooked FirstPersonMeshFOV (`WEAPON_VISUALS.md` sec 10 & `NATIVE_WEAPON_VISUALS.md` sec 4).
        assert_eq!(foreground_fov_deg_for_family(WeaponFamily::Pistol), 45.0);
        assert_eq!(foreground_fov_deg_for_family(WeaponFamily::Shotgun), 45.0);
        assert_eq!(foreground_fov_deg_for_family(WeaponFamily::AssaultRifle), 45.0);
        assert_eq!(foreground_fov_deg_for_family(WeaponFamily::Smg), 50.0);
        assert_eq!(UNARMED_FIRST_PERSON_FOV_DEG, 60.0);

        for family in [WeaponFamily::SniperRifle, WeaponFamily::Launcher] {
            let fov = foreground_fov_deg_for_family(family);
            assert!(
                fov.is_finite() && (45.0..=60.0).contains(&fov),
                "expected {family:?} foreground FOV in 45.0..=60.0, got {fov}"
            );
        }

        // Verify AdsState effective_fov_deg composes safely with foreground FOV and NaN/Inf inputs.
        let mut ads = AdsState::new(WeaponFamily::Shotgun);
        ads.set_zoom_fov_deg(zoom_fov_for_sight(WeaponFamily::Shotgun, Some("SG_Sight_Hyperion")));
        ads.blend = 1.0;
        assert!(ads.effective_fov_deg(foreground_fov_deg_for_family(WeaponFamily::Shotgun)).is_finite());
        assert!(ads.effective_fov_deg(f32::NAN).is_finite());
        assert!(ads.effective_fov_deg(f32::INFINITY).is_finite());
    }

    #[test]
    fn p3_aimed_fov_vertical_tangent_matches_live_4deg_turn_measurements() {
        let wide = 16.0_f32 / 9.0;
        // BL2 70-degree tangent baseline (`2 * atan(tan(base/2) * tan(zoom/2) / tan(70/2))`):
        // At PlayWorld's 90 deg horizontal hip FOV, ALL families zoom IN at BL2's true magnification ratios
        // (AR 45 deg -> ~61.22 deg = 1.69x, Pistol 50 deg -> ~67.32 deg = 1.50x, Shotgun 60 deg -> ~79.01 deg = 1.21x).
        let ar_fov_90 = aimed_fov_deg_vertical_tangent(45.0, wide, 90.0, 90.0);
        let sg_fov_90 = aimed_fov_deg_vertical_tangent(60.0, wide, 90.0, 90.0);
        let pistol_fov_90 = aimed_fov_deg_vertical_tangent(50.0, wide, 90.0, 90.0);
        assert!(
            (ar_fov_90 - 61.22).abs() < 0.2,
            "AR 45 deg zoom at 90 deg hip must map to ~61.22 deg horiz (1.69x), got {ar_fov_90}"
        );
        assert!(
            (pistol_fov_90 - 67.32).abs() < 0.2,
            "Pistol 50 deg zoom at 90 deg hip must map to ~67.32 deg horiz (1.50x), got {pistol_fov_90}"
        );
        assert!(
            (sg_fov_90 - 79.01).abs() < 0.2 && sg_fov_90 < 90.0,
            "Shotgun 60 deg zoom at 90 deg hip must zoom IN to ~79.01 deg horiz (1.21x), got {sg_fov_90}"
        );
        // At BL2's 16:9 horizontal hip FOV (~109.9 deg, matching live vertical 77.552 deg at 16:9),
        // the same 70-degree tangent baseline reproduces the live 4-degree turn measurements
        // (`WEAPON_VISUALS.md` section 24: AR ~80.4 deg, Shotgun ~99.3 deg).
        let bl2_16x9_hip_hfov = (2.0
            * atan_f64(tan_f64(f64::from(BL2_LIVE_DEFAULT_FOV_DEG).to_radians() * 0.5) * f64::from(wide)))
            .to_degrees() as f32;
        let ar_fov_110 = aimed_fov_deg_vertical_tangent(45.0, wide, bl2_16x9_hip_hfov, bl2_16x9_hip_hfov);
        let sg_fov_110 = aimed_fov_deg_vertical_tangent(60.0, wide, bl2_16x9_hip_hfov, bl2_16x9_hip_hfov);
        assert!(
            (ar_fov_110 - 80.38).abs() < 0.2,
            "AR 45 deg zoom at BL2 16:9 hip ({bl2_16x9_hip_hfov}) must match live ~80.4 deg, got {ar_fov_110}"
        );
        assert!(
            (sg_fov_110 - 99.32).abs() < 0.2 && sg_fov_110 < bl2_16x9_hip_hfov,
            "Shotgun 60 deg zoom at BL2 16:9 hip ({bl2_16x9_hip_hfov}) must match live ~99.3 deg, got {sg_fov_110}"
        );
        // Lower hip FOV setting narrows aimed FOV proportionally.
        assert!(aimed_fov_deg_vertical_tangent(45.0, wide, 70.0, 70.0) < ar_fov_90);
        // Unusable inputs fall back cleanly.
        assert_eq!(aimed_fov_deg_vertical_tangent(f32::NAN, wide, 90.0, 88.0), 88.0);
        assert_eq!(aimed_fov_deg_vertical_tangent(0.5, wide, 90.0, 88.0), 88.0);
        assert_eq!(aimed_fov_deg_vertical_tangent(45.0, 0.0, 90.0, 88.0), 88.0);

        let mut ar_ads = AdsState::new(WeaponFamily::AssaultRifle);
        ar_ads.set_aiming(true);
        ar_ads.step(0.25);
        assert!((ar_ads.effective_fov_deg(90.0) - ar_fov_90).abs() < 1e-3);

        let mut sg_ads = AdsState::new(WeaponFamily::Shotgun);
        sg_ads.set_aiming(true);
        sg_ads.step(0.25);
        assert!((sg_ads.effective_fov_deg(90.0) - sg_fov_90).abs() < 1e-3);
        assert!(sg_ads.effective_fov_deg(90.0) < 90.0);
    }

    #[test]
    fn p3_gun_wires_real_accuracy_pool_and_view_kick() {
        let stats = WeaponStats::new(25.0, 0.10, Some(1.0), Some(4000.0));
        let mut gun = Gun::new(Ok(stats));
        gun.accuracy_pool_mut().reset(false);
        assert_eq!(gun.accuracy_pool().min_value, 2.0);
        assert_eq!(gun.accuracy_pool().max_value, 12.0);
        assert_eq!(gun.accuracy_pool().idle_delay, 0.2);
        assert_eq!(gun.accuracy_pool().idle_rate, -8.0);

        // Fire one shot: pool rises by impulse (2.5 -> 4.5), kick target climbs.
        let world = CollisionWorld::new(Vec::new());
        let shot = gun.step(&world, true, [0.0; 3], Rotator::default(), 1.0 / 60.0, 1);
        assert!(shot.is_some());
        assert!((gun.accuracy_pool().value - 4.5).abs() < 1e-6);
        assert!(gun.kick().target_pitch > 0.0);

        // Hold for 0.15 s (< 0.20 s delay): pool stays at 4.5 while kick chases target.
        gun.tick_accuracy_and_kick(0.15);
        assert!((gun.accuracy_pool().value - 4.5).abs() < 1e-6);
        assert!(gun.kick().current_pitch > 0.0);

        // Wait 0.45 s more (total 0.60 s -> 0.40 s past delay -> -3.2 deg decay -> clamped at floor 2.0).
        gun.tick_accuracy_and_kick(0.45);
        assert!((gun.accuracy_pool().value - 2.0).abs() < 1e-6);

        // At full ADS (`zoom_effect = 1.0`), accuracy_pool_offset vanishes to (0, 0).
        gun.set_zoom_effect(1.0);
        let zoomed_off = gun.accuracy_pool_offset(0.1, 0.9);
        assert_eq!(zoomed_off.pitch, 0.0);
        assert_eq!(zoomed_off.yaw, 0.0);
    }

    #[test]
    fn cooked_pistol_kick_data_and_fov_ratio_scale_view_kick() {
        let stats = WeaponStats::new(15.0, 0.20, Some(1.0), Some(4500.0));
        let mut hip_gun = Gun::new(Ok(stats.clone()));
        assert_eq!(*hip_gun.kick_data(), COOKED_PISTOL_KICK_DATA);
        assert_eq!(hip_gun.kick_data().speed, 15.0);
        assert_eq!(hip_gun.kick_data().recovery_time, 0.30);
        assert_eq!(hip_gun.kick_data().zoom_multiplier, 1.4);
        assert_eq!(hip_gun.kick_data().down, 0.1);
        assert_eq!(hip_gun.kick_data().left, 1.0);
        assert_eq!(hip_gun.kick_data().right, 1.0);
        assert_eq!(hip_gun.kick_data().min_vertical, 0.4);
        assert_eq!(hip_gun.kick_data().min_horizontal, 0.0);
        assert!((hip_gun.kick_fov_ratio() - 1.0).abs() < 1e-9);

        let mut ads_gun = Gun::new(Ok(stats));
        ads_gun.set_zoom_effect(1.0);
        ads_gun.set_fov_deg(50.0, 70.0);
        let expected_fov_ratio = tan_f64(25.0_f64.to_radians()) / tan_f64(35.0_f64.to_radians());
        assert!((ads_gun.kick_fov_ratio() - expected_fov_ratio).abs() < 1e-9);

        let world = CollisionWorld::new(Vec::new());
        assert!(hip_gun.step(&world, true, [0.0; 3], Rotator::default(), 1.0 / 60.0, 1).is_some());
        assert!(ads_gun.step(&world, true, [0.0; 3], Rotator::default(), 1.0 / 60.0, 1).is_some());

        // Net ADS factor = fov_ratio * zoom_multiplier (0.66596 * 1.4 = 0.93234).
        let ratio = ads_gun.kick().target_pitch / hip_gun.kick().target_pitch;
        assert!(
            (ratio - expected_fov_ratio * 1.4).abs() < 1e-6,
            "ADS/hip kick ratio must match fov_ratio * zoom_multiplier ({}), got {ratio}",
            expected_fov_ratio * 1.4
        );
    }

    #[test]
    fn ads_fov_strictly_zooms_in_for_all_6_families() {
        let families = [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::Shotgun,
            WeaponFamily::AssaultRifle,
            WeaponFamily::SniperRifle,
            WeaponFamily::Launcher,
        ];

        for base_fov in [90.0_f32, 110.0_f32] {
            for family in families {
                let mut ads = AdsState::new(family);
                // Hip-fire: sensitivity scale == 1.0, dynamic accuracy pool scale == 1.0.
                assert!((ads.fov_sensitivity_scale(f64::from(base_fov)) - 1.0).abs() < 1e-6);
                assert!((ads.dynamic_accuracy_pool_scale() - 1.0).abs() < 1e-6);

                ads.set_aiming(true);
                ads.step(0.25);
                assert!((ads.blend - 1.0).abs() < 1e-5);
                assert!((ads.dynamic_accuracy_pool_scale() - 0.0).abs() < 1e-6);

                let eff = ads.effective_fov_deg(base_fov);
                assert!(
                    eff < base_fov,
                    "{family:?} at base_fov={base_fov} must strictly zoom IN, got eff={eff}"
                );
                let sens = ads.fov_sensitivity_scale(f64::from(base_fov));
                let expected_sens = (tan_f64(f64::from(eff).to_radians() * 0.5)
                    / tan_f64(f64::from(base_fov).to_radians() * 0.5))
                .clamp(0.05, 1.0);
                assert!(
                    (sens - expected_sens).abs() < 1e-6,
                    "{family:?} sensitivity scale mismatch: got {sens}, expected {expected_sens}"
                );
                assert!(sens < 1.0 && sens >= 0.05);
            }
        }

        // Per-manufacturer Sniper default ZoomedEndFOV (cooked Startup.upk):
        assert_eq!(AdsState::default_zoom_fov_for_manufacturer(WeaponFamily::SniperRifle, Some("Hyperion")), 30.0);
        assert_eq!(AdsState::default_zoom_fov_for_manufacturer(WeaponFamily::SniperRifle, Some("Jakobs")), 32.0);
        assert_eq!(AdsState::default_zoom_fov_for_manufacturer(WeaponFamily::SniperRifle, Some("Maliwan")), 34.0);
        assert_eq!(AdsState::default_zoom_fov_for_manufacturer(WeaponFamily::SniperRifle, Some("Dahl")), 36.0);
        assert_eq!(AdsState::default_zoom_fov_for_manufacturer(WeaponFamily::SniperRifle, Some("Vladof")), 38.0);

        // Maliwan zoomed recoil anim scale helper = 0.9; others = 0.1.
        assert!((zoomed_recoil_anim_scale_for_manufacturer(Some("Maliwan")) - 0.9).abs() < 1e-6);
        assert!((zoomed_recoil_anim_scale_for_manufacturer(Some("Dahl")) - 0.1).abs() < 1e-6);
    }
}

#[cfg(test)]
mod elemental_matrix_tests {
    use super::*;

    #[test]
    fn normal_mode_elemental_effectiveness_matrix_covers_all_elements_and_surfaces() {
        let cases = [
            // Fire: 1.5x Flesh / 0.75x Shield / 0.75x Armor
            (ElementalType::Fire, DefenseSurface::Flesh, 1.5),
            (ElementalType::Fire, DefenseSurface::Shield, 0.75),
            (ElementalType::Fire, DefenseSurface::Armor, 0.75),
            // Shock: 2.0x Shield / 1.0x Flesh & Armor
            (ElementalType::Shock, DefenseSurface::Flesh, 1.0),
            (ElementalType::Shock, DefenseSurface::Shield, 2.0),
            (ElementalType::Shock, DefenseSurface::Armor, 1.0),
            // Corrosive: 1.5x Armor / 0.8x Flesh / 0.75x Shield
            (ElementalType::Corrosive, DefenseSurface::Flesh, 0.8),
            (ElementalType::Corrosive, DefenseSurface::Shield, 0.75),
            (ElementalType::Corrosive, DefenseSurface::Armor, 1.5),
            // Slag: 1.0x across all surfaces
            (ElementalType::Slag, DefenseSurface::Flesh, 1.0),
            (ElementalType::Slag, DefenseSurface::Shield, 1.0),
            (ElementalType::Slag, DefenseSurface::Armor, 1.0),
            // Explosive: 1.0x Flesh / 0.8x Shield / 1.0x Armor
            (ElementalType::Explosive, DefenseSurface::Flesh, 1.0),
            (ElementalType::Explosive, DefenseSurface::Shield, 0.8),
            (ElementalType::Explosive, DefenseSurface::Armor, 1.0),
            // NonElemental: 1.0x Flesh & Shield / 0.8x Armor
            (ElementalType::NonElemental, DefenseSurface::Flesh, 1.0),
            (ElementalType::NonElemental, DefenseSurface::Shield, 1.0),
            (ElementalType::NonElemental, DefenseSurface::Armor, 0.8),
        ];
        for (elem, surf, expected) in cases {
            let actual = normal_mode_elemental_multiplier(elem, surf);
            assert!(
                (actual - expected).abs() < 1e-9,
                "expected {elem:?} vs {surf:?} = {expected}, got {actual}"
            );
            // Round-trip conversion with DamageElement is lossless.
            assert_eq!(ElementalType::from_damage_element(elem.to_damage_element()), elem);
        }
    }

    #[test]
    fn compute_elemental_damage_applies_slag_amp_crit_and_guards_non_finite() {
        // Fire on slagged Flesh with 2x crit: 100 * 1.5 * 2.0 * 2.0 = 600.
        let dmg = compute_elemental_damage(100.0, ElementalType::Fire, DefenseSurface::Flesh, true, Some(2.0));
        assert!((dmg - 600.0).abs() < 1e-9);

        // Slag damage on a slagged target does NOT self-amplify (stays 1.0x).
        let slag_on_slag = compute_elemental_damage(100.0, ElementalType::Slag, DefenseSurface::Flesh, true, None);
        assert!((slag_on_slag - 100.0).abs() < 1e-9);

        // Shock on slagged Shield: 100 * 2.0 * 2.0 = 400.
        let shock_shield =
            compute_elemental_damage(100.0, ElementalType::Shock, DefenseSurface::Shield, true, None);
        assert!((shock_shield - 400.0).abs() < 1e-9);

        // NaN / Inf / negative inputs yield 0.0 safely.
        assert_eq!(compute_elemental_damage(f64::NAN, ElementalType::Fire, DefenseSurface::Flesh, false, None), 0.0);
        assert_eq!(
            compute_elemental_damage(f64::INFINITY, ElementalType::Fire, DefenseSurface::Flesh, false, None),
            0.0
        );
        assert_eq!(compute_elemental_damage(-50.0, ElementalType::Fire, DefenseSurface::Flesh, false, None), 0.0);
        assert_eq!(
            compute_elemental_damage(100.0, ElementalType::Fire, DefenseSurface::Flesh, false, Some(f64::NAN)),
            0.0
        );
    }

    #[test]
    fn status_effect_accumulator_durations_ticks_slag_and_clamping() {
        assert_eq!(ElementalType::Fire.default_dot_duration_s(), 5.0);
        assert_eq!(ElementalType::Shock.default_dot_duration_s(), 2.0);
        assert_eq!(ElementalType::Corrosive.default_dot_duration_s(), 8.0);
        assert_eq!(ElementalType::Slag.default_dot_duration_s(), 8.0);
        assert_eq!(ElementalType::NonElemental.default_dot_duration_s(), 0.0);
        assert_eq!(ElementalType::Explosive.default_dot_duration_s(), 0.0);

        let mut acc = StatusEffectAccumulator::new();
        // Rejects non-status elements and non-finite inputs.
        assert!(!acc.apply(ElementalType::NonElemental, 10.0, None));
        assert!(!acc.apply(ElementalType::Explosive, 10.0, None));
        assert!(!acc.apply(ElementalType::Fire, f64::NAN, None));
        assert!(!acc.apply(ElementalType::Fire, -5.0, None));
        assert!(!acc.apply(ElementalType::Fire, 10.0, Some(f64::NAN)));
        assert!(!acc.apply(ElementalType::Fire, 10.0, Some(-1.0)));

        // Apply Burn (5.0 s @ 100 dps) + Slag (8.0 s).
        assert!(acc.apply(ElementalType::Fire, 100.0, None));
        assert!(acc.apply(ElementalType::Slag, 0.0, None));
        assert!(acc.is_slagged());
        assert!((acc.slag_remaining_s() - 8.0).abs() < 1e-9);
        assert_eq!(acc.slag_multiplier_for(ElementalType::Fire), 2.0);
        assert_eq!(acc.slag_multiplier_for(ElementalType::Slag), 1.0);

        // NaN / Inf / negative / zero dt must be safe no-ops without altering state.
        assert!(acc.step(f64::NAN, DefenseSurface::Flesh).is_empty());
        assert!(acc.step(f64::INFINITY, DefenseSurface::Flesh).is_empty());
        assert!(acc.step(-0.5, DefenseSurface::Flesh).is_empty());
        assert!(acc.step(0.0, DefenseSurface::Flesh).is_empty());
        assert!((acc.slag_remaining_s() - 8.0).abs() < 1e-9);

        // Step 5.0 s at 60 Hz: BL2's live-confirmed `dot_advance` pays per-frame overshoot past `0.33 s` twice
        // (`WEAPON_PROJECTILES.md:69`), so 60 Hz raw sum is slightly above `500.0` (~515.0) while every tick scales
        // by `1.5 (Flesh) * 2.0 (Slag) = 3.0x`.
        let mut raw_sum = 0.0;
        let mut surf_sum = 0.0;
        let mut tick_count = 0usize;
        for _ in 0..300 {
            for t in acc.step(1.0 / 60.0, DefenseSurface::Flesh) {
                assert_eq!(t.element, ElementalType::Fire);
                assert!(t.slagged_amplified);
                assert!((t.surface_damage - t.raw_damage * 3.0).abs() < 1e-9);
                raw_sum += t.raw_damage;
                surf_sum += t.surface_damage;
                tick_count += 1;
            }
        }
        assert!(tick_count >= 15, "expected >=15 Burn ticks over 5s at 0.33s period, got {tick_count}");
        assert!(raw_sum >= 500.0 && raw_sum <= 525.0, "expected ~515 raw Burn dmg at 60 Hz, got {raw_sum}");
        assert!((surf_sum - raw_sum * 3.0).abs() < 1e-6);

        // Zero-overshoot coarse step (5.0 s substepped at exact DOT_TICK_INTERVAL_S) yields exact 500.0 raw / 750.0 Flesh.
        let mut exact_acc = StatusEffectAccumulator::new();
        assert!(exact_acc.apply(ElementalType::Fire, 100.0, None));
        let exact_ticks = exact_acc.step(5.0, DefenseSurface::Flesh);
        let exact_raw: f64 = exact_ticks.iter().map(|t| t.raw_damage).sum();
        let exact_surf: f64 = exact_ticks.iter().map(|t| t.surface_damage).sum();
        assert!((exact_raw - 500.0).abs() < 1e-6, "expected exact 500.0 raw, got {exact_raw}");
        assert!((exact_surf - 750.0).abs() < 1e-6, "expected exact 750.0 Flesh, got {exact_surf}");
        // Slag still has ~3.0 s remaining.
        assert!(acc.is_slagged());
        assert!((acc.slag_remaining_s() - 3.0).abs() < 1e-6);

        // Advance remaining 3.1 s -> Slag expires cleanly.
        assert!(acc.step(3.1, DefenseSurface::Flesh).is_empty());
        assert!(!acc.is_slagged());
        assert!(acc.is_empty());
    }

    #[test]
    fn status_effect_accumulator_shock_refreshes_and_corrosive_stacks_bounded() {
        let mut acc = StatusEffectAccumulator::new();
        assert!(acc.apply(ElementalType::Shock, 50.0, None));
        assert!(acc.apply(ElementalType::Shock, 75.0, None));
        assert_eq!(acc.active_entries().len(), 1, "Shock must refresh single entry");
        assert!((acc.active_entries()[0].dps - 75.0).abs() < 1e-9);

        // Corrosive stacks in parallel up to MAX_ELEMENTAL_DOT_STACKS.
        for i in 0..(MAX_ELEMENTAL_DOT_STACKS + 4) {
            assert!(acc.apply(ElementalType::Corrosive, 10.0 + i as f64, None));
        }
        assert_eq!(acc.active_entries().len(), MAX_ELEMENTAL_DOT_STACKS);

        // Step 8.0 s against Armor -> every Corrosive stack finishes and clears cleanly.
        let ticks = acc.step(8.0, DefenseSurface::Armor);
        assert!(!ticks.is_empty());
        assert!(ticks.iter().all(|t| t.surface_damage.is_finite() && t.surface_damage > 0.0));
        assert!(acc.is_empty());
    }

    #[test]
    fn deterministic_proc_roll_is_repeatable_and_sanitized() {
        assert!(!deterministic_status_proc_from_unit(0.0, 1.0, 1.0, 1.0, 0.0));
        assert!(!deterministic_status_proc_from_unit(f64::NAN, 1.0, 1.0, 1.0, 0.0));
        assert!(!deterministic_status_proc_from_unit(0.5, f64::INFINITY, 1.0, 1.0, 0.0));
        assert!(!deterministic_status_proc_from_unit(0.5, 1.0, -1.0, 1.0, 0.0));
        assert!(deterministic_status_proc_from_unit(1.0, 1.0, 1.0, 1.0, 0.99));
        assert!(deterministic_status_proc_from_unit(0.25, 1.0, 1.0, 2.0, 0.49));
        assert!(!deterministic_status_proc_from_unit(0.25, 1.0, 1.0, 2.0, 0.51));

        let mut rng_a = GameRng::from_world_seed(0x5EED_CAFE, ParityMode::Off);
        let mut rng_b = GameRng::from_world_seed(0x5EED_CAFE, ParityMode::Off);
        let seq_a: Vec<bool> = (0..64)
            .map(|_| deterministic_status_proc_roll(0.25, 1.0, 1.0, 1.5, &mut rng_a))
            .collect();
        let seq_b: Vec<bool> = (0..64)
            .map(|_| deterministic_status_proc_roll(0.25, 1.0, 1.0, 1.5, &mut rng_b))
            .collect();
        assert_eq!(seq_a, seq_b);
        assert!(seq_a.iter().any(|&p| p) && seq_a.iter().any(|&p| !p));
    }

    #[test]
    fn gun_shot_damage_and_status_chance_helpers_apply_skill_modifiers() {
        let mut ws = WeaponStats::new(100.0, 0.2, Some(1.0), Some(4000.0));
        ws.firing_profile.element = DamageElement::Corrosive;
        ws.firing_profile.status = Some(StatusEffectSpec {
            element: DamageElement::Corrosive,
            dps: 40.0,
            duration_s: CORRODE_DOT_DURATION_S,
            base_chance: 0.20,
        });
        let mut gun = Gun::new(Ok(ws));
        gun.set_skill_modifiers(WeaponSkillModifiers {
            gun_damage_mult: 1.5,
            crit_damage_mult: 1.25,
            elemental_chance_mult: 1.5,
            ..WeaponSkillModifiers::default()
        });
        // Base 100 * 1.5 gun_dmg * 1.5 Armor * 2.0 Slag * (2.0 * 1.25 crit) = 1125.0.
        let dmg = gun
            .compute_shot_damage_against(DefenseSurface::Armor, true, true, 2.0)
            .expect("stats present");
        assert!((dmg - 1125.0).abs() < 1e-6, "expected 1125.0, got {dmg}");

        let chance = gun.effective_elemental_status_chance(1.0, 1.0);
        assert!((chance - 0.30).abs() < 1e-6, "expected 0.30 status chance, got {chance}");
    }

    const P5_10_DT: f64 = 1.0 / 60.0;

    #[test]
    fn p5_10_dahl_ads_burst_stops_cleanly_on_ads_release_empty_mag_and_scales_burst_impulse() {
        const DT: f64 = P5_10_DT;
        // Synthetic Dahl AR matching cooked `Startup.upk` / `WillowWeapon` rules:
        // hipfire full-auto (0), ADS 3-round burst, `zoom_fire_interval_scale = 0.70`, `zoom_spread_scale = 0.60`,
        // `BurstShotAccuracyImpulseScale = 0.30` (script-read, UNVERIFIED live).
        let mut ws = WeaponStats::new(24.0, 0.10, Some(1.0), Some(3000.0));
        ws.spread_degrees = 5.0;
        ws.burst_interval = 0.30;
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(60);
        ws.reload_time = Some(1.5);
        ws.firing_profile.quirks.dahl_ads_burst_count = 3;
        ws.firing_profile.zoom_fire_interval_scale = 0.70;
        ws.firing_profile.zoom_spread_scale = 0.60;

        let mut gun = Gun::new(Ok(ws));
        gun.configure_accuracy_pool(2.0, 12.0, -8.0, 0.2, false);
        gun.set_per_shot_accuracy_impulse(2.0);
        gun.set_burst_shot_accuracy_impulse_scale(cooked_dahl_burst_impulse_scale(WeaponFamily::AssaultRifle));
        assert!((gun.burst_shot_accuracy_impulse_scale() - COOKED_DAHL_AR_BURST_IMPULSE_SCALE).abs() < 1e-9);

        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(5101, ParityMode::Off);

        // Hipfire vs ADS spread and fire interval (`ZoomWeaponAttributeEffects`).
        gun.set_aiming_down_sights(false);
        assert!((gun.effective_spread_degrees() - 5.0).abs() < 1e-9);
        assert!((gun.effective_fire_interval_seconds() - 0.10).abs() < 1e-9);

        gun.set_aiming_down_sights(true);
        assert_eq!(gun.effective_burst_count(), 3);
        assert!((gun.effective_spread_degrees() - 3.0).abs() < 1e-9);
        assert!((gun.effective_fire_interval_seconds() - 0.07).abs() < 1e-9);

        // Fire a complete 3-round ADS burst with a single tap:
        // Shots 1 and 2 add `2.0 * 0.30 = 0.60 deg`; final shot 3 adds full `2.0 deg` (all inside 0.2 s idle delay).
        let mut shot_steps = Vec::new();
        let mut pool_after_shot = Vec::new();
        for step in 1..=35u64 {
            let held = step == 1;
            if gun
                .step_combat(&col, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                shot_steps.push(step);
                pool_after_shot.push(gun.accuracy_pool().value);
            }
        }
        assert_eq!(shot_steps.len(), 3, "ADS single tap must fire exact 3-round burst: {shot_steps:?}");
        assert!((pool_after_shot[0] - 2.6).abs() < 1e-6, "shot 1 scaled impulse: {pool_after_shot:?}");
        assert!((pool_after_shot[1] - 3.2).abs() < 1e-6, "shot 2 scaled impulse: {pool_after_shot:?}");
        assert!((pool_after_shot[2] - 5.2).abs() < 1e-6, "shot 3 full impulse: {pool_after_shot:?}");
        assert_eq!(gun.current_burst_shot_count(), 0);
        // Inter-shot gap (~0.07 s = 4-5 steps) is strictly shorter than scaled inter-burst delay (0.30 * 0.70 = 0.21 s ~ 13 steps).
        let gap_12 = shot_steps[1] - shot_steps[0];
        assert!(gap_12 <= 5, "ADS zoom_fire_interval_scale 0.70 should yield ~4-5 step inter-shot gap, got {gap_12}");

        // Release ADS immediately after shot 1 of a new ADS burst -> stops the remaining 2 owed rounds cleanly.
        let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), 0.5, 36);
        assert!(gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 37).is_some());
        assert!(gun.burst().active(), "burst must have 2 rounds owed right after shot 1");
        gun.set_aiming_down_sights(false);
        assert!(!gun.burst().active(), "releasing ADS must cancel owed Dahl ADS burst rounds");
        assert_eq!(gun.current_burst_shot_count(), 0);
        let mut extra_shots = 0usize;
        for step in 38..=60u64 {
            if gun
                .step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                extra_shots += 1;
            }
        }
        assert_eq!(extra_shots, 0, "no leftover ADS burst shots may fire after releasing ADS and trigger");

        // Magazine emptying mid-burst (2 rounds left in clip on a 3-round ADS burst) stops at 2 and auto-reloads.
        gun.sync_ammo(2, Some(20));
        gun.set_aiming_down_sights(true);
        let mut partial_burst_shots = 0usize;
        for step in 61..=90u64 {
            let held = step == 61;
            if gun
                .step_combat(&col, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                partial_burst_shots += 1;
            }
        }
        assert_eq!(partial_burst_shots, 2, "burst must terminate cleanly when magazine empties");
        assert!(!gun.burst().active());
        assert!(gun.is_reloading(), "emptying clip mid-burst must enter auto-reload");

        // Dahl Pistol (semi-auto hipfire `1`, ADS 2-round burst): releasing ADS mid-burst interrupts and requires re-press.
        let mut p_ws = WeaponStats::new(20.0, 0.10, Some(1.0), Some(3000.0));
        p_ws.automatic_burst_count = 1;
        p_ws.firing_profile.quirks.dahl_ads_burst_count = 2;
        let mut pistol = Gun::new(Ok(p_ws));
        pistol.set_aiming_down_sights(true);
        assert!(pistol.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, 1).is_some());
        assert!(pistol.burst().active());
        pistol.set_aiming_down_sights(false);
        assert!(!pistol.burst().active());
        assert!(pistol.burst().done, "semi-auto Dahl pistol requires a fresh press after ADS-release interrupt");
        assert!(pistol.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.2, 2).is_none());
    }

    #[test]
    fn p5_10_accuracy_pool_recovers_during_reload_two_cone_aim_and_hyperion_alternative_kick() {
        const DT: f64 = P5_10_DT;
        // 1. Non-Hyperion accuracy pool and view kick must recover during active reload (`WillowPlayerController`).
        let mut ws = WeaponStats::new(30.0, 0.08, Some(1.0), Some(3000.0));
        ws.clip_size = Some(10);
        ws.initial_clip = Some(10);
        ws.initial_total_ammo = Some(50);
        ws.reload_time = Some(2.0);
        let mut gun = Gun::new(Ok(ws));
        gun.configure_accuracy_pool(2.0, 12.0, -8.0, 0.2, false);
        gun.set_per_shot_accuracy_impulse(3.0);

        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(5102, ParityMode::Off);
        for step in 1..=20u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step);
        }
        let bloom_before_reload = gun.accuracy_pool().value;
        let kick_before_reload = gun.kick().target_pitch.abs() + gun.kick().target_yaw.abs();
        assert!(bloom_before_reload > 4.0, "shots should build bloom: {bloom_before_reload}");
        assert!(kick_before_reload > 10.0, "shots should build kick: {kick_before_reload}");

        assert!(gun.begin_reload());
        for step in 21..=110u64 {
            let _ = gun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!(
            gun.is_reloading(),
            "still inside 2.0 s reload after 1.5 s (90 steps)"
        );
        assert!(
            (gun.accuracy_pool().value - 2.0).abs() < 1e-6,
            "non-Hyperion accuracy pool must recover to min_value during reload, got {}",
            gun.accuracy_pool().value
        );
        assert!(
            gun.kick().target_pitch.abs() < 1e-6 && gun.kick().current_pitch.abs() < 1e-3,
            "non-Hyperion kick must recover during reload: {:?}",
            gun.kick()
        );

        // 2. Two-cone aim (`WillowPlayerController.GetAdjustedAimFor` + `WillowWeapon.AddSpread`):
        // hipfire draws both cones; full ADS collapses accuracy pool cone to zero with zero pool RNG draws.
        let mut rng_hip = GameRng::from_world_seed(5103, ParityMode::Off);
        let (_, pool_hip, spread_hip) = apply_two_cone_aim(Rotator::default(), 10.0, 0.0, 4.0, &mut rng_hip);
        assert!(pool_hip.pitch.abs() + pool_hip.yaw.abs() > 0.0);
        assert!(spread_hip.pitch.abs() + spread_hip.yaw.abs() > 0.0);

        let mut rng_ads = GameRng::from_world_seed(5103, ParityMode::Off);
        let (_, pool_ads, spread_ads) = apply_two_cone_aim(Rotator::default(), 10.0, 1.0, 4.0, &mut rng_ads);
        assert_eq!(pool_ads, Offset::default(), "full ADS collapses player accuracy pool cone to zero");
        assert!(spread_ads.pitch.abs() + spread_ads.yaw.abs() > 0.0);

        // 3. Hyperion `bAlternativeKickEnabled` (`AlternativeWeaponKick` driven by live `AccuracyPool.value`,
        // script-read `WillowWeapon.FireAmmunition`, `Startup.upk` Hyperion Pistol impulse `-2.0`).
        let mut h_ws = WeaponStats::new(25.0, 0.10, Some(1.0), Some(3000.0));
        h_ws.firing_profile.quirks.hyperion_reverse_recoil = true;
        let mut h_gun = Gun::new(Ok(h_ws));
        h_gun.set_per_shot_accuracy_impulse(cooked_hyperion_impulse_deg(WeaponFamily::Pistol));
        h_gun.set_alternative_kick_enabled(true);
        assert!(h_gun.is_alternative_kick_enabled());
        assert!((h_gun.accuracy_pool().value - 12.0).abs() < 1e-9);

        let mut per_shot_pool = Vec::new();
        let mut per_shot_kick_mag = Vec::new();
        for i in 0..5u64 {
            // Reset kick between isolated shots so each shot's kick target reflects that shot's AlternativeWeaponKick.
            let before_pool = h_gun.accuracy_pool().value;
            assert!(h_gun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.12, i + 1).is_some());
            let after_pool = h_gun.accuracy_pool().value;
            assert!(after_pool < before_pool, "Hyperion negative impulse must tighten accuracy pool");
            per_shot_pool.push(after_pool);
            // Measure fresh target pitch jump using a dedicated reset check via `Kick::amount(after_pool, ...)`.
            let expected_kick_ru = Kick::amount(after_pool, 0.0, h_gun.kick_data().zoom_multiplier);
            per_shot_kick_mag.push(expected_kick_ru);
        }
        for i in 1..per_shot_kick_mag.len() {
            assert!(
                per_shot_kick_mag[i] < per_shot_kick_mag[i - 1],
                "AlternativeWeaponKick must decrease as pool tightens: {per_shot_kick_mag:?}"
            );
        }
        assert!((per_shot_pool[4] - 2.0).abs() < 1e-6, "5 shots of -2 deg from 12 deg reaches 2 deg floor");
    }

    #[test]
    fn p5_10_reload_cancel_matrix_phaselock_swap_melee_grenade_vs_sprint_zoom_fire() {
        const DT: f64 = P5_10_DT;
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(5104, ParityMode::Off);
        let make_gun = || {
            let mut ws = WeaponStats::new(20.0, 0.10, Some(1.0), Some(3000.0));
            ws.clip_size = Some(10);
            ws.initial_clip = Some(4);
            ws.initial_total_ammo = Some(50);
            ws.reload_time = Some(1.0);
            ws.reload_complete_percent = 0.6;
            Gun::new(Ok(ws))
        };

        // Confirmed live (`REALGAME_GROUND_TRUTH.md`): Phaselock cast aborts reload before refill_at (clip stays 4).
        let mut g = make_gun();
        assert!(g.begin_reload());
        for step in 1..=15u64 {
            let _ = g.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        let pl_early = g.interrupt_for_action(ReloadInterruptReason::PhaselockCast);
        assert!(pl_early.reload_canceled);
        assert!(!g.is_reloading());
        assert_eq!(g.ammo().unwrap().in_clip, 4, "abort before refill_at must keep clip unrefilled");

        // Phaselock cast AFTER refill_at (0.6 s = 36 steps) aborts recovery while preserving refilled clip (10).
        assert!(g.begin_reload());
        for step in 16..=55u64 {
            let _ = g.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!(g.reload_state().unwrap().refilled);
        let pl_late = g.interrupt_for_action(ReloadInterruptReason::PhaselockCast);
        assert!(pl_late.reload_canceled);
        assert!(!g.is_reloading());
        assert_eq!(g.ammo().unwrap().in_clip, 10, "abort after refill_at must preserve refilled clip");

        // WeaponSwap (`WillowWeapon.TryPutDown`, script-read) cancels reload and unzooms.
        let mut g_swap = make_gun();
        g_swap.set_aiming_down_sights(true);
        assert!(g_swap.begin_reload());
        let swap_out = g_swap.interrupt_for_action(ReloadInterruptReason::WeaponSwap);
        assert!(swap_out.reload_canceled);
        assert!(swap_out.unzoomed);
        assert!(!g_swap.is_reloading());
        assert!(!g_swap.aiming_down_sights());

        // Melee & GrenadeThrow (`PerformSharedWeaponActions`, script-read) cancel reload, unzoom, and request
        // post-action `CheckReload()` when clip is empty.
        for reason in [ReloadInterruptReason::Melee, ReloadInterruptReason::GrenadeThrow] {
            let mut g_act = make_gun();
            g_act.sync_ammo(0, Some(30));
            g_act.set_aiming_down_sights(true);
            assert!(g_act.begin_reload());
            let out = g_act.interrupt_for_action(reason);
            assert!(out.reload_canceled, "{reason:?} must cancel reload");
            assert!(out.unzoomed, "{reason:?} must force unzoom");
            assert!(out.needs_post_action_reload_check, "{reason:?} must schedule WeaponActionComplete CheckReload");
            assert!(!g_act.is_reloading());
            assert!(
                g_act.check_auto_reload_after_action(),
                "CheckReload after {reason:?} on empty clip must start auto-reload"
            );
            assert!(g_act.is_reloading());
            assert!(!g_act.reload_state().unwrap().manual);
        }

        // Sprint, Zoom, and Fire (`BeginSprint` / `WeaponReloading`, script-read) do NOT cancel active reload!
        for reason in [
            ReloadInterruptReason::Sprint,
            ReloadInterruptReason::Zoom,
            ReloadInterruptReason::Fire,
        ] {
            assert!(!reason.cancels_reload());
            let mut g_keep = make_gun();
            assert!(g_keep.begin_reload());
            let out = g_keep.interrupt_for_action(reason);
            assert!(!out.reload_canceled, "{reason:?} must NOT cancel active reload");
            assert!(g_keep.is_reloading());
        }
        // Confirm reload finishes cleanly after a Sprint interrupt.
        let mut g_sprint = make_gun();
        assert!(g_sprint.begin_reload());
        let _ = g_sprint.interrupt_for_action(ReloadInterruptReason::Sprint);
        for step in 1..=65u64 {
            let _ = g_sprint.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), DT, step);
        }
        assert!(!g_sprint.is_reloading());
        assert_eq!(g_sprint.ammo().unwrap().in_clip, 10, "reload uninterrupted by sprint must refill clip");
    }

    #[test]
    fn p5_10_jakobs_vladof_tediore_and_maliwan_brand_parity() {
        const DT: f64 = P5_10_DT;
        let col = CollisionWorld::new(Vec::new());
        let mut rng = GameRng::from_world_seed(5105, ParityMode::Off);

        // 1. Jakobs: fires as fast as trigger is pulled up to `0.06 s`, ignores `BurstInterval` (`AutomaticBurstCount == 1`).
        let mut j_ws = WeaponStats::new(50.0, COOKED_JAKOBS_SEMI_FIRE_INTERVAL_S, Some(1.0), Some(3000.0));
        j_ws.burst_interval = 0.50; // Must be ignored because `AutomaticBurstCount == 1` (`HandleFinishedFiring`).
        j_ws.clip_size = Some(12);
        j_ws.initial_clip = Some(12);
        j_ws.initial_total_ammo = Some(60);
        let mut jakobs = Gun::new(Ok(j_ws));
        jakobs.set_jakobs_semi_auto(true);
        assert!(jakobs.is_jakobs_semi_auto());
        assert_eq!(jakobs.effective_burst_count(), 1);

        // Holding trigger fires exactly once.
        let mut hold_shots = 0usize;
        for step in 1..=20u64 {
            if jakobs
                .step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                hold_shots += 1;
            }
        }
        assert_eq!(hold_shots, 1, "Jakobs holding trigger must fire only 1 round");

        // Rapid tap-release-tap every 4 steps (0.0667 s > 0.06 s) fires on every press, ignoring 0.50 s burst_interval.
        let mut tap_shots = 0usize;
        for step in 21..=45u64 {
            let held = (step - 21) % 4 == 1;
            if jakobs
                .step_combat(&col, &[], &mut rng, held, [0.0; 3], Rotator::default(), DT, step)
                .is_some()
            {
                tap_shots += 1;
            }
        }
        assert!(tap_shots >= 5, "Jakobs rapid trigger taps must ignore 0.50 s burst_interval, got {tap_shots}");

        // 2. Vladof cooked `SpinUpSpec` presets & `BarrelSpinState` transitions (UNVERIFIED live, cooked `Startup.upk`).
        let mut v_minigun_ws = WeaponStats::new(15.0, 0.10, Some(1.0), Some(3000.0));
        v_minigun_ws.firing_profile.spin_up = vladof_minigun_spin_up_spec();
        let mut minigun = Gun::new(Ok(v_minigun_ws));
        assert_eq!(minigun.barrel_spin_state(), BarrelSpinState::Idle);
        assert!((minigun.effective_fire_interval_seconds() - 0.30).abs() < 1e-6);

        let _ = minigun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.75, 1);
        assert_eq!(minigun.barrel_spin_state(), BarrelSpinState::SpinningUp);
        assert!((minigun.spin_percent() - 0.5).abs() < 1e-6);
        assert!((minigun.effective_fire_interval_seconds() - 0.20).abs() < 1e-6);

        let _ = minigun.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.80, 2);
        assert_eq!(minigun.barrel_spin_state(), BarrelSpinState::FullySpunUp);
        assert!((minigun.effective_fire_interval_seconds() - 0.10).abs() < 1e-6);

        let _ = minigun.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), 0.50, 3);
        assert_eq!(minigun.barrel_spin_state(), BarrelSpinState::SpinningDown);

        let mut shred_ws = WeaponStats::new(15.0, 0.10, Some(1.0), Some(3000.0));
        shred_ws.firing_profile.spin_up = vladof_shredifier_spin_up_spec();
        let mut shred = Gun::new(Ok(shred_ws));
        let _ = shred.step_combat(&col, &[], &mut rng, true, [0.0; 3], Rotator::default(), 0.75, 1);
        assert_eq!(shred.barrel_spin_state(), BarrelSpinState::FullySpunUp);
        let _ = shred.step_combat(&col, &[], &mut rng, false, [0.0; 3], Rotator::default(), 3.0, 2);
        assert!((shred.spin_percent() - 0.5).abs() < 1e-6, "Shredifier 6.0 s spin-down at 3.0 s == 0.5");

        // 3. Tediore live-confirmed throw damage (`WEAPON_PROJECTILES.md:73`) & cooked family specs (`Startup.upk`).
        assert!((tediore_live_throw_damage(25.891, 10) - 258.91).abs() < 1e-6);
        assert!((tediore_live_throw_damage(25.891, 0) - 0.0).abs() < 1e-9);
        let pistol_spec = tediore_throw_spec_for_family(WeaponFamily::Pistol);
        assert!((pistol_spec.speed - 2_700.0).abs() < 1e-6 && (pistol_spec.gravity_scale - 0.85).abs() < 1e-6);
        assert!((pistol_spec.splash_radius - 120.0).abs() < 1e-6 && !pistol_spec.full_damage);
        let smg_spec = tediore_throw_spec_for_family(WeaponFamily::Smg);
        assert!(smg_spec.full_damage && (smg_spec.splash_radius - 160.0).abs() < 1e-6);
        let sg_spec = tediore_throw_spec_for_family(WeaponFamily::Shotgun);
        assert!((sg_spec.upward_velocity_bonus - 400.0).abs() < 1e-6 && (sg_spec.splash_radius - 200.0).abs() < 1e-6);
        let rl_spec = tediore_throw_spec_for_family(WeaponFamily::Launcher);
        assert!((rl_spec.speed - 800.0).abs() < 1e-6 && (rl_spec.gravity_scale - 0.10).abs() < 1e-6);

        // 4. Maliwan full status proc chance (`NATIVE_WEAPON_FIRING.md` section 4.2) & Slag `bNoStatusEffectChanceFalloff`.
        let rows = [
            LevelChanceScale { level_difference: 1, higher: 1.25, lower: 0.80 },
            LevelChanceScale { level_difference: 2, higher: 1.50, lower: 0.60 },
        ];
        let mut m_fire_ws = WeaponStats::new(40.0, 0.25, Some(1.0), Some(3000.0));
        m_fire_ws.firing_profile.element = DamageElement::Fire;
        m_fire_ws.firing_profile.status = Some(StatusEffectSpec {
            element: DamageElement::Fire,
            dps: 30.0,
            duration_s: 5.0,
            base_chance: 0.20,
        });
        let m_fire = Gun::new(Ok(m_fire_ws));
        // Base 20% * 0.60 (Maliwan pistol base mod) * 1.30 (Maliwan +0.30) * (0.25 / 0.50)^1.0 * 1.25 (+1 lvl) * 0.5 radius
        // = 20 * 0.60 * 1.30 * 0.5 * 1.25 * 0.5 * 0.01 = 0.04875.
        let fire_chance = m_fire.effective_elemental_status_chance_full(
            1.0,
            MALIWAN_PISTOL_BASE_STATUS_CHANCE_MOD,
            1.30,
            0.50,
            1.0,
            1.0,
            11,
            10,
            &rows,
            0.5,
            1.0,
        );
        assert!((fire_chance - 0.04875).abs() < 1e-6, "expected 0.04875 Fire status chance, got {fire_chance}");

        // Slag (`Status_Amp.bNoStatusEffectChanceFalloff = true`) ignores `radius_scale = 0.1`!
        let mut m_slag_ws = WeaponStats::new(40.0, 0.25, Some(1.0), Some(3000.0));
        m_slag_ws.firing_profile.element = DamageElement::Slag;
        m_slag_ws.firing_profile.status = Some(StatusEffectSpec {
            element: DamageElement::Slag,
            dps: 0.0,
            duration_s: 8.0,
            base_chance: 0.20,
        });
        let m_slag = Gun::new(Ok(m_slag_ws));
        let slag_at_edge = m_slag.effective_elemental_status_chance_full(
            1.0,
            MALIWAN_PISTOL_BASE_STATUS_CHANCE_MOD,
            1.30,
            0.50,
            1.0,
            1.0,
            11,
            10,
            &rows,
            0.1,
            1.0,
        );
        let slag_at_center = m_slag.effective_elemental_status_chance_full(
            1.0,
            MALIWAN_PISTOL_BASE_STATUS_CHANCE_MOD,
            1.30,
            0.50,
            1.0,
            1.0,
            11,
            10,
            &rows,
            1.0,
            1.0,
        );
        assert!(
            (slag_at_edge - slag_at_center).abs() < 1e-9 && (slag_at_edge - 0.0975).abs() < 1e-6,
            "Slag must ignore splash radius chance falloff: edge={slag_at_edge}, center={slag_at_center}"
        );
        assert!((m_slag.effective_elemental_status_chance(1.0, 0.1) - 0.20).abs() < 1e-9);

        // Threshold guard: chance <= 0.0001 clamps to 0.0 (`NATIVE_WEAPON_TRIGGER_AMMO.md` section 8).
        let tiny = evaluate_full_status_chance(&StatusProcFactors {
            base_chance_percent: 0.005,
            element: DamageElement::Fire,
            ..StatusProcFactors::default()
        });
        assert_eq!(tiny, 0.0, "chance <= 0.0001 must return 0.0");
    }
}
