//! Owner: lane W1-GUN-FIRING-LOGIC (`lane/w1-generic-part-driven-gun-firing-and-projectiles`).
//!
//! Generic, part-driven weapon firing profile data and cooked-package extractor for Borderlands 2 weapons in `ow-host`.
//! No per-gun table is hardcoded here: firing kind, bullet/rocket speed, `AirFriction`, `FiringPatternLines`,
//! `TraceExtent`, `ProjectileDefinition`, `Behavior_Explode` splash & falloff bands, `ExplosionOverrideDefinition`,
//! barrel spin-up, Tediore reload-throw projectiles, status effects, and manufacturer quirks are all extracted
//! generically from cooked weapon parts so vanilla and custom/modded part combinations work through one data path.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification status
//! Rules and defaults cite `docs/verification/WEAPON_PROJECTILES.md` (section 3 table rows, by line number) and
//! `docs/verification/NATIVE_WEAPON_FIRING.md`:
//! - **Confirmed live**:
//!   - `FireType` routing: `EWWFT_Bullet` -> light bullet manager, `EWWFT_Rocket` -> projectile actor
//!     (`WEAPON_PROJECTILES.md:57`).
//!   - Light bullet speed = `FiringModeDefinition.Speed * WeaponProjectileSpeedMultiplier`, no gravity
//!     (`WEAPON_PROJECTILES.md:58`).
//!   - `AirFriction` acceleration/drag factor (`-10.0` / `-6.0` on Torgue gyrojets, `WEAPON_PROJECTILES.md:59`).
//!   - Rocket `MaxSpeed = SpeedFormula * WeaponProjectileSpeedMultiplier` (`WEAPON_PROJECTILES.md:60`).
//!   - Weapon rockets do not fall (`gravity_scale = 0.0`); Tediore thrown guns fall at `GravityScaling * 1000`
//!     (live pistol throw `GravityScaling = 0.85`, `WEAPON_PROJECTILES.md:61`).
//!   - `bDisableRadiusDamageFalloff` full splash damage inside radius (`WEAPON_PROJECTILES.md:66`).
//!   - Damage type `MaxDamageRadius` / `MinDamageRadius` / `MinDamagePercent` falloff bands (`WEAPON_PROJECTILES.md:67`).
//!   - Tediore reload throw damage = `card_damage * rounds_left`, split `50%` direct + `50%` radius-120 splash with
//!     falloff (`WEAPON_PROJECTILES.md:73`).
//! - **UNVERIFIED in the running game**:
//!   - Firing mode precedence (`Barrel.CustomFiringModeDefinition` -> `Elemental.CustomFiringModeDefinition` ->
//!     `WeaponTypeDefinition.DefaultFiringModeDefinition`), `TraceExtent` box sweep half-extent, `FiringPatternLines`
//!     decoding (`FiringPatternLine` struct schema), spin-up interval ramp (`BSM_SpinUpToFullFireRate`),
//!     `ExplosionOverrideDefinition` condition matching (except Maliwan shock pistol `0.8x` live number,
//!     `WEAPON_PROJECTILES.md:78`), ricochet/bounce budgets, split-projectile primitives, and manufacturer fallback
//!     quirks (Dahl ADS burst, Hyperion reverse recoil, Jakobs semi-auto, Tediore fallback defaults).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use ow_combat::firing::{Falloff, Pattern, PatternLine, explosion_radius};
use ow_core::ObjectPath;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::package::{MAX_OUTER_DEPTH, Package, PackageError};
use ow_package::props::{self, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

/// Default maximum trace/bullet range when `WeaponTypeDefinition.Range` is absent, uu (matches `weapon::PROBE_RANGE`;
/// host stand-in, UNVERIFIED).
pub const DEFAULT_MAX_RANGE_UU: f64 = 100_000.0;

/// Default light-bullet lifetime when `FiringModeDefinition.Lifetime` is absent, seconds
/// (`NATIVE_WEAPON_FIRING.md` section 2.2 class default 5 s, UNVERIFIED).
pub const DEFAULT_PROJECTILE_LIFETIME_S: f64 = 5.0;

/// Default light-bullet speed when a non-hitscan `EWWFT_Bullet` mode omits `Speed`, uu/s
/// (`NATIVE_WEAPON_FIRING.md` section 2.2 class default 2000, UNVERIFIED).
pub const DEFAULT_LIGHT_BULLET_SPEED_UU_S: f64 = 2_000.0;

/// Default rocket projectile speed when `ProjectileDefinition.SpeedFormula` is absent, uu/s (host fallback, UNVERIFIED).
pub const DEFAULT_ROCKET_SPEED_UU_S: f64 = 3_000.0;

/// Default Tediore thrown-weapon launch speed when `SpeedFormula` is absent, uu/s (host fallback, UNVERIFIED).
pub const DEFAULT_TEDIORE_THROW_SPEED_UU_S: f64 = 1_200.0;

/// Default Tediore thrown-weapon `GravityScaling` (live Tediore pistol throw measured `vz` slope `-850 = 0.85 * 1000`,
/// `WEAPON_PROJECTILES.md:61`; fallback for other Tediore weapon types is UNVERIFIED).
pub const DEFAULT_TEDIORE_GRAVITY_SCALE: f64 = 0.85;

/// Default Tediore reload-throw splash radius, uu (confirmed live for pistol throw in `WEAPON_PROJECTILES.md:73`;
/// fallback for other Tediore weapon types is UNVERIFIED).
pub const DEFAULT_TEDIORE_SPLASH_RADIUS_UU: f64 = 120.0;

/// Default Dahl ADS burst round count when a Dahl weapon omits `AutomaticBurstCount` (host fallback, UNVERIFIED).
pub const DEFAULT_DAHL_ADS_BURST_COUNT: i32 = 3;

/// Default Dahl SMG ADS burst round count for clean-room gun-feel profiles (`4-round` SMG burst; `UNVERIFIED` host fallback).
pub const DEFAULT_DAHL_SMG_ADS_BURST_COUNT: i32 = 4;

/// Minimum sanitized projectile lifetime in seconds (host numeric guard, UNVERIFIED).
pub const MIN_PROJECTILE_LIFETIME_S: f64 = 0.05;

/// Strict maximum sanitized projectile lifetime in seconds so no projectile leaks indefinitely (host guard, UNVERIFIED).
pub const MAX_PROJECTILE_LIFETIME_S: f64 = 12.0;

/// Strict maximum sanitized splash explosion radius in uu (host numeric guard, UNVERIFIED).
pub const MAX_SPLASH_RADIUS_UU: f64 = 2_000.0;

/// Strict maximum absolute `AirFriction` magnitude (`1/s`) admitted into simulation (host numeric guard, UNVERIFIED).
pub const MAX_AIR_FRICTION_ABS: f64 = 200.0;

/// Strict maximum projectile gravity multiplier (`* 1000 uu/s^2`) admitted into simulation (host guard, UNVERIFIED).
pub const MAX_GRAVITY_SCALE: f64 = 10.0;

/// Strict maximum trace / projectile range in uu (host numeric guard, UNVERIFIED).
pub const MAX_PROJECTILE_RANGE_UU: f64 = 1_000_000.0;

/// Default fuse / lifetime for a Tediore reload-thrown weapon projectile in seconds (host bound, UNVERIFIED).
pub const DEFAULT_TEDIORE_THROW_LIFETIME_S: f64 = 6.0;

/// Clean-room Maliwan elemental status proc chance bonus multiplier (`+30%`; `UNVERIFIED` host tuning).
pub const MALIWAN_ELEMENTAL_PROC_BONUS_SCALE: f64 = 1.30;

/// Clean-room Maliwan innate elemental splash damage bonus multiplier (`+20%`; `UNVERIFIED` host tuning).
pub const MALIWAN_ELEMENTAL_SPLASH_BONUS_SCALE: f64 = 1.20;

/// Small files at or below 256 KiB include a full FNV-1a content fingerprint in cache keys so rapid in-place
/// same-size synthetic rewrites within one filesystem `mtime` clock tick never collide (host cache tuning
/// constant, UNVERIFIED).
const SMALL_FILE_FINGERPRINT_LIMIT: u64 = 256 * 1024;

/// Maximum number of per-package export/property indices retained in the process-wide bounded cache
/// (host cache tuning constant, UNVERIFIED).
const MAX_CACHED_PACKAGE_INDICES: usize = 8;

/// Maximum number of extracted [`WeaponFiringCatalog`] entries retained in the process-wide bounded cache
/// (host cache tuning constant, UNVERIFIED).
const MAX_CACHED_FIRING_CATALOGS: usize = 8;

/// Minimum `WeaponTypeDefinition` count before catalog extraction fans out across worker threads via
/// `std::thread::scope` (below this threshold sequential decoding avoids thread-spawn overhead; host tuning
/// constant, UNVERIFIED).
const PARALLEL_CATALOG_MIN_DEFINITIONS: usize = 8;

/// Maximum worker threads spawned during parallel catalog extraction (clamped to `available_parallelism`;
/// host tuning constant, UNVERIFIED).
const MAX_CATALOG_DECODE_WORKERS: usize = 8;

/// Array schema lines matching `tools/weapon_firing.py::SCHEMA_LINES` and `tools/weapon_stats.py::SCHEMA_LINES`
/// for firing-mode, pattern, explosion, attribute-effect, and attribute-slot decoding.
const FIRING_ARRAY_SCHEMA: &str = "\
FiringPatternLines=StructProperty:FiringPatternLine\n\
StatusEffectChanceScales=StructProperty:StatusEffectChanceScale\n\
Explosions=StructProperty:ConditionalExplosionData\n\
WeaponAttributeEffects=StructProperty:AttributeEffectData\n\
ZoomWeaponAttributeEffects=StructProperty:AttributeEffectData\n\
AttributeSlotEffects=StructProperty:AttributeSlotEffectData\n\
AttributeSlotUpgrades=StructProperty:AttributeSlotUpgradeData\n\
";

/// How a weapon firing mode delivers each pellet (`FiringModeDefinition.EWillowWeaponFireType`,
/// `NATIVE_WEAPON_FIRING.md` section 1.1; bullet vs rocket path confirmed live in `WEAPON_PROJECTILES.md:57`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeaponFireKind {
    /// Immediate ray/box sweep (`EWWFT_HitScan`).
    #[default]
    InstantHit,
    /// Simulated light bullet (`EWWFT_Bullet`, `WillowLightProjectileManager`).
    LightBullet,
    /// Spawned rocket / heavy projectile actor (`EWWFT_Rocket` / `ProjectileDefinition`).
    RocketProjectile,
    /// Continuous/instant weapon beam (`EWWFT_Beam`; host treats as beam/trace stand-in, UNVERIFIED).
    Beam,
}

/// Elemental damage channel of a shot, explosion, or status effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum DamageElement {
    #[default]
    Normal,
    Fire,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl DamageElement {
    /// Human-readable canonical label for HUD, logs, and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            DamageElement::Normal => "Normal",
            DamageElement::Fire => "Fire",
            DamageElement::Shock => "Shock",
            DamageElement::Corrosive => "Corrosive",
            DamageElement::Slag => "Slag",
            DamageElement::Explosive => "Explosive",
        }
    }

    /// Infers a [`DamageElement`] from a card element name, `EDamageType` enum text, or `DamageTypeDefinition` path.
    pub fn from_str_lossy(raw: &str) -> DamageElement {
        let lower = raw.trim().to_ascii_lowercase();
        let has_amp_token = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "amp");
        if lower.contains("explosive") {
            DamageElement::Explosive
        } else if lower.contains("corrosive") || lower.contains("acid") {
            DamageElement::Corrosive
        } else if lower.contains("shock") || lower.contains("electric") {
            DamageElement::Shock
        } else if lower.contains("slag") || has_amp_token {
            DamageElement::Slag
        } else if lower.contains("fire")
            || lower.contains("incendiary")
            || lower.contains("incindiary")
            || lower.contains("ignite")
        {
            DamageElement::Fire
        } else {
            DamageElement::Normal
        }
    }

    /// True if this element can apply a lingering status effect (Fire, Shock, Corrosive, Slag).
    pub const fn has_status_effect(self) -> bool {
        matches!(
            self,
            DamageElement::Fire | DamageElement::Shock | DamageElement::Corrosive | DamageElement::Slag
        )
    }
}

/// Area-of-effect splash parameters from `Behavior_Explode` and the explosion's `WillowDamageTypeDefinition`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplashSpec {
    /// Explosion radius, uu (`ow_combat::firing::explosion_radius`: cooked `0` becomes `256.0`).
    pub radius: f64,
    /// Splash damage multiplier applied to the shot's base/card damage (e.g. `1.0` rocket, `0.8` Maliwan pistol,
    /// `0.85` Torgue shotgun, `0.5` Tediore throw).
    pub damage_scale: f64,
    /// `bDisableRadiusDamageFalloff`: when true, full splash damage everywhere inside `radius`
    /// (confirmed live in `WEAPON_PROJECTILES.md:66`).
    pub full_damage: bool,
    /// `CalcRadiusDamageScale` bands (`MaxDamageRadius`, `MinDamageRadius`, `MinDamagePercent`; confirmed live in
    /// `WEAPON_PROJECTILES.md:67`).
    pub falloff: Falloff,
    /// Splash impulse magnitude (`MomentumFormula`, scaled by `radius_damage_scale`).
    pub momentum: f64,
    /// Damage element dealt by the splash.
    pub element: DamageElement,
}

impl Default for SplashSpec {
    fn default() -> Self {
        Self {
            radius: 256.0,
            damage_scale: 1.0,
            full_damage: false,
            falloff: Falloff::default(),
            momentum: 0.0,
            element: DamageElement::Explosive,
        }
    }
}

impl SplashSpec {
    /// Returns a finite, bounds-clamped copy of this splash spec, or `None` when `radius` is non-finite or `<= 0.0`
    /// (`UNVERIFIED` host physics safety guard).
    pub fn sanitized(self) -> Option<Self> {
        if !(self.radius.is_finite() && self.radius > 0.0) {
            return None;
        }
        let max_r = if self.falloff.max_damage_radius.is_finite() {
            self.falloff.max_damage_radius.clamp(0.0, 1.0)
        } else {
            0.2
        };
        let min_r = if self.falloff.min_damage_radius.is_finite() {
            self.falloff.min_damage_radius.clamp(max_r, 1.0)
        } else {
            max_r.max(0.8)
        };
        let min_pct = if self.falloff.min_damage_percent.is_finite() {
            self.falloff.min_damage_percent.clamp(0.0, 1.0)
        } else {
            0.2
        };
        Some(Self {
            radius: self.radius.clamp(1.0, MAX_SPLASH_RADIUS_UU),
            damage_scale: if self.damage_scale.is_finite() && self.damage_scale >= 0.0 {
                self.damage_scale.clamp(0.0, 100.0)
            } else {
                0.0
            },
            full_damage: self.full_damage,
            falloff: Falloff {
                max_damage_radius: max_r,
                min_damage_radius: min_r,
                min_damage_percent: min_pct,
            },
            momentum: if self.momentum.is_finite() && self.momentum >= 0.0 {
                self.momentum.clamp(0.0, 200_000.0)
            } else {
                0.0
            },
            element: self.element,
        })
    }
}

/// Elemental status effect specification attached to a weapon's hits (`StatusEffectDefinition` + card evaluation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusEffectSpec {
    pub element: DamageElement,
    /// Damage per second for DOT elements (`StatusEffectDamage`; `0.0` for Slag).
    pub dps: f64,
    /// Effect duration in seconds (`BaseDuration`; Slag live `8.0 s`, `WEAPON_PROJECTILES.md` section 4).
    pub duration_s: f64,
    /// Base proc probability in `0.0..=1.0` (e.g. `0.15` for 15%).
    pub base_chance: f64,
}

impl StatusEffectSpec {
    /// Computes the clamped proc probability in `[0.0, 1.0]` using `ow_combat::firing::status_chance`
    /// (`NATIVE_WEAPON_FIRING.md` section 4.2, UNVERIFIED in game).
    pub fn effective_chance(&self, level_scale: f64, radius_scale: f64) -> f64 {
        if !(self.base_chance.is_finite() && self.base_chance > 0.0) {
            return 0.0;
        }
        let l = if level_scale.is_finite() && level_scale >= 0.0 { level_scale } else { 1.0 };
        let r = if radius_scale.is_finite() && radius_scale >= 0.0 { radius_scale } else { 1.0 };
        ow_combat::firing::status_chance(self.base_chance * 100.0, 1.0, 1.0, 1.0, 1.0, l * r)
    }
}

/// Vladof / spin-barrel fire-rate ramp parameters (`NATIVE_WEAPON_FIRING.md` section 1.5; `WEAPON_PROJECTILES.md:71`,
/// UNVERIFIED in game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpinUpSpec {
    /// True when barrel has `bIsSpinningEnabled` and weapon type uses `BSM_SpinUpToFullFireRate`.
    pub spins_up_to_full_rate: bool,
    /// `StartingSpinUpFireIntervalMultiplier`: initial fire-interval multiplier at `spin_percent = 0.0` (`>= 1.0`).
    pub start_multiplier: f64,
    /// `BarrelSpinUpDuration` in seconds (`<= 0` snaps to `1.0`).
    pub spin_up_duration: f64,
    /// `BarrelSpinDownDuration` in seconds (`<= 0` snaps to `0.0`).
    pub spin_down_duration: f64,
}

impl Default for SpinUpSpec {
    fn default() -> Self {
        Self {
            spins_up_to_full_rate: false,
            start_multiplier: 1.0,
            spin_up_duration: 0.0,
            spin_down_duration: 0.0,
        }
    }
}

/// Tediore reload-throw projectile parameters (`WEAPON_PROJECTILES.md:61,73`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TedioreThrowSpec {
    pub enabled: bool,
    /// Launch speed, uu/s.
    pub speed: f64,
    /// Gravity multiplier times `1000.0 uu/s^2` (live pistol throw `0.85` -> `-850 uu/s^2`, `WEAPON_PROJECTILES.md:61`).
    pub gravity_scale: f64,
    /// Splash explosion radius, uu (confirmed live `120.0` on Tediore pistol, `WEAPON_PROJECTILES.md:73`).
    pub splash_radius: f64,
    /// Fraction of `card_damage * rounds_left` dealt on direct strike (`0.5`, confirmed live `WEAPON_PROJECTILES.md:73`).
    pub direct_fraction: f64,
    /// Fraction of `card_damage * rounds_left` dealt as splash (`0.5`, confirmed live `WEAPON_PROJECTILES.md:73`).
    pub splash_fraction: f64,
    /// `ProjectileDefinition.UpwardVelocityBonus` added to initial `vel[2]` on launch (cooked `Startup.upk`:
    /// Pistol `170`, SMG `180`, Shotgun `400`, Launcher `0`; UNVERIFIED in running game).
    pub upward_velocity_bonus: f64,
    /// `Behavior_Explode.bDisableRadiusDamageFalloff` on the thrown weapon explosion (cooked `Startup.upk`:
    /// SMG `true`, Pistol/Shotgun/Launcher `false`).
    pub full_damage: bool,
}

impl Default for TedioreThrowSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            speed: DEFAULT_TEDIORE_THROW_SPEED_UU_S,
            gravity_scale: DEFAULT_TEDIORE_GRAVITY_SCALE,
            splash_radius: DEFAULT_TEDIORE_SPLASH_RADIUS_UU,
            direct_fraction: 0.5,
            splash_fraction: 0.5,
            upward_velocity_bonus: 0.0,
            full_damage: false,
        }
    }
}

impl TedioreThrowSpec {
    /// Enabled Tediore reload-throw defaults matching `WEAPON_PROJECTILES.md:61,73`.
    pub fn default_enabled() -> Self {
        Self { enabled: true, ..Self::default() }
    }

    /// Returns a finite, bounds-clamped copy of this Tediore throw specification (`UNVERIFIED` host physics guard).
    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            speed: if self.speed.is_finite() && self.speed > 0.0 {
                self.speed.clamp(50.0, 250_000.0)
            } else {
                DEFAULT_TEDIORE_THROW_SPEED_UU_S
            },
            gravity_scale: if self.gravity_scale.is_finite() && self.gravity_scale >= 0.0 {
                self.gravity_scale.clamp(0.0, MAX_GRAVITY_SCALE)
            } else {
                DEFAULT_TEDIORE_GRAVITY_SCALE
            },
            splash_radius: if self.splash_radius.is_finite() && self.splash_radius > 0.0 {
                self.splash_radius.clamp(1.0, MAX_SPLASH_RADIUS_UU)
            } else {
                DEFAULT_TEDIORE_SPLASH_RADIUS_UU
            },
            direct_fraction: if self.direct_fraction.is_finite() {
                self.direct_fraction.clamp(0.0, 1.0)
            } else {
                0.5
            },
            splash_fraction: if self.splash_fraction.is_finite() {
                self.splash_fraction.clamp(0.0, 1.0)
            } else {
                0.5
            },
            upward_velocity_bonus: if self.upward_velocity_bonus.is_finite() {
                self.upward_velocity_bonus.clamp(-5_000.0, 5_000.0)
            } else {
                0.0
            },
            full_damage: self.full_damage,
        }
    }
}

/// Part- and manufacturer-driven firing quirks (host stand-ins for brand rules, UNVERIFIED except Tediore throw
/// damage split in `WEAPON_PROJECTILES.md:73`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ManufacturerQuirks {
    /// Dahl: burst count while aiming down sights (`0` = no ADS burst override; hip-fire stays full-auto `0`).
    pub dahl_ads_burst_count: i32,
    /// Hyperion: sustained fire narrows effective spread toward ~20% and recovers on release (host model, UNVERIFIED).
    pub hyperion_reverse_recoil: bool,
    /// Jakobs: semi-automatic trigger gating (fires once per trigger press, `AutomaticBurstCount = 1`).
    pub jakobs_semi_auto: bool,
    /// Tediore: reload throws the weapon as an explosive projectile when rounds remain in the magazine.
    pub tediore_reload_throw: TedioreThrowSpec,
}

impl ManufacturerQuirks {
    /// Infers default manufacturer quirks from a manufacturer name or UE3 object path (UNVERIFIED fallback when explicit
    /// cooked behavior subobjects are absent).
    pub fn for_manufacturer_name(name: &str) -> Self {
        let lower = name.trim().to_ascii_lowercase();
        let mut quirks = Self::default();
        if lower.contains("dahl") {
            quirks.dahl_ads_burst_count = DEFAULT_DAHL_ADS_BURST_COUNT;
        }
        if lower.contains("hyperion") {
            quirks.hyperion_reverse_recoil = true;
        }
        if lower.contains("jakobs") {
            quirks.jakobs_semi_auto = true;
        }
        if lower.contains("tediore") {
            quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();
        }
        quirks
    }
}

/// Pure-data, deterministic firing profile for any Borderlands 2 weapon, derived generically from its cooked parts.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponFiringProfile {
    pub fire_kind: WeaponFireKind,
    /// Bullet or rocket launch speed in uu/s (after `WeaponProjectileSpeedMultiplier`; `0.0` for hitscan).
    pub speed_uu_s: f64,
    /// `FiringModeDefinition.AirFriction`: velocity multiplier per frame is `1.0 - air_friction * dt` (negative values
    /// such as `-6.0` / `-10.0` accelerate Torgue gyrojets; confirmed live in `WEAPON_PROJECTILES.md:59`).
    pub air_friction: f64,
    /// Gravity multiplier (`0.0` for light bullets & `PHYS_Projectile` rockets per `WEAPON_PROJECTILES.md:61`;
    /// `> 0.0` for `PHYS_Falling` projectiles / thrown weapons).
    pub gravity_scale: f64,
    /// Constant world-space acceleration `[ax, ay, az]` in `uu/s^2` from `FiringModeDefinition.Acceleration`
    /// (e.g. Hail `[0, 0, -1300]`, Fibber `[0, 0, -800]`, Tinderbox `[0, 0, -200]`, Longbow `[0, 0, -180]`;
    /// UNVERIFIED in running game).
    pub acceleration_uu_s2: [f64; 3],
    /// `FiringModeDefinition.TraceExtent` half-extent in uu (`0.0` = line ray; `> 0.0` = wide box/cylinder sweep,
    /// `WEAPON_PROJECTILES.md:77`, UNVERIFIED).
    pub trace_extent_uu: f64,
    /// Maximum trace or flight range, uu (`WeaponTypeDefinition.Range`, fallback [`DEFAULT_MAX_RANGE_UU`]).
    pub max_range_uu: f64,
    /// Maximum projectile lifetime, seconds (`FiringModeDefinition.Lifetime` / `ProjectileDefinition.MaxLifespan`).
    pub max_lifetime_s: f64,
    /// `FiringPatternLines` and flags (`ow_combat::firing::Pattern`, `WEAPON_PROJECTILES.md:64`, UNVERIFIED).
    pub pattern: Pattern,
    /// Barrel spin-up fire-rate ramp (`WEAPON_PROJECTILES.md:71`, UNVERIFIED).
    pub spin_up: SpinUpSpec,
    /// Optional impact explosion (`Behavior_Explode` on rocket projectile or on light-bullet firing mode such as Torgue
    /// gyrojets and Maliwan elemental pistols; `WEAPON_PROJECTILES.md:66,67,78`).
    pub impact_splash: Option<SplashSpec>,
    /// Optional elemental status effect proc parameters (`WEAPON_PROJECTILES.md:68-70`).
    pub status: Option<StatusEffectSpec>,
    /// Maximum ricochet/bounce count (`NumRicochets + AdditionalRicochets` or `ProjectileBehavior_Bounce` count;
    /// UNVERIFIED host primitive).
    pub max_bounces: u8,
    /// Optional mid-flight split primitive `(delay_s, child_count, spread_deg)` (UNVERIFIED host primitive).
    pub split_after_s: Option<(f64, u8, f64)>,
    /// Manufacturer quirks (Dahl ADS burst, Hyperion reverse recoil, Jakobs semi-auto, Tediore reload throw).
    pub quirks: ManufacturerQuirks,
    /// Primary damage element of direct shots.
    pub element: DamageElement,
    /// `WeaponTypeDefinition.ReloadCompletePercent` (fraction of `ReloadTime` at which ammo refills; class default
    /// `0.75` from `Default__WeaponTypeDefinition`).
    pub reload_complete_percent: f64,
    /// `WeaponTypeDefinition.ZoomedRecoilAnimScale` (class default `0.1`, Maliwan pistol `0.9`, shotguns `0.2`).
    pub zoomed_recoil_anim_scale: f64,
    /// ADS fire-interval scale from `ZoomWeaponAttributeEffects` targeting `WeaponFireInterval` (`1.0` when absent).
    pub zoom_fire_interval_scale: f64,
    /// ADS spread scale from `ZoomWeaponAttributeEffects` targeting `WeaponSpread` (`1.0` when absent).
    pub zoom_spread_scale: f64,
}

/// Pure descriptor summarizing a Torgue gyrojet's accelerating flight and guaranteed explosive splash radius
/// (`UNVERIFIED` host descriptor; negative `air_friction` confirmed live in `WEAPON_PROJECTILES.md:59`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TorgueGyrojetDescriptor {
    pub initial_speed_uu_s: f64,
    pub air_friction: f64,
    pub splash_radius_uu: f64,
    pub splash_damage_scale: f64,
}

impl TorgueGyrojetDescriptor {
    /// True when `air_friction < 0.0`, meaning the gyrojet accelerates in flight.
    pub const fn is_accelerating(&self) -> bool {
        self.air_friction < 0.0
    }

    /// Approximate gyrojet speed after `elapsed_s` seconds using `v0 * exp(-air_friction * elapsed_s)`,
    /// strictly finite and clamped to `[0.0, 250_000.0]` (`UNVERIFIED` continuous-time approximation of per-frame
    /// `1.0 - air_friction * dt`).
    pub fn speed_after_s(&self, elapsed_s: f64) -> f64 {
        let v0 = if self.initial_speed_uu_s.is_finite() && self.initial_speed_uu_s > 0.0 {
            self.initial_speed_uu_s.clamp(0.0, 250_000.0)
        } else {
            return 0.0;
        };
        if !(elapsed_s.is_finite() && elapsed_s > 0.0) || !self.air_friction.is_finite() {
            return v0;
        }
        let f = self.air_friction.clamp(-MAX_AIR_FRICTION_ABS, MAX_AIR_FRICTION_ABS);
        let exponent = (-f * elapsed_s.min(MAX_PROJECTILE_LIFETIME_S)).clamp(-40.0, 40.0);
        let mult = ow_core::num::exp_f64(exponent);
        if mult.is_finite() && mult >= 0.0 {
            (v0 * mult).clamp(0.0, 250_000.0)
        } else {
            v0
        }
    }
}

impl WeaponFiringProfile {
    /// Clean instant-hit default profile used when optional cooked firing-mode data is absent (keeps legacy
    /// `WeaponStats::new(...)` callers 100% backwards-compatible).
    pub fn default_hitscan() -> Self {
        Self {
            fire_kind: WeaponFireKind::InstantHit,
            speed_uu_s: 0.0,
            air_friction: 0.0,
            gravity_scale: 0.0,
            acceleration_uu_s2: [0.0; 3],
            trace_extent_uu: 0.0,
            max_range_uu: DEFAULT_MAX_RANGE_UU,
            max_lifetime_s: DEFAULT_PROJECTILE_LIFETIME_S,
            pattern: Pattern::default(),
            spin_up: SpinUpSpec::default(),
            impact_splash: None,
            status: None,
            max_bounces: 0,
            split_after_s: None,
            quirks: ManufacturerQuirks::default(),
            element: DamageElement::Normal,
            reload_complete_percent: 0.75,
            zoomed_recoil_anim_scale: 0.1,
            zoom_fire_interval_scale: 1.0,
            zoom_spread_scale: 1.0,
        }
    }

    /// Clean-room Torgue accelerating gyrojet profile (`LightBullet` with negative `air_friction`, zero gravity,
    /// `DamageElement::Explosive`, and explosive splash radius; `UNVERIFIED` host preset).
    pub fn torgue_gyrojet(
        speed_uu_s: f64,
        air_friction: f64,
        splash_radius_uu: f64,
        splash_damage_scale: f64,
    ) -> Self {
        let speed = if speed_uu_s.is_finite() && speed_uu_s > 0.0 {
            speed_uu_s.clamp(100.0, 250_000.0)
        } else {
            1_000.0
        };
        let friction = if air_friction.is_finite() {
            air_friction.clamp(-MAX_AIR_FRICTION_ABS, -0.5)
        } else {
            -10.0
        };
        let radius = if splash_radius_uu.is_finite() && splash_radius_uu > 0.0 {
            splash_radius_uu.clamp(1.0, MAX_SPLASH_RADIUS_UU)
        } else {
            100.0
        };
        let scale = if splash_damage_scale.is_finite() && splash_damage_scale >= 0.0 {
            splash_damage_scale.clamp(0.0, 10.0)
        } else {
            1.0
        };
        Self {
            fire_kind: WeaponFireKind::LightBullet,
            speed_uu_s: speed,
            air_friction: friction,
            gravity_scale: 0.0,
            element: DamageElement::Explosive,
            impact_splash: Some(SplashSpec {
                radius,
                damage_scale: scale,
                full_damage: false,
                falloff: Falloff {
                    max_damage_radius: 0.3,
                    min_damage_radius: 0.9,
                    min_damage_percent: 0.6,
                },
                momentum: 10_000.0,
                element: DamageElement::Explosive,
            }),
            ..Self::default_hitscan()
        }
    }

    /// Clean-room Maliwan elemental splash projectile profile (`LightBullet` carrying `element`, full-damage
    /// elemental impact splash, and optional elemental status spec; `UNVERIFIED` host preset).
    pub fn maliwan_elemental_splash(
        element: DamageElement,
        speed_uu_s: f64,
        splash_radius_uu: f64,
        splash_damage_scale: f64,
        status: Option<StatusEffectSpec>,
    ) -> Self {
        let elem = if element.has_status_effect() {
            element
        } else {
            DamageElement::Fire
        };
        let speed = if speed_uu_s.is_finite() && speed_uu_s > 0.0 {
            speed_uu_s.clamp(100.0, 250_000.0)
        } else {
            DEFAULT_LIGHT_BULLET_SPEED_UU_S
        };
        let radius = if splash_radius_uu.is_finite() && splash_radius_uu > 0.0 {
            splash_radius_uu.clamp(1.0, MAX_SPLASH_RADIUS_UU)
        } else {
            106.0
        };
        let scale = if splash_damage_scale.is_finite() && splash_damage_scale >= 0.0 {
            splash_damage_scale.clamp(0.0, 10.0)
        } else {
            0.80
        };
        Self {
            fire_kind: WeaponFireKind::LightBullet,
            speed_uu_s: speed,
            air_friction: 0.0,
            gravity_scale: 0.0,
            element: elem,
            impact_splash: Some(SplashSpec {
                radius,
                damage_scale: scale,
                full_damage: true,
                falloff: Falloff::default(),
                momentum: 0.0,
                element: elem,
            }),
            status,
            zoomed_recoil_anim_scale: 0.9,
            ..Self::default_hitscan()
        }
    }

    /// Returns a guaranteed explosive splash radius in uu when `impact_splash` is configured and finite `> 0.0`
    /// (`UNVERIFIED` host descriptor).
    pub fn explosive_splash_radius_uu(&self) -> Option<f64> {
        let splash = self.impact_splash.and_then(SplashSpec::sanitized)?;
        if splash.element == DamageElement::Explosive {
            Some(splash.radius)
        } else {
            None
        }
    }

    /// Returns a [`TorgueGyrojetDescriptor`] when this profile represents an accelerating explosive projectile
    /// (`air_friction < 0.0` and an explosive `impact_splash`; `UNVERIFIED` host descriptor).
    pub fn torgue_gyrojet_descriptor(&self) -> Option<TorgueGyrojetDescriptor> {
        let splash = self.impact_splash.and_then(SplashSpec::sanitized)?;
        if !(self.air_friction.is_finite() && self.air_friction < 0.0) {
            return None;
        }
        if splash.element != DamageElement::Explosive {
            return None;
        }
        let speed = if self.speed_uu_s.is_finite() && self.speed_uu_s > 0.0 {
            self.speed_uu_s.clamp(0.0, 250_000.0)
        } else {
            return None;
        };
        Some(TorgueGyrojetDescriptor {
            initial_speed_uu_s: speed,
            air_friction: self.air_friction.clamp(-MAX_AIR_FRICTION_ABS, -1e-6),
            splash_radius_uu: splash.radius,
            splash_damage_scale: splash.damage_scale,
        })
    }

    /// Approximate projectile speed after `elapsed_s` seconds accounting for `air_friction`, strictly finite and
    /// clamped to `[0.0, 250_000.0]` (`UNVERIFIED` continuous-time approximation).
    pub fn gyrojet_speed_after_s(&self, elapsed_s: f64) -> f64 {
        let desc = TorgueGyrojetDescriptor {
            initial_speed_uu_s: self.speed_uu_s,
            air_friction: self.air_friction,
            splash_radius_uu: 0.0,
            splash_damage_scale: 0.0,
        };
        desc.speed_after_s(elapsed_s)
    }

    /// Returns a finite, strictly bounds-clamped copy of this firing profile (`UNVERIFIED` host physics guard).
    pub fn sanitized(&self) -> Self {
        let mut out = self.clone();
        out.speed_uu_s = match out.fire_kind {
            WeaponFireKind::InstantHit | WeaponFireKind::Beam => {
                if out.speed_uu_s.is_finite() && out.speed_uu_s >= 0.0 {
                    out.speed_uu_s.min(250_000.0)
                } else {
                    0.0
                }
            }
            WeaponFireKind::LightBullet => {
                if out.speed_uu_s.is_finite() && out.speed_uu_s > 0.0 {
                    out.speed_uu_s.min(250_000.0)
                } else {
                    DEFAULT_LIGHT_BULLET_SPEED_UU_S
                }
            }
            WeaponFireKind::RocketProjectile => {
                if out.speed_uu_s.is_finite() && out.speed_uu_s > 0.0 {
                    out.speed_uu_s.min(250_000.0)
                } else {
                    DEFAULT_ROCKET_SPEED_UU_S
                }
            }
        };
        out.air_friction = if out.air_friction.is_finite() {
            out.air_friction.clamp(-MAX_AIR_FRICTION_ABS, MAX_AIR_FRICTION_ABS)
        } else {
            0.0
        };
        out.gravity_scale = if out.gravity_scale.is_finite() && out.gravity_scale >= 0.0 {
            out.gravity_scale.clamp(0.0, MAX_GRAVITY_SCALE)
        } else {
            0.0
        };
        for a in &mut out.acceleration_uu_s2 {
            if !a.is_finite() {
                *a = 0.0;
            } else {
                *a = a.clamp(-50_000.0, 50_000.0);
            }
        }
        out.trace_extent_uu = if out.trace_extent_uu.is_finite() && out.trace_extent_uu >= 0.0 {
            out.trace_extent_uu.clamp(0.0, 250.0)
        } else {
            0.0
        };
        out.max_range_uu = if out.max_range_uu.is_finite() && out.max_range_uu > 0.0 {
            out.max_range_uu.clamp(1.0, MAX_PROJECTILE_RANGE_UU)
        } else {
            DEFAULT_MAX_RANGE_UU
        };
        out.max_lifetime_s = if out.max_lifetime_s.is_finite() && out.max_lifetime_s > 0.0 {
            out.max_lifetime_s.clamp(MIN_PROJECTILE_LIFETIME_S, MAX_PROJECTILE_LIFETIME_S)
        } else {
            DEFAULT_PROJECTILE_LIFETIME_S
        };
        out.impact_splash = out.impact_splash.and_then(SplashSpec::sanitized);
        out.status = out.status.and_then(|mut st| {
            if !st.element.has_status_effect() || !st.duration_s.is_finite() || st.duration_s <= 0.0 {
                return None;
            }
            st.duration_s = st.duration_s.clamp(0.05, 60.0);
            st.dps = if st.dps.is_finite() && st.dps >= 0.0 { st.dps } else { 0.0 };
            st.base_chance = if st.base_chance.is_finite() {
                st.base_chance.clamp(0.0, 1.0)
            } else {
                0.0
            };
            Some(st)
        });
        out.split_after_s = out.split_after_s.and_then(|(delay, count, spread)| {
            if delay.is_finite() && delay >= 0.0 && count > 0 && spread.is_finite() && spread >= 0.0 {
                Some((delay.clamp(0.0, out.max_lifetime_s), count.min(32), spread.clamp(0.0, 180.0)))
            } else {
                None
            }
        });
        out.spin_up = SpinUpSpec {
            spins_up_to_full_rate: out.spin_up.spins_up_to_full_rate,
            start_multiplier: if out.spin_up.start_multiplier.is_finite() && out.spin_up.start_multiplier >= 1.0 {
                out.spin_up.start_multiplier.clamp(1.0, 20.0)
            } else {
                1.0
            },
            spin_up_duration: if out.spin_up.spin_up_duration.is_finite() && out.spin_up.spin_up_duration >= 0.0 {
                out.spin_up.spin_up_duration.clamp(0.0, 60.0)
            } else {
                0.0
            },
            spin_down_duration: if out.spin_up.spin_down_duration.is_finite() && out.spin_up.spin_down_duration >= 0.0 {
                out.spin_up.spin_down_duration.clamp(0.0, 60.0)
            } else {
                0.0
            },
        };
        out.quirks.dahl_ads_burst_count = out.quirks.dahl_ads_burst_count.max(0);
        out.quirks.tediore_reload_throw = out.quirks.tediore_reload_throw.sanitized();
        out.reload_complete_percent = if out.reload_complete_percent.is_finite()
            && out.reload_complete_percent > 0.0
            && out.reload_complete_percent <= 1.0
        {
            out.reload_complete_percent
        } else {
            0.75
        };
        out.zoomed_recoil_anim_scale = if out.zoomed_recoil_anim_scale.is_finite() {
            out.zoomed_recoil_anim_scale.clamp(0.0, 2.0)
        } else {
            0.1
        };
        out.zoom_fire_interval_scale =
            if out.zoom_fire_interval_scale.is_finite() && out.zoom_fire_interval_scale > 0.0 {
                out.zoom_fire_interval_scale.clamp(0.05, 4.0)
            } else {
                1.0
            };
        out.zoom_spread_scale = if out.zoom_spread_scale.is_finite() && out.zoom_spread_scale > 0.0 {
            out.zoom_spread_scale.clamp(0.05, 4.0)
        } else {
            1.0
        };
        out
    }
}

impl Default for WeaponFiringProfile {
    fn default() -> Self {
        Self::default_hitscan()
    }
}

/// Part paths and pre-evaluated card scalars fed into [`extract_firing_profile_from_package_objects`] or
/// [`extract_firing_profile_from_defs`].
#[derive(Debug, Clone, Default)]
pub struct WeaponPackageQuery<'a> {
    /// `WeaponTypeDefinition` object path (e.g. `GD_Weap_Pistol.A_Weapons.WeaponType_Torgue_Pistol`).
    pub weapon_type: &'a str,
    /// Optional barrel part path (checked first for `CustomFiringModeDefinition` and spin-up fields).
    pub barrel_part: Option<&'a str>,
    /// Optional elemental part path (checked second for `CustomFiringModeDefinition`, `NATIVE_WEAPON_FIRING.md:53`).
    pub elemental_part: Option<&'a str>,
    /// Optional manufacturer name or object path (fallback for manufacturer quirks).
    pub manufacturer: Option<&'a str>,
    /// Optional evaluated card element hint (used to select `ExplosionOverrideDefinition` entry).
    pub element_hint: Option<DamageElement>,
    /// Evaluated `WeaponProjectileSpeedMultiplier` (default `1.0` if `<= 0` or non-finite).
    pub speed_multiplier: f64,
    /// Evaluated weapon card damage per pellet (used when an explosion's `DamageFormula` has a constant damage).
    pub card_damage: f64,
    /// Evaluated status effect DPS (from card stats; `0.0` when absent).
    pub status_dps: f64,
    /// Evaluated status effect duration in seconds (`0.0` when absent).
    pub status_duration_s: f64,
    /// Evaluated status effect base chance in `0.0..=1.0` (`0.0` when absent).
    pub status_chance: f64,
    /// Evaluated `WeaponAdditionalRicochets` (`0` when absent).
    pub additional_ricochets: i32,
    /// Optional additional equipped part paths (`Body`, `Grip`, `Stock`/`Exhaust`, `Sight`, `Accessory1`,
    /// `Accessory2`, `Prefix`, `Title`) evaluated alongside `barrel_part` and `elemental_part` for cooked
    /// `WeaponAttributeEffects`, `AttributeSlotUpgrades` (`WeaponRocketSpeed`), `ZoomWeaponAttributeEffects`
    /// (Dahl ADS burst), and `bIsSpinningEnabled`.
    pub extra_parts: Vec<&'a str>,
    /// Optional explicit `WeaponRocketSpeed` `GradeIncrease` override for Rocket Launchers (`None` = use upgrades
    /// from equipped parts only; e.g. `Some(4)` yields `grade = 5`, `MT_Scale +1.6` -> `2.6x` rocket speed).
    pub rocket_speed_grade_override: Option<i32>,
}

impl<'a> WeaponPackageQuery<'a> {
    pub fn new(weapon_type: &'a str) -> Self {
        Self {
            weapon_type,
            speed_multiplier: 1.0,
            ..Self::default()
        }
    }

    fn effective_speed_multiplier(&self) -> f64 {
        if self.speed_multiplier.is_finite() && self.speed_multiplier > 0.0 {
            self.speed_multiplier
        } else {
            1.0
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Package-level extraction (`ow_package::props`)
// ---------------------------------------------------------------------------------------------------------------

fn firing_typer() -> &'static SchemaTyper {
    static TYPER: OnceLock<SchemaTyper> = OnceLock::new();
    TYPER.get_or_init(|| {
        let mut typer = SchemaTyper::new_empty();
        let _ = typer.add_text(FIRING_ARRAY_SCHEMA);
        typer
    })
}

fn fnv1a_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3_u64);
    }
    hash
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    fnv1a_update(0xcbf2_9ce4_8422_2325_u64, bytes)
}

fn system_time_to_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => i128::try_from(dur.as_nanos()).unwrap_or(i128::MAX),
        Err(err) => {
            let neg = i128::try_from(err.duration().as_nanos()).unwrap_or(i128::MAX);
            -neg
        }
    }
}

fn normalize_package_path(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut parts: Vec<Component<'_>> = Vec::new();
    let mut has_root = false;
    for comp in abs.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                if matches!(comp, Component::RootDir) {
                    has_root = true;
                }
                parts.push(comp);
            }
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(Component::Normal(_)) => {
                    parts.pop();
                }
                _ if has_root => {}
                _ => parts.push(Component::ParentDir),
            },
            Component::Normal(_) => parts.push(comp),
        }
    }
    let mut out = PathBuf::new();
    for part in parts {
        out.push(part.as_os_str());
    }
    if out.as_os_str().is_empty() {
        abs
    } else {
        out
    }
}

fn cache_path_key(path: &Path) -> String {
    let norm = normalize_package_path(path);
    let text = norm.to_string_lossy();
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.into_owned()
    }
}

fn cmp_ascii_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

fn starts_with_ascii_case_insensitive(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn is_default_archetype_path(path: &str) -> bool {
    let short = path.rsplit('.').next().unwrap_or(path);
    starts_with_ascii_case_insensitive(short, "Default__")
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct FileCacheKey {
    normalized_path: String,
    file_len: u64,
    modified_nanos: i128,
    small_file_hash: u64,
}

impl FileCacheKey {
    fn for_path(path: &Path) -> Option<Self> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let file_len = meta.len();
        let modified_nanos = system_time_to_nanos(meta.modified().ok()?);
        let small_file_hash = if file_len <= SMALL_FILE_FINGERPRINT_LIMIT {
            let raw = std::fs::read(path).ok()?;
            if raw.len() as u64 != file_len {
                return None;
            }
            fnv1a_64(&raw)
        } else {
            0
        };
        Some(Self {
            normalized_path: cache_path_key(path),
            file_len,
            modified_nanos,
            small_file_hash,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CatalogFileKey {
    primary: FileCacheKey,
    defaults: Option<FileCacheKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PackageIndexKey {
    source_key: String,
    pkg_name: String,
    decoded_len: u64,
    export_count: u64,
    import_count: u64,
    name_count: u64,
    content_hash: u64,
    disk_len: u64,
    disk_mtime_nanos: i128,
}

impl PackageIndexKey {
    fn for_package(pkg: &Package) -> Self {
        let decoded_len = pkg.data.len() as u64;
        let source_key = if pkg.source.as_os_str().is_empty() {
            String::new()
        } else {
            cache_path_key(&pkg.source)
        };
        if decoded_len <= SMALL_FILE_FINGERPRINT_LIMIT {
            // Small / synthetic packages are already resident in memory: hash the full decoded byte buffer
            // directly so rapid same-size rewrites or distinct in-memory fixtures never collide.
            let mut hash = fnv1a_64(&pkg.data);
            hash = fnv1a_update(hash, &pkg.version.to_le_bytes());
            hash = fnv1a_update(hash, &pkg.licensee.to_le_bytes());
            Self {
                source_key,
                pkg_name: pkg.name.clone(),
                decoded_len,
                export_count: pkg.exports.len() as u64,
                import_count: pkg.imports.len() as u64,
                name_count: pkg.names.len() as u64,
                content_hash: hash,
                disk_len: 0,
                disk_mtime_nanos: 0,
            }
        } else {
            // Large cooked packages (e.g. Startup.upk): combine metadata with a bounded sampled fingerprint
            // (head, middle, tail + boundary export descriptors) so key lookup stays O(1).
            const SAMPLE_BYTES: usize = 4096;
            let len = pkg.data.len();
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            hash = fnv1a_update(hash, &pkg.version.to_le_bytes());
            hash = fnv1a_update(hash, &pkg.licensee.to_le_bytes());
            hash = fnv1a_update(hash, &pkg.data[..len.min(SAMPLE_BYTES)]);
            if len > SAMPLE_BYTES {
                let mid = (len / 2).saturating_sub(SAMPLE_BYTES / 2);
                let mid_end = (mid + SAMPLE_BYTES).min(len);
                hash = fnv1a_update(hash, &pkg.data[mid..mid_end]);
                let tail_start = len.saturating_sub(SAMPLE_BYTES);
                hash = fnv1a_update(hash, &pkg.data[tail_start..]);
            }
            for ex in pkg.exports.iter().take(8).chain(pkg.exports.iter().rev().take(8)) {
                hash = fnv1a_update(hash, &ex.class.to_le_bytes());
                hash = fnv1a_update(hash, &ex.outer.to_le_bytes());
                hash = fnv1a_update(hash, &ex.offset.to_le_bytes());
                hash = fnv1a_update(hash, &ex.size.to_le_bytes());
                hash = fnv1a_update(hash, ex.name.as_bytes());
            }
            let (disk_len, disk_mtime_nanos) = if !pkg.source.as_os_str().is_empty()
                && let Ok(meta) = std::fs::metadata(&pkg.source)
                && meta.is_file()
                && let Ok(mtime) = meta.modified()
            {
                (meta.len(), system_time_to_nanos(mtime))
            } else {
                (0, 0)
            };
            Self {
                source_key,
                pkg_name: pkg.name.clone(),
                decoded_len,
                export_count: pkg.exports.len() as u64,
                import_count: pkg.imports.len() as u64,
                name_count: pkg.names.len() as u64,
                content_hash: hash,
                disk_len,
                disk_mtime_nanos,
            }
        }
    }
}

struct CachedEntry<T> {
    value: Arc<T>,
    last_used: AtomicU64,
}

static CACHE_STAMP: AtomicU64 = AtomicU64::new(1);

fn next_cache_stamp() -> u64 {
    CACHE_STAMP.fetch_add(1, Ordering::Relaxed)
}

static PACKAGE_INDEX_CACHE: OnceLock<RwLock<BTreeMap<PackageIndexKey, CachedEntry<WeaponPackageIndex>>>> =
    OnceLock::new();
static FIRING_CATALOG_CACHE: OnceLock<RwLock<BTreeMap<CatalogFileKey, CachedEntry<WeaponFiringCatalog>>>> =
    OnceLock::new();

#[cfg(test)]
static TEST_INDEX_BUILD_COUNT: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static TEST_CATALOG_PARSE_COUNT: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static TEST_PROP_DECODE_COUNT: AtomicUsize = AtomicUsize::new(0);

fn package_index_cache() -> &'static RwLock<BTreeMap<PackageIndexKey, CachedEntry<WeaponPackageIndex>>> {
    PACKAGE_INDEX_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn firing_catalog_cache() -> &'static RwLock<BTreeMap<CatalogFileKey, CachedEntry<WeaponFiringCatalog>>> {
    FIRING_CATALOG_CACHE.get_or_init(|| RwLock::new(BTreeMap::new()))
}

fn evict_lru_if_full<K: Ord + Clone, V>(map: &mut BTreeMap<K, CachedEntry<V>>, max_entries: usize) {
    while map.len() >= max_entries && !map.is_empty() {
        let oldest_key = map
            .iter()
            .min_by_key(|(_, entry)| entry.last_used.load(Ordering::Relaxed))
            .map(|(k, _)| k.clone());
        match oldest_key {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

/// Clears all process-wide weapon firing extraction caches (both the per-package export/property index
/// cache and the extracted [`WeaponFiringCatalog`] cache).
///
/// Existing `Arc<WeaponPackageIndex>` and `Arc<WeaponFiringCatalog>` handles already handed to callers remain
/// valid.
pub fn clear_weapon_firing_cache() {
    if let Some(cache) = PACKAGE_INDEX_CACHE.get() {
        cache.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
    if let Some(cache) = FIRING_CATALOG_CACHE.get() {
        cache.write().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

struct IndexedExport {
    path: String,
    path_ok: bool,
    outer: i32,
    class_idx: i32,
}

/// Single-pass per-package export lookup index replacing repeated O(N) export scans with O(log N) `BTreeMap`
/// path, class, and outer lookups plus a thread-safe per-export decoded property cache.
pub struct WeaponPackageIndex {
    pkg_prefix_lower: String,
    first_path_err_idx: Option<i32>,
    exports: Vec<IndexedExport>,
    by_path_lower: BTreeMap<String, i32>,
    by_class_lower: BTreeMap<String, Vec<i32>>,
    by_class_by_path: BTreeMap<String, Vec<i32>>,
    by_outer: BTreeMap<i32, Vec<i32>>,
    decoded_props: RwLock<BTreeMap<i32, Option<Arc<Vec<PropEntry>>>>>,
    #[cfg(test)]
    prop_decode_count: AtomicUsize,
}

impl std::fmt::Debug for WeaponPackageIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let decoded_count = self
            .decoded_props
            .read()
            .map(|g| g.len())
            .unwrap_or(0);
        f.debug_struct("WeaponPackageIndex")
            .field("exports", &self.exports.len())
            .field("unique_paths", &self.by_path_lower.len())
            .field("classes", &self.by_class_lower.len())
            .field("decoded_props", &decoded_count)
            .finish()
    }
}

impl WeaponPackageIndex {
    /// Builds a single-pass export index over all exports in `pkg`.
    pub fn build(pkg: &Package) -> Self {
        #[cfg(test)]
        TEST_INDEX_BUILD_COUNT.fetch_add(1, Ordering::Relaxed);

        let n = pkg.exports.len();
        let mut exports: Vec<IndexedExport> = Vec::with_capacity(n);
        // Tracks per-export whether its path was composed strictly from ancestors < idx (guaranteeing
        // acyclicity without allocating `seen`/`parts` Vecs) together with its outer-chain depth.
        let mut strict_depth: Vec<u16> = Vec::with_capacity(n);
        let mut by_path_lower: BTreeMap<String, i32> = BTreeMap::new();
        let mut by_outer: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        let mut class_idx_to_bucket: BTreeMap<i32, usize> = BTreeMap::new();
        let mut class_buckets: Vec<(String, Vec<i32>)> = Vec::new();
        let mut first_path_err_idx: Option<i32> = None;

        for idx in 1..=n {
            let Ok(export_i32) = i32::try_from(idx) else {
                break;
            };
            let entry = &pkg.exports[idx - 1];
            let outer = entry.outer;
            let class_idx = entry.class;

            let (path, path_ok, depth_tag): (String, bool, u16) = if outer == 0 {
                (entry.name.clone(), true, 1)
            } else if outer > 0 && outer < export_i32 {
                let parent_pos = (outer - 1) as usize;
                let parent_depth = strict_depth[parent_pos];
                if parent_depth > 0 && usize::from(parent_depth) < MAX_OUTER_DEPTH {
                    let parent_path = &exports[parent_pos].path;
                    let mut p = String::with_capacity(
                        parent_path.len() + usize::from(!parent_path.is_empty()) + entry.name.len(),
                    );
                    p.push_str(parent_path);
                    if !p.is_empty() {
                        p.push('.');
                    }
                    p.push_str(&entry.name);
                    (p, true, parent_depth + 1)
                } else {
                    match pkg.path_of(export_i32) {
                        Ok(p) => (p, true, 0),
                        Err(_) => (String::new(), false, 0),
                    }
                }
            } else {
                match pkg.path_of(export_i32) {
                    Ok(p) => (p, true, 0),
                    Err(_) => (String::new(), false, 0),
                }
            };

            if !path_ok && first_path_err_idx.is_none() {
                first_path_err_idx = Some(export_i32);
            }
            if path_ok {
                by_path_lower.entry(path.to_ascii_lowercase()).or_insert(export_i32);
            }

            let bucket_idx = match class_idx_to_bucket.get(&class_idx) {
                Some(&bi) => bi,
                None => {
                    let cls_lower = if class_idx == 0 {
                        String::new()
                    } else {
                        pkg.object(class_idx)
                            .map(|c| c.name.to_ascii_lowercase())
                            .unwrap_or_default()
                    };
                    let bi = class_buckets.len();
                    class_buckets.push((cls_lower, Vec::new()));
                    class_idx_to_bucket.insert(class_idx, bi);
                    bi
                }
            };
            class_buckets[bucket_idx].1.push(export_i32);

            by_outer.entry(outer).or_default().push(export_i32);
            exports.push(IndexedExport {
                path,
                path_ok,
                outer,
                class_idx,
            });
            strict_depth.push(depth_tag);
        }

        let mut by_class_lower: BTreeMap<String, Vec<i32>> = BTreeMap::new();
        for (cls_lower, indices) in class_buckets {
            match by_class_lower.get_mut(&cls_lower) {
                Some(existing) => {
                    existing.extend(indices);
                    existing.sort_unstable();
                }
                None => {
                    by_class_lower.insert(cls_lower, indices);
                }
            }
        }

        let mut by_class_by_path: BTreeMap<String, Vec<i32>> = BTreeMap::new();
        for (cls_lower, indices) in &by_class_lower {
            let mut sorted: Vec<i32> = indices
                .iter()
                .copied()
                .filter(|&export_idx| exports[(export_idx - 1) as usize].path_ok)
                .collect();
            sorted.sort_unstable_by(|&a, &b| {
                let pa = exports[(a - 1) as usize].path.as_str();
                let pb = exports[(b - 1) as usize].path.as_str();
                cmp_ascii_case_insensitive(pa, pb)
                    .then_with(|| pa.cmp(pb))
                    .then_with(|| a.cmp(&b))
            });
            by_class_by_path.insert(cls_lower.clone(), sorted);
        }

        Self {
            pkg_prefix_lower: format!("{}.", pkg.name.to_ascii_lowercase()),
            first_path_err_idx,
            exports,
            by_path_lower,
            by_class_lower,
            by_class_by_path,
            by_outer,
            decoded_props: RwLock::new(BTreeMap::new()),
            #[cfg(test)]
            prop_decode_count: AtomicUsize::new(0),
        }
    }

    /// Returns a process-wide cached [`WeaponPackageIndex`] for `pkg`, building it once on cache miss.
    pub fn cached_for_package(pkg: &Package) -> Arc<Self> {
        let key = PackageIndexKey::for_package(pkg);
        let cache = package_index_cache();
        {
            let guard = cache.read().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.get(&key) {
                entry.last_used.store(next_cache_stamp(), Ordering::Relaxed);
                return Arc::clone(&entry.value);
            }
        }

        let built = Arc::new(Self::build(pkg));
        let mut guard = cache.write().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(&key) {
            existing.last_used.store(next_cache_stamp(), Ordering::Relaxed);
            return Arc::clone(&existing.value);
        }
        evict_lru_if_full(&mut guard, MAX_CACHED_PACKAGE_INDICES);
        guard.insert(
            key,
            CachedEntry {
                value: Arc::clone(&built),
                last_used: AtomicU64::new(next_cache_stamp()),
            },
        );
        built
    }

    /// Total number of indexed exports.
    pub fn export_count(&self) -> usize {
        self.exports.len()
    }

    /// O(log N) ASCII-case-insensitive export lookup matching `Package::find_export` (checking exact full path
    /// first, then falling back to stripping a leading `<pkg.name>.` prefix).
    pub fn find_export(&self, object_path: &str) -> Option<i32> {
        if object_path.is_empty() {
            return None;
        }
        let lower = object_path.to_ascii_lowercase();
        if let Some(&idx) = self.by_path_lower.get(&lower) {
            return Some(idx);
        }
        if let Some(stripped) = lower.strip_prefix(&self.pkg_prefix_lower)
            && let Some(&idx) = self.by_path_lower.get(stripped)
            && self.first_path_err_idx.is_none_or(|err_idx| idx < err_idx)
        {
            return Some(idx);
        }
        None
    }

    /// Returns the precomputed full object path for 1-based `export_idx`, or `None` if out of range or invalid.
    pub fn export_path(&self, export_idx: i32) -> Option<&str> {
        let pos = usize::try_from(export_idx.checked_sub(1)?).ok()?;
        let rec = self.exports.get(pos)?;
        rec.path_ok.then_some(rec.path.as_str())
    }

    /// Returns the `outer` reference for 1-based `export_idx`, or `None` if out of range.
    pub fn export_outer(&self, export_idx: i32) -> Option<i32> {
        let pos = usize::try_from(export_idx.checked_sub(1)?).ok()?;
        self.exports.get(pos).map(|rec| rec.outer)
    }

    /// Returns all 1-based export indices whose short class name matches `class_name` (ASCII case-insensitive),
    /// in deterministic ascending export order.
    pub fn exports_of_class(&self, class_name: &str) -> &[i32] {
        let key = class_name.to_ascii_lowercase();
        self.by_class_lower.get(&key).map_or(&[], Vec::as_slice)
    }

    /// Returns all direct child 1-based export indices whose `outer == outer_ref`, in ascending export order.
    pub fn child_exports_of_outer(&self, outer_ref: i32) -> &[i32] {
        self.by_outer.get(&outer_ref).map_or(&[], Vec::as_slice)
    }

    /// O(log N + M) lookup of all nested exports whose full path starts with `<owner_path>.` (ASCII
    /// case-insensitive) and whose short class name matches `class_name`, sorted lexicographically.
    pub fn find_child_exports_by_class(&self, owner_path: &str, class_name: &str) -> Vec<String> {
        if owner_path.is_empty() {
            return Vec::new();
        }
        let class_lower = class_name.to_ascii_lowercase();
        let Some(sorted) = self.by_class_by_path.get(&class_lower) else {
            return Vec::new();
        };
        let prefix = format!("{}.", owner_path.to_ascii_lowercase());
        let start = sorted.partition_point(|&idx| {
            let p = self.exports[(idx - 1) as usize].path.as_str();
            cmp_ascii_case_insensitive(p, &prefix).is_lt()
        });
        let mut found = Vec::new();
        for &idx in &sorted[start..] {
            let p = self.exports[(idx - 1) as usize].path.as_str();
            if starts_with_ascii_case_insensitive(p, &prefix) {
                found.push(p.to_string());
            } else {
                break;
            }
        }
        found.sort();
        found
    }

    /// Counts nested exports under `<owner_path>.` matching `class_name` without allocating path `String`s.
    fn count_child_exports_by_class(&self, owner_path: &str, class_name: &str) -> usize {
        if owner_path.is_empty() {
            return 0;
        }
        let class_lower = class_name.to_ascii_lowercase();
        let Some(sorted) = self.by_class_by_path.get(&class_lower) else {
            return 0;
        };
        let prefix = format!("{}.", owner_path.to_ascii_lowercase());
        let start = sorted.partition_point(|&idx| {
            let p = self.exports[(idx - 1) as usize].path.as_str();
            cmp_ascii_case_insensitive(p, &prefix).is_lt()
        });
        let mut count = 0usize;
        for &idx in &sorted[start..] {
            let p = self.exports[(idx - 1) as usize].path.as_str();
            if starts_with_ascii_case_insensitive(p, &prefix) {
                count += 1;
            } else {
                break;
            }
        }
        count
    }

    fn class_short_name<'a>(&self, pkg: &'a Package, export_idx: i32) -> &'a str {
        let Some(pos) = export_idx.checked_sub(1).and_then(|v| usize::try_from(v).ok()) else {
            return "";
        };
        let Some(rec) = self.exports.get(pos) else {
            return "";
        };
        if rec.class_idx == 0 {
            return "";
        }
        pkg.object(rec.class_idx).map(|c| c.name.as_str()).unwrap_or("")
    }

    fn object_path_cow<'a>(&'a self, pkg: &Package, reference: i32) -> Option<Cow<'a, str>> {
        if reference == 0 {
            return None;
        }
        if reference > 0 {
            let p = self.export_path(reference)?;
            return (!p.is_empty()).then_some(Cow::Borrowed(p));
        }
        pkg.path_of(reference)
            .ok()
            .filter(|s| !s.is_empty())
            .map(Cow::Owned)
    }

    fn read_export_entries_cached(
        &self,
        pkg: &Package,
        export_idx: i32,
        typer: &SchemaTyper,
    ) -> Option<Arc<Vec<PropEntry>>> {
        {
            let guard = self.decoded_props.read().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.get(&export_idx) {
                return cached.clone();
            }
        }
        #[cfg(test)]
        self.prop_decode_count.fetch_add(1, Ordering::Relaxed);
        let decoded = read_export_entries(pkg, export_idx, typer).map(Arc::new);
        let mut guard = self.decoded_props.write().unwrap_or_else(|e| e.into_inner());
        guard
            .entry(export_idx)
            .or_insert_with(|| decoded.clone())
            .clone()
    }

    /// Extracts a [`WeaponFiringProfile`] using this prebuilt index and its cached decoded property tables.
    pub fn extract_firing_profile(
        &self,
        pkg: &Package,
        defaults_pkg: Option<&Package>,
        defaults_index: Option<&WeaponPackageIndex>,
        query: &WeaponPackageQuery<'_>,
    ) -> WeaponFiringProfile {
        let owned_defaults_index: Option<Arc<WeaponPackageIndex>> = match (defaults_pkg, defaults_index) {
            (Some(dp), None) if !std::ptr::eq(pkg, dp) => Some(WeaponPackageIndex::cached_for_package(dp)),
            _ => None,
        };
        let resolved_defaults_index = match (defaults_pkg, defaults_index) {
            (Some(_), Some(di)) => Some(di),
            (Some(dp), None) if std::ptr::eq(pkg, dp) => Some(self),
            (Some(_), None) => owned_defaults_index.as_deref(),
            (None, _) => None,
        };
        extract_firing_profile_indexed(
            pkg,
            self,
            defaults_pkg,
            resolved_defaults_index,
            query,
            firing_typer(),
        )
    }
}

/// One `WeaponTypeDefinition` entry in a [`WeaponFiringCatalog`], ordered by ascending 1-based export index.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponTypeCatalogEntry {
    /// 1-based export index of the `WeaponTypeDefinition` inside the source package.
    pub export_idx: i32,
    /// Canonical UE3 object path of the `WeaponTypeDefinition`.
    pub weapon_type_path: String,
    /// Extracted base [`WeaponFiringProfile`] for this weapon type (no part overrides).
    pub profile: WeaponFiringProfile,
}

/// Extracted, deterministic catalog of all `WeaponTypeDefinition` base firing profiles in a cooked package,
/// folded in ascending export order (`export_idx`) with O(log N) lookup by case-folded object path.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponFiringCatalog {
    /// Source package path (normalized when loaded from disk, or `pkg.source` when built from a `&Package`).
    pub source_path: PathBuf,
    /// Package stem name.
    pub package_name: String,
    /// All extracted `WeaponTypeDefinition` profiles in deterministic ascending `export_idx` order.
    pub entries: Vec<WeaponTypeCatalogEntry>,
    pkg_prefix_lower: String,
    by_path_lower: BTreeMap<String, usize>,
}

impl WeaponFiringCatalog {
    fn from_sorted_entries(source_path: PathBuf, package_name: String, entries: Vec<WeaponTypeCatalogEntry>) -> Self {
        let pkg_prefix_lower = format!("{}.", package_name.to_ascii_lowercase());
        let mut by_path_lower = BTreeMap::new();
        for (pos, entry) in entries.iter().enumerate() {
            by_path_lower
                .entry(entry.weapon_type_path.to_ascii_lowercase())
                .or_insert(pos);
        }
        Self {
            source_path,
            package_name,
            entries,
            pkg_prefix_lower,
            by_path_lower,
        }
    }

    /// Number of extracted `WeaponTypeDefinition` entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True if the package contained no non-archetype `WeaponTypeDefinition` exports.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up a base [`WeaponFiringProfile`] by UE3 object path (ASCII case-insensitive, with or without a
    /// leading `<package_name>.` prefix).
    pub fn get(&self, weapon_type_path: &str) -> Option<&WeaponFiringProfile> {
        self.get_entry(weapon_type_path).map(|e| &e.profile)
    }

    /// Looks up a [`WeaponTypeCatalogEntry`] by UE3 object path (ASCII case-insensitive, with or without a
    /// leading `<package_name>.` prefix).
    pub fn get_entry(&self, weapon_type_path: &str) -> Option<&WeaponTypeCatalogEntry> {
        if weapon_type_path.is_empty() {
            return None;
        }
        let lower = weapon_type_path.to_ascii_lowercase();
        let pos = self.by_path_lower.get(&lower).copied().or_else(|| {
            lower
                .strip_prefix(&self.pkg_prefix_lower)
                .and_then(|stripped| self.by_path_lower.get(stripped).copied())
        })?;
        self.entries.get(pos)
    }

    /// Iterates over all extracted [`WeaponTypeCatalogEntry`] records in ascending `export_idx` order.
    pub fn iter(&self) -> std::slice::Iter<'_, WeaponTypeCatalogEntry> {
        self.entries.iter()
    }
}

fn decode_catalog_weapon_type_entry(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    export_idx: i32,
    typer: &SchemaTyper,
) -> Option<WeaponTypeCatalogEntry> {
    let wt_path = pkg_index.export_path(export_idx)?;
    if wt_path.is_empty() || is_default_archetype_path(wt_path) {
        return None;
    }
    let query = WeaponPackageQuery::new(wt_path);
    let profile = extract_firing_profile_indexed(
        pkg,
        pkg_index,
        defaults_pkg,
        defaults_index,
        &query,
        typer,
    );
    Some(WeaponTypeCatalogEntry {
        export_idx,
        weapon_type_path: wt_path.to_string(),
        profile,
    })
}

fn extract_weapon_firing_catalog_sequential(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    typer: &SchemaTyper,
) -> WeaponFiringCatalog {
    let wt_indices = pkg_index.exports_of_class("WeaponTypeDefinition");
    let mut entries = Vec::with_capacity(wt_indices.len());
    for &export_idx in wt_indices {
        if let Some(entry) =
            decode_catalog_weapon_type_entry(pkg, pkg_index, defaults_pkg, defaults_index, export_idx, typer)
        {
            entries.push(entry);
        }
    }
    WeaponFiringCatalog::from_sorted_entries(pkg.source.clone(), pkg.name.clone(), entries)
}

fn extract_weapon_firing_catalog_parallel(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    typer: &SchemaTyper,
    max_workers: usize,
) -> WeaponFiringCatalog {
    let wt_indices = pkg_index.exports_of_class("WeaponTypeDefinition");
    let worker_count = max_workers
        .min(wt_indices.len())
        .min(MAX_CATALOG_DECODE_WORKERS);
    if worker_count <= 1 || wt_indices.len() < PARALLEL_CATALOG_MIN_DEFINITIONS {
        return extract_weapon_firing_catalog_sequential(pkg, pkg_index, defaults_pkg, defaults_index, typer);
    }

    // Pre-warm shared class default templates before spawning workers so all threads hit the read lock only.
    if let (Some(dp), Some(di)) = (defaults_pkg, defaults_index) {
        for def_name in [
            "Default__WeaponTypeDefinition",
            "Default__WeaponPartDefinition",
            "Default__FiringModeDefinition",
            "Default__ProjectileDefinition",
            "Default__WillowDamageTypeDefinition",
            "Default__Behavior_Explode",
            "Default__Behavior_SpawnProjectile",
        ] {
            if let Some(def_idx) = di.find_export(def_name) {
                let _ = di.read_export_entries_cached(dp, def_idx, typer);
            }
        }
    }

    let chunk_size = wt_indices.len().div_ceil(worker_count);
    let chunk_results: Vec<Vec<WeaponTypeCatalogEntry>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(worker_count);
        for chunk in wt_indices.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut local = Vec::with_capacity(chunk.len());
                for &export_idx in chunk {
                    if let Some(entry) = decode_catalog_weapon_type_entry(
                        pkg,
                        pkg_index,
                        defaults_pkg,
                        defaults_index,
                        export_idx,
                        typer,
                    ) {
                        local.push(entry);
                    }
                }
                local
            }));
        }
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            if let Ok(local) = handle.join() {
                out.push(local);
            }
        }
        out
    });

    // Fold chunks in deterministic ascending `export_idx` order.
    let mut entries = Vec::with_capacity(wt_indices.len());
    for chunk in chunk_results {
        entries.extend(chunk);
    }
    WeaponFiringCatalog::from_sorted_entries(pkg.source.clone(), pkg.name.clone(), entries)
}

/// Extracts all non-archetype `WeaponTypeDefinition` base [`WeaponFiringProfile`] entries from `pkg`,
/// parallelizing independent definitions via `std::thread::scope` when at least
/// [`PARALLEL_CATALOG_MIN_DEFINITIONS`] definitions are present and folding results in deterministic ascending
/// export order.
pub fn extract_weapon_firing_catalog_from_package(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
) -> WeaponFiringCatalog {
    let pkg_index = WeaponPackageIndex::cached_for_package(pkg);
    let defaults_index: Option<Arc<WeaponPackageIndex>> = defaults_pkg.map(|dp| {
        if std::ptr::eq(pkg, dp) {
            Arc::clone(&pkg_index)
        } else {
            WeaponPackageIndex::cached_for_package(dp)
        }
    });
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, MAX_CATALOG_DECODE_WORKERS);
    extract_weapon_firing_catalog_parallel(
        pkg,
        &pkg_index,
        defaults_pkg,
        defaults_index.as_deref(),
        firing_typer(),
        workers,
    )
}

/// Loads and extracts a cached [`WeaponFiringCatalog`] from a self-contained cooked package on disk (such as
/// `Startup.upk`, using the package itself for `Default__<Class>` defaults).
///
/// Backed by a thread-safe bounded cache keyed on `(normalized_path, file_len, mtime, small_file_fnv1a_hash)`
/// so unchanged repeat queries return the shared `Arc<WeaponFiringCatalog>` with zero re-parse while rapid
/// in-place rewrites of small files (`<= 256 KiB`) invalidate cleanly.
pub fn load_weapon_firing_catalog(path: &Path) -> Result<Arc<WeaponFiringCatalog>, PackageError> {
    load_weapon_firing_catalog_with_defaults(path, Some(path))
}

/// Loads and extracts a cached [`WeaponFiringCatalog`] from `path` with an optional `defaults_path` package
/// providing `Default__<Class>` templates (e.g. a DLC weapon package paired with `Startup.upk`).
pub fn load_weapon_firing_catalog_with_defaults(
    path: &Path,
    defaults_path: Option<&Path>,
) -> Result<Arc<WeaponFiringCatalog>, PackageError> {
    let primary_key = FileCacheKey::for_path(path);
    let primary_norm_owned: Option<String> = if primary_key.is_none() && defaults_path.is_some() {
        Some(cache_path_key(path))
    } else {
        None
    };
    let primary_norm_str = primary_key
        .as_ref()
        .map(|pk| pk.normalized_path.as_str())
        .or(primary_norm_owned.as_deref());
    let same_defaults = defaults_path
        .is_some_and(|dp| primary_norm_str.is_some_and(|pn| cache_path_key(dp) == pn));
    let cache_key: Option<CatalogFileKey> = match (&primary_key, defaults_path) {
        (Some(pk), None) => Some(CatalogFileKey {
            primary: pk.clone(),
            defaults: None,
        }),
        (Some(pk), Some(_)) if same_defaults => Some(CatalogFileKey {
            primary: pk.clone(),
            defaults: Some(pk.clone()),
        }),
        (Some(pk), Some(dp)) => FileCacheKey::for_path(dp).map(|dk| CatalogFileKey {
            primary: pk.clone(),
            defaults: Some(dk),
        }),
        (None, _) => None,
    };

    if let Some(ref key) = cache_key {
        let guard = firing_catalog_cache().read().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get(key) {
            entry.last_used.store(next_cache_stamp(), Ordering::Relaxed);
            return Ok(Arc::clone(&entry.value));
        }
    }

    #[cfg(test)]
    TEST_CATALOG_PARSE_COUNT.fetch_add(1, Ordering::Relaxed);

    let pkg = Package::load(path)?;
    let defaults_pkg: Option<Arc<Package>> = match defaults_path {
        None => None,
        Some(_) if same_defaults => Some(Arc::clone(&pkg)),
        Some(dp) => Some(Package::load(dp)?),
    };
    let catalog = Arc::new(extract_weapon_firing_catalog_from_package(
        &pkg,
        defaults_pkg.as_deref(),
    ));

    if let Some(key) = cache_key {
        let mut guard = firing_catalog_cache().write().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.get(&key) {
            existing.last_used.store(next_cache_stamp(), Ordering::Relaxed);
            return Ok(Arc::clone(&existing.value));
        }
        // Evict stale entries for the exact same normalized path pair so in-place rewrites never leak slots.
        let primary_norm = key.primary.normalized_path.clone();
        let defaults_norm = key.defaults.as_ref().map(|d| d.normalized_path.clone());
        guard.retain(|k, _| {
            !(k.primary.normalized_path == primary_norm
                && k.defaults.as_ref().map(|d| &d.normalized_path) == defaults_norm.as_ref())
        });
        evict_lru_if_full(&mut guard, MAX_CACHED_FIRING_CATALOGS);
        guard.insert(
            key,
            CachedEntry {
                value: Arc::clone(&catalog),
                last_used: AtomicU64::new(next_cache_stamp()),
            },
        );
    }

    Ok(catalog)
}

fn read_export_entries(pkg: &Package, export_idx: i32, typer: &SchemaTyper) -> Option<Vec<PropEntry>> {
    #[cfg(test)]
    TEST_PROP_DECODE_COUNT.fetch_add(1, Ordering::Relaxed);

    props::read_tagged(pkg, export_idx, 4, typer)
        .or_else(|_| props::read_tagged(pkg, export_idx, 4, &props::NoArrayTypes))
        .ok()
        .map(|t| t.entries)
}

/// Zero-copy view over an export's own decoded properties overlaid on its `Default__<Class>` template.
#[derive(Debug, Clone, Default)]
struct MergedProps {
    own: Option<Arc<Vec<PropEntry>>>,
    defaults: Option<Arc<Vec<PropEntry>>>,
}

trait PropLookup {
    fn lookup(&self, name: &str) -> Option<&PropValue>;
}

impl PropLookup for [PropEntry] {
    fn lookup(&self, name: &str) -> Option<&PropValue> {
        self.iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| &e.value)
    }
}

impl PropLookup for Vec<PropEntry> {
    fn lookup(&self, name: &str) -> Option<&PropValue> {
        self.as_slice().lookup(name)
    }
}

impl PropLookup for MergedProps {
    fn lookup(&self, name: &str) -> Option<&PropValue> {
        if let Some(ref own) = self.own
            && let Some(val) = own.as_slice().lookup(name)
        {
            return Some(val);
        }
        if let Some(ref defs) = self.defaults
            && let Some(val) = defs.as_slice().lookup(name)
        {
            return Some(val);
        }
        None
    }
}

fn read_fields_for_export_idx(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    export_idx: i32,
    typer: &SchemaTyper,
) -> MergedProps {
    let own = pkg_index.read_export_entries_cached(pkg, export_idx, typer);
    let defaults = if let (Some(def_pkg), Some(def_index)) = (defaults_pkg, defaults_index) {
        let cls = pkg_index.class_short_name(pkg, export_idx);
        if !cls.is_empty() {
            let def_name = format!("Default__{cls}");
            def_index
                .find_export(&def_name)
                .and_then(|def_idx| def_index.read_export_entries_cached(def_pkg, def_idx, typer))
        } else {
            None
        }
    } else {
        None
    };
    MergedProps { own, defaults }
}

/// Reads an export's properties from `pkg` using `pkg_index` and overlays any missing keys from
/// `Default__<Class>` in `defaults_pkg` without cloning property tables.
fn read_fields_with_defaults_indexed(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    object_path: &str,
    typer: &SchemaTyper,
) -> MergedProps {
    let Some(export_idx) = pkg_index.find_export(object_path) else {
        return MergedProps::default();
    };
    read_fields_for_export_idx(pkg, pkg_index, defaults_pkg, defaults_index, export_idx, typer)
}

fn find_prop<'a, P: PropLookup + ?Sized>(entries: &'a P, name: &str) -> Option<&'a PropValue> {
    entries.lookup(name)
}

fn prop_f64<P: PropLookup + ?Sized>(entries: &P, name: &str) -> Option<f64> {
    match find_prop(entries, name)? {
        PropValue::Float(v) if v.is_finite() => Some(f64::from(*v)),
        PropValue::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn prop_i32<P: PropLookup + ?Sized>(entries: &P, name: &str) -> Option<i32> {
    match find_prop(entries, name)? {
        PropValue::Int(i) => Some(*i),
        PropValue::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn prop_bool<P: PropLookup + ?Sized>(entries: &P, name: &str) -> Option<bool> {
    match find_prop(entries, name)? {
        PropValue::Bool(b) => Some(*b),
        _ => None,
    }
}

fn prop_text<'a, P: PropLookup + ?Sized>(entries: &'a P, name: &str) -> Option<&'a str> {
    match find_prop(entries, name)? {
        PropValue::Enum(s) | PropValue::Name(s) | PropValue::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn prop_object_path_cow<'a, P: PropLookup + ?Sized>(
    pkg: &Package,
    index: &'a WeaponPackageIndex,
    entries: &P,
    name: &str,
) -> Option<Cow<'a, str>> {
    match find_prop(entries, name)? {
        PropValue::Object(r) if *r != 0 => index.object_path_cow(pkg, *r),
        _ => None,
    }
}

fn prop_object_path<P: PropLookup + ?Sized>(
    pkg: &Package,
    index: &WeaponPackageIndex,
    entries: &P,
    name: &str,
) -> Option<String> {
    prop_object_path_cow(pkg, index, entries, name).map(Cow::into_owned)
}

/// Evaluates a cooked `AttributeInitializationData` struct's constant portion (`BaseValueConstant * BaseValueScaleConstant`,
/// with `BaseValueScaleConstant` defaulting to `1.0` when omitted).
fn eval_init_struct_constant(value: &PropValue) -> Option<(f64, f64, bool)> {
    let PropValue::Struct { fields, .. } = value else {
        return None;
    };
    let base_const = prop_f64(fields, "BaseValueConstant").unwrap_or(0.0);
    let scale_const = prop_f64(fields, "BaseValueScaleConstant").unwrap_or(1.0);
    let product = base_const * scale_const;
    if !product.is_finite() {
        return None;
    }
    let has_attr = matches!(find_prop(fields, "BaseValueAttribute"), Some(PropValue::Object(r)) if *r != 0);
    Some((product, scale_const, has_attr))
}

fn prop_init_constant<P: PropLookup + ?Sized>(entries: &P, name: &str) -> Option<f64> {
    let v = find_prop(entries, name)?;
    if let Some((val, _, _)) = eval_init_struct_constant(v) {
        return Some(val);
    }
    match v {
        PropValue::Float(f) if f.is_finite() => Some(f64::from(*f)),
        PropValue::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn read_vector_max_extent(value: &PropValue) -> f64 {
    let PropValue::Struct { fields, .. } = value else {
        return 0.0;
    };
    let mut best = 0.0f64;
    for axis in ["X", "Y", "Z"] {
        if let Some(v) = prop_f64(fields, axis) {
            best = best.max(v.abs());
        }
    }
    best
}

fn read_vector_xyz(value: &PropValue) -> [f64; 3] {
    let PropValue::Struct { fields, .. } = value else {
        return [0.0; 3];
    };
    [
        prop_f64(fields, "X").filter(|v| v.is_finite()).unwrap_or(0.0),
        prop_f64(fields, "Y").filter(|v| v.is_finite()).unwrap_or(0.0),
        prop_f64(fields, "Z").filter(|v| v.is_finite()).unwrap_or(0.0),
    ]
}

/// Exact Borderlands 2 attribute modifier accumulator (`tools/weapon_stats.py::combine`, `NATIVE_WEAPON_RULES.md`
/// section 1: positive `MT_Scale` multiplies `(1 + scale_up)` and negative `MT_Scale` divides `(1 + scale_down)`).
#[derive(Debug, Clone, Copy, Default)]
struct AttrModBucket {
    pre_add: f64,
    scale_up: f64,
    scale_down: f64,
    post_add: f64,
    touched: bool,
}

impl AttrModBucket {
    fn add(&mut self, mod_type: Option<&str>, amount: f64) {
        if !amount.is_finite() {
            return;
        }
        let amount_f32 = amount as f32;
        if !amount_f32.is_finite() || amount_f32 == 0.0 {
            return;
        }
        let amount = f64::from(amount_f32);
        self.touched = true;
        match mod_type.unwrap_or("MT_Scale") {
            t if t.eq_ignore_ascii_case("MT_PreAdd") => {
                self.pre_add = ((self.pre_add as f32) + (amount as f32)) as f64;
            }
            t if t.eq_ignore_ascii_case("MT_PostAdd") => {
                self.post_add = ((self.post_add as f32) + (amount as f32)) as f64;
            }
            _ => {
                if amount > 0.0 {
                    self.scale_up = ((self.scale_up as f32) + (amount as f32)) as f64;
                } else {
                    self.scale_down = ((self.scale_down as f32) + (amount.abs() as f32)) as f64;
                }
            }
        }
    }

    fn combine(self, start: f64) -> f64 {
        let factor = (1.0 + self.scale_up) / (1.0 + self.scale_down);
        let result = ((start + self.pre_add) * factor + self.post_add) as f32 as f64;
        if result.is_finite() { result } else { start }
    }

    fn combine_int(self, start: i32) -> i32 {
        let factor = (1.0 + self.scale_up) / (1.0 + self.scale_down);
        let raw = factor * (f64::from(start) + self.pre_add) + self.post_add;
        if raw.is_finite() { raw.trunc() as i32 } else { start }
    }
}

/// Canonical manufacturer token inferred from `query.manufacturer` or `query.weapon_type` (checking the object's
/// short export name before the package/outer prefix so a package name containing another brand cannot shadow it).
fn infer_manufacturer_token(query: &WeaponPackageQuery<'_>) -> Option<&'static str> {
    const BRANDS: [(&str, &str); 8] = [
        ("bandit", "bandit"),
        ("dahl", "dahl"),
        ("hyperion", "hyperion"),
        ("jakobs", "jakobs"),
        ("maliwan", "maliwan"),
        ("tediore", "tediore"),
        ("torgue", "torgue"),
        ("vladof", "vladof"),
    ];
    let match_str = |s: &str| -> Option<&'static str> {
        let lower = s.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        for (needle, canon) in BRANDS {
            if lower.contains(needle) {
                return Some(canon);
            }
        }
        if lower.contains("tedior") {
            return Some("tediore");
        }
        None
    };
    if let Some(mfr) = query.manufacturer
        && let Some(found) = match_str(mfr)
    {
        return Some(found);
    }
    let wt_short = query.weapon_type.rsplit('.').next().unwrap_or(query.weapon_type);
    if let Some(found) = match_str(wt_short) {
        return Some(found);
    }
    match_str(query.weapon_type)
}

/// Evaluates an `AttributeInitializationData` value with support for `D_Attributes.WeaponManufacturer.Weapon_Is_<Mfr>`
/// conditional scales (used on Dahl barrels/stocks for ADS burst count and Vladof alien barrels for bullet speed).
fn eval_init_value_with_mfr(
    pkg: &Package,
    index: &WeaponPackageIndex,
    value: &PropValue,
    weapon_mfr: Option<&str>,
) -> Option<f64> {
    let PropValue::Struct { fields, .. } = value else {
        return match value {
            PropValue::Float(f) if f.is_finite() => Some(f64::from(*f)),
            PropValue::Int(i) => Some(f64::from(*i)),
            _ => None,
        };
    };
    let fields = fields.as_slice();
    let base_const = prop_f64(fields, "BaseValueConstant").unwrap_or(0.0);
    let scale_const = prop_f64(fields, "BaseValueScaleConstant").unwrap_or(1.0);
    if let Some(attr_path) = prop_object_path_cow(pkg, index, fields, "BaseValueAttribute") {
        let lower = attr_path.to_ascii_lowercase();
        if let Some((_, mfr_suffix)) = lower.rsplit_once("weapon_is_") {
            let matches_mfr = weapon_mfr.is_some_and(|m| mfr_suffix.starts_with(m));
            let attr_val = if matches_mfr { 1.0 } else { 0.0 };
            let out = (base_const + attr_val) * scale_const;
            return out.is_finite().then_some(out);
        }
        // Other runtime attributes cannot be resolved statically here; fall back to constant term only when non-zero.
        let out = base_const * scale_const;
        return out.is_finite().then_some(out);
    }
    let out = base_const * scale_const;
    out.is_finite().then_some(out)
}

fn attr_path_matches(path: &str, short_name: &str) -> bool {
    let tail = path.rsplit('.').next().unwrap_or(path);
    tail.eq_ignore_ascii_case(short_name)
}

fn fold_attribute_effects<P: PropLookup + ?Sized>(
    pkg: &Package,
    index: &WeaponPackageIndex,
    entries: &P,
    array_prop: &str,
    target_attr: &str,
    weapon_mfr: Option<&str>,
    bucket: &mut AttrModBucket,
) {
    let Some(PropValue::Array(items)) = find_prop(entries, array_prop) else {
        return;
    };
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let fields = fields.as_slice();
        let Some(attr_path) = prop_object_path_cow(pkg, index, fields, "AttributeToModify") else {
            continue;
        };
        if !attr_path_matches(&attr_path, target_attr) {
            continue;
        }
        let mod_type = prop_text(fields, "ModifierType");
        let Some(amount) = find_prop(fields, "BaseModifierValue")
            .and_then(|v| eval_init_value_with_mfr(pkg, index, v, weapon_mfr))
        else {
            continue;
        };
        bucket.add(mod_type, amount);
    }
}

fn collect_slot_upgrades<P: PropLookup + ?Sized>(
    entries: &P,
    grades: &mut BTreeMap<String, i32>,
    activated: &mut BTreeSet<String>,
) {
    let Some(PropValue::Array(items)) = find_prop(entries, "AttributeSlotUpgrades") else {
        return;
    };
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let fields = fields.as_slice();
        let Some(slot_name) = prop_text(fields, "SlotName") else {
            continue;
        };
        let key = slot_name.to_ascii_lowercase();
        let inc = prop_i32(fields, "GradeIncrease").unwrap_or(0);
        *grades.entry(key.clone()).or_insert(0) += inc;
        if prop_bool(fields, "bActivateSlot").unwrap_or(false) {
            activated.insert(key);
        }
    }
}

fn fold_attribute_slot_effects<P: PropLookup + ?Sized>(
    pkg: &Package,
    index: &WeaponPackageIndex,
    wt_fields: &P,
    grades: &BTreeMap<String, i32>,
    activated: &BTreeSet<String>,
    target_attr: &str,
    weapon_mfr: Option<&str>,
    bucket: &mut AttrModBucket,
) {
    let Some(PropValue::Array(items)) = find_prop(wt_fields, "AttributeSlotEffects") else {
        return;
    };
    let base_grade = prop_init_constant(wt_fields, "AttributeSlotBaseGrade").unwrap_or(1.0);
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
        let fields = fields.as_slice();
        if prop_bool(fields, "bExternalSlot").unwrap_or(false) {
            continue;
        }
        let Some(slot_name) = prop_text(fields, "SlotName") else {
            continue;
        };
        let key = slot_name.to_ascii_lowercase();
        if !activated.contains(&key) {
            continue;
        }
        let Some(attr_path) = prop_object_path_cow(pkg, index, fields, "AttributeToModify") else {
            continue;
        };
        if !attr_path_matches(&attr_path, target_attr) {
            continue;
        }
        let inc = grades.get(&key).copied().unwrap_or(0);
        let mut grade = (base_grade + 0.5).floor() + f64::from(inc);
        if prop_bool(fields, "bEnforceMaximumGrade").unwrap_or(false) {
            let max_g = f64::from(prop_i32(fields, "MaximumGrade").unwrap_or(0));
            if grade > max_g {
                grade = max_g;
            }
        }
        if prop_bool(fields, "bEnforceMinimumGrade").unwrap_or(false) {
            let min_g = f64::from(prop_i32(fields, "MinimumGrade").unwrap_or(0));
            if grade < min_g {
                grade = min_g;
            }
        }
        let base_mod = find_prop(fields, "BaseModifierValue")
            .and_then(|v| eval_init_value_with_mfr(pkg, index, v, weapon_mfr))
            .unwrap_or(0.0);
        let per_grade = find_prop(fields, "PerGradeUpgrade")
            .and_then(|v| eval_init_value_with_mfr(pkg, index, v, weapon_mfr))
            .unwrap_or(0.0);
        let amount = ((((grade - 1.0) as f32) * (per_grade as f32)) + (base_mod as f32)) as f64;
        let mod_type = prop_text(fields, "ModifierType");
        bucket.add(mod_type, amount);
    }
}

/// Evaluates cooked `WeaponProjectileSpeedMultiplier` from `WeaponAttributeEffects` and internal
/// `AttributeSlotEffects` (`WeaponRocketSpeed`) across `WeaponTypeDefinition` and all equipped parts in `query`.
/// Returns `1.0` when no modifiers are present.
pub fn evaluate_projectile_speed_multiplier_from_package(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
    query: &WeaponPackageQuery<'_>,
) -> f64 {
    let typer = firing_typer();
    let pkg_index = WeaponPackageIndex::cached_for_package(pkg);
    let defaults_index: Option<Arc<WeaponPackageIndex>> = defaults_pkg.map(|dp| {
        if std::ptr::eq(pkg, dp) {
            Arc::clone(&pkg_index)
        } else {
            WeaponPackageIndex::cached_for_package(dp)
        }
    });
    let wt_fields = read_fields_with_defaults_indexed(
        pkg,
        &pkg_index,
        defaults_pkg,
        defaults_index.as_deref(),
        query.weapon_type,
        typer,
    );
    let mfr = infer_manufacturer_token(query);
    let part_paths = deduplicated_part_paths(query);
    let part_entries: Vec<(&str, MergedProps)> = part_paths
        .iter()
        .map(|&p| {
            (
                p,
                read_fields_with_defaults_indexed(
                    pkg,
                    &pkg_index,
                    defaults_pkg,
                    defaults_index.as_deref(),
                    p,
                    typer,
                ),
            )
        })
        .collect();
    evaluate_projectile_speed_multiplier_entries(
        pkg,
        &pkg_index,
        &wt_fields,
        &part_entries,
        mfr,
        query.rocket_speed_grade_override,
    )
}

fn deduplicated_part_paths<'a>(query: &WeaponPackageQuery<'a>) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    for p in query
        .barrel_part
        .into_iter()
        .chain(query.elemental_part)
        .chain(query.extra_parts.iter().copied())
    {
        if !p.is_empty() && !out.iter().any(|existing| existing.eq_ignore_ascii_case(p)) {
            out.push(p);
        }
    }
    out
}

fn evaluate_projectile_speed_multiplier_entries(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    wt_fields: &MergedProps,
    part_entries: &[(&str, MergedProps)],
    weapon_mfr: Option<&str>,
    rocket_speed_grade_override: Option<i32>,
) -> f64 {
    let mut bucket = AttrModBucket::default();
    let mut grades = BTreeMap::new();
    let mut activated = BTreeSet::new();

    fold_attribute_effects(
        pkg,
        pkg_index,
        wt_fields,
        "WeaponAttributeEffects",
        "WeaponProjectileSpeedMultiplier",
        weapon_mfr,
        &mut bucket,
    );
    collect_slot_upgrades(wt_fields, &mut grades, &mut activated);

    for (_, fields) in part_entries {
        fold_attribute_effects(
            pkg,
            pkg_index,
            fields,
            "WeaponAttributeEffects",
            "WeaponProjectileSpeedMultiplier",
            weapon_mfr,
            &mut bucket,
        );
        collect_slot_upgrades(fields, &mut grades, &mut activated);
    }

    if let Some(override_inc) = rocket_speed_grade_override {
        let key = "weaponrocketspeed".to_string();
        grades.insert(key.clone(), override_inc);
        activated.insert(key);
    }

    fold_attribute_slot_effects(
        pkg,
        pkg_index,
        wt_fields,
        &grades,
        &activated,
        "WeaponProjectileSpeedMultiplier",
        weapon_mfr,
        &mut bucket,
    );

    let mult = bucket.combine(1.0);
    if mult.is_finite() && mult > 0.0 { mult } else { 1.0 }
}

/// Selects the appropriate Tediore reload-throw `Behavior_SpawnProjectile` export: prefers an equipped part's own
/// spawn behavior or unique suffix match (`_BabyMaker`, `_Bunny`, `_Gunerang`, `_Legendary`, `_Alien`), otherwise
/// prefers the standard base `Projectile_TedioreReload{Pistol,SMG,Shotgun,Launcher}` over unique/legendary suffixes.
fn select_tediore_spawn_projectile(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    wt_provider_path: &str,
    part_entries: &[(&str, MergedProps)],
    typer: &SchemaTyper,
) -> Option<String> {
    const UNIQUE_SUFFIXES: [&str; 6] = [
        "_babymaker",
        "_legendary",
        "_bunny",
        "_gunerang",
        "_alien",
        "_child",
    ];

    // 1. Check if an equipped part defines its own BehaviorProviderDefinition -> Behavior_SpawnProjectile.
    for (_, p_fields) in part_entries {
        if let Some(part_bp) = prop_object_path_cow(pkg, pkg_index, p_fields, "BehaviorProviderDefinition") {
            let part_spawns = pkg_index.find_child_exports_by_class(&part_bp, "Behavior_SpawnProjectile");
            for sp in part_spawns {
                let sf = read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, &sp, typer);
                if let Some(proj) = prop_object_path(pkg, pkg_index, &sf, "ProjectileDefinition") {
                    return Some(proj);
                }
            }
        }
    }

    // 2. Collect all candidate (spawn_path, proj_path) pairs under the weapon type's BehaviorProviderDefinition.
    let spawns = pkg_index.find_child_exports_by_class(wt_provider_path, "Behavior_SpawnProjectile");
    let mut candidates: Vec<String> = Vec::new();
    for sp in spawns {
        let sf = read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, &sp, typer);
        if let Some(proj) = prop_object_path(pkg, pkg_index, &sf, "ProjectileDefinition") {
            candidates.push(proj);
        }
    }
    if candidates.is_empty() {
        return None;
    }

    // 3. If an equipped part matches a unique suffix (e.g. BabyMaker / Bunny / Gunerang / Deliverance / Alien), prefer it.
    let part_names_lower: Vec<String> = part_entries
        .iter()
        .map(|(p, _)| p.to_ascii_lowercase())
        .collect();
    for proj in &candidates {
        let short = proj.rsplit('.').next().unwrap_or(proj).to_ascii_lowercase();
        for suffix in UNIQUE_SUFFIXES {
            if short.ends_with(suffix) {
                let token = suffix.trim_start_matches('_');
                let matched = part_names_lower.iter().any(|pn| {
                    pn.contains(token)
                        || (token == "legendary" && pn.contains("deliverance"))
                });
                if matched {
                    return Some(proj.clone());
                }
            }
        }
    }

    // 4. Prefer the standard base Tediore reload projectile (no unique suffix, shortest short name).
    let mut standard: Vec<&String> = candidates
        .iter()
        .filter(|proj| {
            let short = proj.rsplit('.').next().unwrap_or(proj).to_ascii_lowercase();
            !UNIQUE_SUFFIXES.iter().any(|s| short.ends_with(s))
        })
        .collect();
    if !standard.is_empty() {
        standard.sort_by_key(|proj| {
            let short = proj.rsplit('.').next().unwrap_or(proj);
            (short.len(), short.to_ascii_lowercase())
        });
        return Some(standard[0].clone());
    }

    candidates.into_iter().next()
}

fn projectile_physics_gravity_scale<P: PropLookup + ?Sized>(pd_fields: &P) -> f64 {
    let phys = prop_text(pd_fields, "PhysicsMode").or_else(|| prop_text(pd_fields, "Physics"));
    if phys.is_some_and(|p| p.eq_ignore_ascii_case("PHYS_Falling")) {
        // Default__ProjectileDefinition.GravityScaling = 1.0 when PHYS_Falling omits GravityScaling.
        prop_f64(pd_fields, "GravityScaling")
            .filter(|&g| g.is_finite() && g >= 0.0)
            .unwrap_or(1.0)
    } else {
        // Standard weapon rockets (`PHYS_Projectile`) do not fall (`WEAPON_PROJECTILES.md:61`).
        0.0
    }
}

fn read_rotator_pitch_yaw(value: &PropValue) -> (i32, i32) {
    let PropValue::Struct { fields, .. } = value else {
        return (0, 0);
    };
    let fields = fields.as_slice();
    let pitch = prop_i32(fields, "Pitch").unwrap_or(0);
    let yaw = prop_i32(fields, "Yaw").unwrap_or(0);
    (pitch, yaw)
}

fn read_pattern_from_entries<P: PropLookup + ?Sized>(entries: &P) -> Pattern {
    let mut pattern = Pattern::default();
    if let Some(b) = prop_bool(entries, "bFireRandomlyFromPattern") {
        pattern.fire_randomly = b;
    }
    if let Some(b) = prop_bool(entries, "bScalePatternByWeaponSpread") {
        pattern.scale_by_spread = b;
    }
    if let Some(v) = prop_f64(entries, "BasePatternSpread")
        && v > 0.0
    {
        pattern.base_pattern_spread = v;
    }
    if let Some(v) = prop_f64(entries, "MinPatternScale")
        && v >= 0.0
    {
        pattern.min_pattern_scale = v;
    }
    if let Some(PropValue::Array(items)) = find_prop(entries, "FiringPatternLines") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let fields = fields.as_slice();
            let (start_pitch, start_yaw) = find_prop(fields, "StartPoint")
                .map(read_rotator_pitch_yaw)
                .unwrap_or((0, 0));
            let (end_pitch, end_yaw) = find_prop(fields, "EndPoint")
                .map(read_rotator_pitch_yaw)
                .unwrap_or((start_pitch, start_yaw));
            let start_only = prop_bool(fields, "bUseStartPointOnly").unwrap_or(false);
            pattern.lines.push(PatternLine {
                start_pitch,
                start_yaw,
                end_pitch,
                end_yaw,
                start_only,
            });
        }
    }
    pattern
}

fn read_falloff_and_element(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    damage_type_path: Option<&str>,
    fallback_element: DamageElement,
    typer: &SchemaTyper,
) -> (Falloff, DamageElement) {
    let mut falloff = Falloff::default();
    let mut element = fallback_element;
    let Some(dt_path) = damage_type_path else {
        return (falloff, element);
    };
    let dt_fields = if let Some(idx) = pkg_index.find_export(dt_path) {
        read_fields_for_export_idx(pkg, pkg_index, defaults_pkg, defaults_index, idx, typer)
    } else if let (Some(dp), Some(di)) = (defaults_pkg, defaults_index)
        && let Some(idx) = di.find_export(dt_path)
    {
        read_fields_for_export_idx(dp, di, Some(dp), Some(di), idx, typer)
    } else {
        MergedProps::default()
    };
    if let Some(v) = prop_f64(&dt_fields, "MaxDamageRadius") {
        falloff.max_damage_radius = v;
    }
    if let Some(v) = prop_f64(&dt_fields, "MinDamageRadius") {
        falloff.min_damage_radius = v;
    }
    if let Some(v) = prop_f64(&dt_fields, "MinDamagePercent") {
        falloff.min_damage_percent = v;
    }
    // Check explicit DamageType enum on the export's own properties before path-name heuristics so an explicit
    // `DAMAGE_TYPE_Normal` wins over incidental path text without letting `Default__WillowDamageTypeDefinition`'s
    // inherited `Normal` default shadow an elemental damage type's path or `fallback_element`.
    let own_dt_enum = dt_fields
        .own
        .as_deref()
        .and_then(|own| prop_text(own, "DamageType"));
    if let Some(dt_enum) = own_dt_enum {
        element = DamageElement::from_str_lossy(dt_enum);
    } else {
        let inferred = DamageElement::from_str_lossy(dt_path);
        if inferred != DamageElement::Normal {
            element = inferred;
        }
    }
    (falloff, element)
}

fn resolve_override_explosion_damage_type(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    collection_path: &str,
    element: DamageElement,
    typer: &SchemaTyper,
) -> Option<String> {
    if element == DamageElement::Normal {
        return None;
    }
    let coll_fields =
        read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, collection_path, typer);
    let PropValue::Array(entries) = find_prop(&coll_fields, "Explosions")? else {
        return None;
    };
    for entry in entries {
        let PropValue::Struct { fields, .. } = entry else {
            continue;
        };
        let fields = fields.as_slice();
        let expr_path = prop_object_path_cow(pkg, pkg_index, fields, "Expression");
        let exp_path = prop_object_path_cow(pkg, pkg_index, fields, "Explosion");
        let (Some(expr_path), Some(exp_path)) = (expr_path, exp_path) else {
            continue;
        };
        let expr_fields =
            read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, &expr_path, typer);
        let attr_path = match find_prop(&expr_fields, "Expression") {
            Some(PropValue::Struct { fields: inner, .. }) => {
                prop_object_path_cow(pkg, pkg_index, inner.as_slice(), "AttributeOperand1")
            }
            _ => prop_object_path_cow(pkg, pkg_index, &expr_fields, "AttributeOperand1"),
        };
        let Some(attr_path) = attr_path else {
            continue;
        };
        let Some(suffix) = attr_path.rsplit_once("WeaponDamage_Is_").map(|(_, s)| s) else {
            continue;
        };
        let cond_elem = DamageElement::from_str_lossy(suffix);
        if cond_elem == element {
            let exp_fields =
                read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, &exp_path, typer);
            if let Some(dt) = prop_object_path(pkg, pkg_index, &exp_fields, "DamageTypeDef") {
                return Some(dt);
            }
        }
    }
    None
}

fn extract_splash_from_explode_behavior(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    behavior_path: &str,
    damage_type_path: Option<&str>,
    fallback_element: DamageElement,
    card_damage: f64,
    typer: &SchemaTyper,
) -> SplashSpec {
    let fields =
        read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, behavior_path, typer);
    let raw_radius = prop_init_constant(&fields, "DamageRadiusFormula")
        .filter(|&r| r.is_finite() && r >= 0.0)
        .unwrap_or(0.0);
    let radius = explosion_radius(raw_radius);
    let full_damage = prop_bool(&fields, "bDisableRadiusDamageFalloff").unwrap_or(false);
    let momentum = prop_init_constant(&fields, "MomentumFormula")
        .filter(|&m| m.is_finite())
        .unwrap_or(0.0);

    // DamageFormula: attribute-backed formulas (e.g. WeaponDamage * 0.8) carry the scale in BaseValueScaleConstant;
    // pure constants convert to a ratio against card_damage when positive, else default to 1.0.
    let damage_scale = match find_prop(&fields, "DamageFormula").and_then(eval_init_struct_constant) {
        Some((const_val, scale_const, has_attr)) => {
            if has_attr {
                if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 }
            } else if const_val.is_finite() && const_val > 0.0 && card_damage.is_finite() && card_damage > 0.0 {
                let ratio = const_val / card_damage;
                if ratio.is_finite() && ratio > 0.0 { ratio } else { 1.0 }
            } else if scale_const.is_finite() && scale_const > 0.0 {
                scale_const
            } else {
                1.0
            }
        }
        None => 1.0,
    };

    let (falloff, element) = read_falloff_and_element(
        pkg,
        pkg_index,
        defaults_pkg,
        defaults_index,
        damage_type_path,
        fallback_element,
        typer,
    );
    SplashSpec {
        radius,
        damage_scale,
        full_damage,
        falloff,
        momentum,
        element,
    }
}

fn parse_fire_kind(fire_type: Option<&str>, has_projectile_def: bool) -> WeaponFireKind {
    if has_projectile_def {
        return WeaponFireKind::RocketProjectile;
    }
    match fire_type {
        Some(t) if t.eq_ignore_ascii_case("EWWFT_Rocket") => WeaponFireKind::RocketProjectile,
        Some(t) if t.eq_ignore_ascii_case("EWWFT_Beam") => WeaponFireKind::Beam,
        Some(t) if t.eq_ignore_ascii_case("EWWFT_HitScan") => WeaponFireKind::InstantHit,
        Some(t) if t.eq_ignore_ascii_case("EWWFT_Bullet") => WeaponFireKind::LightBullet,
        // UE3 EWillowWeaponFireType::EWWFT_Bullet = 0 is the class default, so cooked FiringModeDefinition exports
        // omit FireType whenever the mode fires light bullets (57/88 modes in Startup.upk; 0 use EWWFT_HitScan).
        None | Some("") => WeaponFireKind::LightBullet,
        _ => WeaponFireKind::InstantHit,
    }
}

/// Extracts a generic, part-driven [`WeaponFiringProfile`] from cooked package exports (`ow_package::props`).
///
/// Precedence follows `tools/weapon_firing.py` and `NATIVE_WEAPON_FIRING.md` section 1.1:
/// `Barrel.CustomFiringModeDefinition` -> `Elemental.CustomFiringModeDefinition` ->
/// `WeaponTypeDefinition.DefaultFiringModeDefinition` (or `FiringModeDefinition`).
///
/// Backed by the process-wide [`WeaponPackageIndex`] export lookup index and per-export decoded property cache
/// so repeat weapon rolls, equips, and map transitions avoid repeated export scans and property re-decoding.
///
/// Missing objects or optional fields fall back cleanly to [`WeaponFiringProfile::default_hitscan()`] plus any
/// manufacturer/query hints supplied in `query`.
pub fn extract_firing_profile_from_package_objects(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
    query: &WeaponPackageQuery<'_>,
) -> WeaponFiringProfile {
    let pkg_index = WeaponPackageIndex::cached_for_package(pkg);
    let defaults_index: Option<Arc<WeaponPackageIndex>> = defaults_pkg.map(|dp| {
        if std::ptr::eq(pkg, dp) {
            Arc::clone(&pkg_index)
        } else {
            WeaponPackageIndex::cached_for_package(dp)
        }
    });
    extract_firing_profile_indexed(
        pkg,
        &pkg_index,
        defaults_pkg,
        defaults_index.as_deref(),
        query,
        firing_typer(),
    )
}

fn extract_firing_profile_indexed(
    pkg: &Package,
    pkg_index: &WeaponPackageIndex,
    defaults_pkg: Option<&Package>,
    defaults_index: Option<&WeaponPackageIndex>,
    query: &WeaponPackageQuery<'_>,
    typer: &SchemaTyper,
) -> WeaponFiringProfile {
    let mut profile = WeaponFiringProfile::default_hitscan();

    // 1. Manufacturer quirks baseline (overridden/refined by explicit cooked properties below).
    let mfr_token = infer_manufacturer_token(query);
    if let Some(mfr) = mfr_token {
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr);
    }

    if let Some(elem) = query.element_hint {
        profile.element = elem;
    }

    let wt_fields =
        read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, query.weapon_type, typer);
    let barrel_fields = query
        .barrel_part
        .map(|p| read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, p, typer))
        .unwrap_or_default();
    let elem_fields = query
        .elemental_part
        .map(|p| read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, p, typer))
        .unwrap_or_default();

    let all_part_paths = deduplicated_part_paths(query);
    let part_entries: Vec<(&str, MergedProps)> = all_part_paths
        .iter()
        .map(|&p| {
            let props = if query.barrel_part.is_some_and(|b| b.eq_ignore_ascii_case(p)) {
                barrel_fields.clone()
            } else if query.elemental_part.is_some_and(|e| e.eq_ignore_ascii_case(p)) {
                elem_fields.clone()
            } else {
                read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, p, typer)
            };
            (p, props)
        })
        .collect();

    // WeaponType-level range, reload completion, zoomed recoil scale & quirks.
    if let Some(range) = prop_f64(&wt_fields, "Range")
        && range > 0.0
    {
        profile.max_range_uu = range;
    }
    if let Some(rcp) = prop_f64(&wt_fields, "ReloadCompletePercent")
        && rcp > 0.0
        && rcp <= 1.0
    {
        profile.reload_complete_percent = rcp;
    }
    if let Some(zrec) = prop_f64(&wt_fields, "ZoomedRecoilAnimScale")
        && zrec >= 0.0
    {
        profile.zoomed_recoil_anim_scale = zrec.clamp(0.0, 2.0);
    } else if mfr_token == Some("maliwan") {
        profile.zoomed_recoil_anim_scale = 0.9;
    }
    if prop_bool(&wt_fields, "bAlternativeKickEnabled").unwrap_or(false) {
        profile.quirks.hyperion_reverse_recoil = true;
    }
    // Gate jakobs_semi_auto strictly on Jakobs manufacturer (Dahl Pistol & Dahl Sniper also set
    // AutomaticBurstCount = 1 for hip-fire semi-auto while bursting in ADS).
    profile.quirks.jakobs_semi_auto = mfr_token == Some("jakobs");

    // Dahl & unique ADS burst count, ADS fire-interval & ADS spread from ZoomWeaponAttributeEffects.
    let base_burst_wt = prop_i32(&wt_fields, "AutomaticBurstCount").unwrap_or(0);
    let mut base_burst_bucket = AttrModBucket::default();
    let mut zoom_burst_bucket = AttrModBucket::default();
    let mut zoom_interval_bucket = AttrModBucket::default();
    let mut zoom_spread_bucket = AttrModBucket::default();

    fold_attribute_effects(
        pkg,
        pkg_index,
        &wt_fields,
        "WeaponAttributeEffects",
        "WeaponAutomaticBurstCount",
        mfr_token,
        &mut base_burst_bucket,
    );
    fold_attribute_effects(
        pkg,
        pkg_index,
        &wt_fields,
        "ZoomWeaponAttributeEffects",
        "WeaponAutomaticBurstCount",
        mfr_token,
        &mut zoom_burst_bucket,
    );
    fold_attribute_effects(
        pkg,
        pkg_index,
        &wt_fields,
        "ZoomWeaponAttributeEffects",
        "WeaponFireInterval",
        mfr_token,
        &mut zoom_interval_bucket,
    );
    fold_attribute_effects(
        pkg,
        pkg_index,
        &wt_fields,
        "ZoomWeaponAttributeEffects",
        "WeaponSpread",
        mfr_token,
        &mut zoom_spread_bucket,
    );
    for (_, p_fields) in &part_entries {
        fold_attribute_effects(
            pkg,
            pkg_index,
            p_fields,
            "WeaponAttributeEffects",
            "WeaponAutomaticBurstCount",
            mfr_token,
            &mut base_burst_bucket,
        );
        fold_attribute_effects(
            pkg,
            pkg_index,
            p_fields,
            "ZoomWeaponAttributeEffects",
            "WeaponAutomaticBurstCount",
            mfr_token,
            &mut zoom_burst_bucket,
        );
        fold_attribute_effects(
            pkg,
            pkg_index,
            p_fields,
            "ZoomWeaponAttributeEffects",
            "WeaponFireInterval",
            mfr_token,
            &mut zoom_interval_bucket,
        );
        fold_attribute_effects(
            pkg,
            pkg_index,
            p_fields,
            "ZoomWeaponAttributeEffects",
            "WeaponSpread",
            mfr_token,
            &mut zoom_spread_bucket,
        );
    }

    if zoom_burst_bucket.touched {
        let hip_burst = base_burst_bucket.combine_int(base_burst_wt).max(0);
        let ads_burst = zoom_burst_bucket.combine_int(hip_burst);
        if ads_burst > 1 {
            profile.quirks.dahl_ads_burst_count = ads_burst;
        }
    } else if let Some(zoom_burst) = prop_i32(&wt_fields, "ZoomedAutomaticBurstCount")
        && zoom_burst > 1
    {
        profile.quirks.dahl_ads_burst_count = zoom_burst;
    }

    if zoom_interval_bucket.touched {
        let s = zoom_interval_bucket.combine(1.0);
        if s.is_finite() && s > 0.0 {
            profile.zoom_fire_interval_scale = s.clamp(0.05, 4.0);
        }
    }
    if zoom_spread_bucket.touched {
        let s = zoom_spread_bucket.combine(1.0);
        if s.is_finite() && s > 0.0 {
            profile.zoom_spread_scale = s.clamp(0.05, 4.0);
        }
    }

    // Barrel spin-up (`NATIVE_WEAPON_FIRING.md` section 1.5; `WEAPON_PROJECTILES.md:71`, UNVERIFIED).
    // Only BSM_SpinUpToFullFireRate ramps the fire interval; omitted BarrelSpinMode (e.g. WT_SMG_Maliwan with
    // SMG_Body_Maliwan_VarB/VarC) and BSM_SpinBarrelWithEachShot do not ramp fire rate.
    let spin_part_fields: Option<&MergedProps> = if prop_bool(&barrel_fields, "bIsSpinningEnabled").unwrap_or(false) {
        Some(&barrel_fields)
    } else {
        part_entries
            .iter()
            .find(|(_, f)| prop_bool(f, "bIsSpinningEnabled").unwrap_or(false))
            .map(|(_, f)| f)
    };
    let spin_mode = prop_text(&wt_fields, "BarrelSpinMode").unwrap_or("");
    if let Some(spin_fields) = spin_part_fields
        && spin_mode.eq_ignore_ascii_case("BSM_SpinUpToFullFireRate")
    {
        let start_mult = prop_f64(spin_fields, "StartingSpinUpFireIntervalMultiplier")
            .or_else(|| prop_init_constant(spin_fields, "StartingSpinUpFireIntervalMultiplier"))
            .unwrap_or(1.0)
            .max(1.0);
        let up_dur = prop_init_constant(spin_fields, "SpinUpDuration")
            .or_else(|| prop_init_constant(spin_fields, "BarrelSpinUpDuration"))
            .unwrap_or(0.0)
            .max(0.0);
        let down_dur = prop_init_constant(spin_fields, "SpinDownDuration")
            .or_else(|| prop_init_constant(spin_fields, "BarrelSpinDownDuration"))
            .unwrap_or(0.0)
            .max(0.0);
        profile.spin_up = SpinUpSpec {
            spins_up_to_full_rate: true,
            start_multiplier: start_mult,
            spin_up_duration: up_dur,
            spin_down_duration: down_dur,
        };
    }

    // Tediore reload throw via weapon type's BehaviorProviderDefinition -> Behavior_SpawnProjectile.
    if let Some(provider_path) = prop_object_path_cow(pkg, pkg_index, &wt_fields, "BehaviorProviderDefinition")
        && let Some(proj_path) = select_tediore_spawn_projectile(
            pkg,
            pkg_index,
            defaults_pkg,
            defaults_index,
            &provider_path,
            &part_entries,
            typer,
        )
    {
        let mut tediore = TedioreThrowSpec::default_enabled();
        let pd_fields =
            read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, &proj_path, typer);
        if let Some(spd) = prop_init_constant(&pd_fields, "SpeedFormula")
            && spd > 0.0
        {
            tediore.speed = spd;
        }
        let throw_phys = prop_text(&pd_fields, "PhysicsMode").or_else(|| prop_text(&pd_fields, "Physics"));
        if throw_phys.is_some_and(|p| p.eq_ignore_ascii_case("PHYS_Projectile")) {
            tediore.gravity_scale = 0.0;
        } else if let Some(grav) = prop_f64(&pd_fields, "GravityScaling")
            && grav >= 0.0
        {
            tediore.gravity_scale = grav;
        }
        if let Some(upv) = prop_f64(&pd_fields, "UpwardVelocityBonus")
            && upv.is_finite()
        {
            tediore.upward_velocity_bonus = upv;
        }
        let proj_owner = prop_object_path_cow(pkg, pkg_index, &pd_fields, "BehaviorProviderDefinition")
            .unwrap_or(Cow::Borrowed(proj_path.as_str()));
        let explodes = pkg_index.find_child_exports_by_class(&proj_owner, "Behavior_Explode");
        if let Some(exp_path) = explodes.first() {
            let exp_fields =
                read_fields_with_defaults_indexed(pkg, pkg_index, defaults_pkg, defaults_index, exp_path, typer);
            if let Some(r) = prop_init_constant(&exp_fields, "DamageRadiusFormula")
                && r > 0.0
            {
                tediore.splash_radius = r;
            }
            if let Some(no_falloff) = prop_bool(&exp_fields, "bDisableRadiusDamageFalloff") {
                tediore.full_damage = no_falloff;
            }
        }
        profile.quirks.tediore_reload_throw = tediore;
    }

    // 2. Firing mode resolution: Barrel -> Elemental -> WeaponType.
    let fm_path = prop_object_path(pkg, pkg_index, &barrel_fields, "CustomFiringModeDefinition")
        .or_else(|| prop_object_path(pkg, pkg_index, &elem_fields, "CustomFiringModeDefinition"))
        .or_else(|| prop_object_path(pkg, pkg_index, &wt_fields, "DefaultFiringModeDefinition"))
        .or_else(|| prop_object_path(pkg, pkg_index, &wt_fields, "FiringModeDefinition"));

    let cooked_speed_mult = evaluate_projectile_speed_multiplier_entries(
        pkg,
        pkg_index,
        &wt_fields,
        &part_entries,
        mfr_token,
        query.rocket_speed_grade_override,
    );
    let speed_mult = cooked_speed_mult * query.effective_speed_multiplier();

    if let Some(fm_path) = fm_path
        && let Some((fm_pkg, fm_index, fm_fields)) = if let Some(fm_idx) = pkg_index.find_export(&fm_path) {
            Some((
                pkg,
                pkg_index,
                read_fields_for_export_idx(pkg, pkg_index, defaults_pkg, defaults_index, fm_idx, typer),
            ))
        } else if let (Some(dp), Some(di)) = (defaults_pkg, defaults_index)
            && let Some(fm_idx) = di.find_export(&fm_path)
        {
            Some((
                dp,
                di,
                read_fields_for_export_idx(dp, di, Some(dp), Some(di), fm_idx, typer),
            ))
        } else {
            None
        }
    {
        let proj_def_path = prop_object_path(fm_pkg, fm_index, &fm_fields, "ProjectileDefinition");
        let fire_type = prop_text(&fm_fields, "FireType");
        profile.fire_kind = parse_fire_kind(fire_type, proj_def_path.is_some());

        // Pattern, trace extent & constant Acceleration (`FiringModeDefinition.Acceleration`).
        profile.pattern = read_pattern_from_entries(&fm_fields);
        if let Some(ext_val) = find_prop(&fm_fields, "TraceExtent") {
            profile.trace_extent_uu = read_vector_max_extent(ext_val);
        }
        if let Some(acc_val) = find_prop(&fm_fields, "Acceleration") {
            profile.acceleration_uu_s2 = read_vector_xyz(acc_val);
        }

        // Element from firing mode's DamageTypeDefinition if not already hinted.
        let fm_damage_type = prop_object_path(fm_pkg, fm_index, &fm_fields, "DamageTypeDefinition");
        if profile.element == DamageElement::Normal
            && let Some(ref dt) = fm_damage_type
        {
            let (_, elem) = read_falloff_and_element(
                fm_pkg,
                fm_index,
                defaults_pkg,
                defaults_index,
                Some(dt.as_str()),
                DamageElement::Normal,
                typer,
            );
            profile.element = elem;
        }

        // AirFriction & Lifetime.
        if let Some(af) = prop_f64(&fm_fields, "AirFriction") {
            profile.air_friction = af;
        }
        if let Some(life) = prop_f64(&fm_fields, "Lifetime")
            && life > 0.0
        {
            profile.max_lifetime_s = life;
        }

        // Ricochets on the firing mode + weapon AdditionalRicochets (`NATIVE_WEAPON_FIRING.md` 2.2, UNVERIFIED).
        let base_ricochets = prop_i32(&fm_fields, "NumRicochets").unwrap_or(0).max(0);
        let total_ricochets = base_ricochets.saturating_add(query.additional_ricochets.max(0));
        profile.max_bounces = u8::try_from(total_ricochets).unwrap_or(u8::MAX);

        if let Some(proj_path) = proj_def_path {
            // Rocket / projectile actor definition (`WEAPON_PROJECTILES.md:60-61`, confirmed live).
            // Fall back to `defaults_pkg` (e.g. `Startup.upk`) when a map-local firing mode imports a shared projectile.
            let (pd_pkg, pd_index, pd_fields) = if let Some(pd_idx) = fm_index.find_export(&proj_path) {
                (
                    fm_pkg,
                    fm_index,
                    read_fields_for_export_idx(fm_pkg, fm_index, defaults_pkg, defaults_index, pd_idx, typer),
                )
            } else if let (Some(dp), Some(di)) = (defaults_pkg, defaults_index)
                && let Some(pd_idx) = di.find_export(&proj_path)
            {
                (
                    dp,
                    di,
                    read_fields_for_export_idx(dp, di, Some(dp), Some(di), pd_idx, typer),
                )
            } else {
                (fm_pkg, fm_index, MergedProps::default())
            };
            let raw_speed = prop_init_constant(&pd_fields, "SpeedFormula")
                .filter(|&s| s > 0.0)
                .unwrap_or(DEFAULT_ROCKET_SPEED_UU_S);
            profile.speed_uu_s = raw_speed * speed_mult;
            // Apply GravityScaling when PhysicsMode == PHYS_Falling (SplatBall, Dahl Grenade, Jakobs Cannonball,
            // Alien Bandit Plasma); standard PHYS_Projectile rockets do not fall (`WEAPON_PROJECTILES.md:61`).
            profile.gravity_scale = projectile_physics_gravity_scale(&pd_fields);
            if let Some(life) = prop_f64(&pd_fields, "MaxLifespan")
                && life > 0.0
            {
                profile.max_lifetime_s = life;
            }
            let pd_dt = prop_object_path(pd_pkg, pd_index, &pd_fields, "DefaultDamageTypeDefinition")
                .or_else(|| fm_damage_type.clone());
            if profile.element == DamageElement::Normal
                && let Some(ref dt) = pd_dt
            {
                let (_, elem) = read_falloff_and_element(
                    pd_pkg,
                    pd_index,
                    defaults_pkg,
                    defaults_index,
                    Some(dt.as_str()),
                    DamageElement::Explosive,
                    typer,
                );
                profile.element = elem;
            }

            let beh_owner = prop_object_path_cow(pd_pkg, pd_index, &pd_fields, "BehaviorProviderDefinition")
                .unwrap_or(Cow::Borrowed(proj_path.as_str()));
            let bounce_count = pd_index.count_child_exports_by_class(&beh_owner, "ProjectileBehavior_Bounce");
            if bounce_count > 0 {
                let b = u8::try_from(bounce_count).unwrap_or(u8::MAX);
                profile.max_bounces = profile.max_bounces.saturating_add(b);
            }
            let explodes = pd_index.find_child_exports_by_class(&beh_owner, "Behavior_Explode");
            if let Some(exp_path) = explodes.first() {
                let fallback_elem = if profile.element == DamageElement::Normal {
                    DamageElement::Explosive
                } else {
                    profile.element
                };
                profile.impact_splash = Some(extract_splash_from_explode_behavior(
                    pd_pkg,
                    pd_index,
                    defaults_pkg,
                    defaults_index,
                    exp_path,
                    pd_dt.as_deref(),
                    fallback_elem,
                    query.card_damage,
                    typer,
                ));
            }
        } else {
            // Light bullet / hitscan / beam speed (`WEAPON_PROJECTILES.md:58`).
            let default_speed = match profile.fire_kind {
                WeaponFireKind::LightBullet => DEFAULT_LIGHT_BULLET_SPEED_UU_S,
                WeaponFireKind::RocketProjectile => DEFAULT_ROCKET_SPEED_UU_S,
                WeaponFireKind::InstantHit | WeaponFireKind::Beam => 0.0,
            };
            let raw_speed = prop_f64(&fm_fields, "Speed")
                .filter(|&s| s.is_finite() && s > 0.0)
                .unwrap_or(default_speed);
            if matches!(profile.fire_kind, WeaponFireKind::LightBullet | WeaponFireKind::RocketProjectile) {
                let scaled = raw_speed * speed_mult;
                profile.speed_uu_s = if scaled.is_finite() && scaled > 0.0 {
                    scaled
                } else {
                    default_speed
                };
            }
            // Light bullets do not fall (`WEAPON_PROJECTILES.md:58`); arcing bullets use `acceleration_uu_s2`.
            profile.gravity_scale = 0.0;

            // Firing-mode own Behavior_Explode (Torgue gyrojets, Maliwan elemental pistols; `WEAPON_PROJECTILES.md:78`).
            let explodes = fm_index.find_child_exports_by_class(&fm_path, "Behavior_Explode");
            if let Some(exp_path) = explodes.first() {
                let override_dt = prop_object_path_cow(fm_pkg, fm_index, &fm_fields, "ExplosionOverrideDefinition")
                    .and_then(|coll| {
                        resolve_override_explosion_damage_type(
                            fm_pkg,
                            fm_index,
                            defaults_pkg,
                            defaults_index,
                            &coll,
                            profile.element,
                            typer,
                        )
                    });
                let dt_path = override_dt.or_else(|| fm_damage_type.clone());
                let fallback_elem = if profile.element == DamageElement::Normal {
                    DamageElement::Explosive
                } else {
                    profile.element
                };
                profile.impact_splash = Some(extract_splash_from_explode_behavior(
                    fm_pkg,
                    fm_index,
                    defaults_pkg,
                    defaults_index,
                    exp_path,
                    dt_path.as_deref(),
                    fallback_elem,
                    query.card_damage,
                    typer,
                ));
            }
        }
    }

    // 3. Status effect attachment when the weapon carries an elemental status channel.
    if profile.element.has_status_effect() && (query.status_chance > 0.0 || query.status_dps > 0.0) {
        let duration_s = if query.status_duration_s.is_finite() && query.status_duration_s > 0.0 {
            query.status_duration_s
        } else if profile.element == DamageElement::Slag {
            // Live slag duration is 8.0 s (`WEAPON_PROJECTILES.md` section 4, UNVERIFIED in cooked recipe).
            8.0
        } else {
            0.0
        };
        if duration_s > 0.0 {
            profile.status = Some(StatusEffectSpec {
                element: profile.element,
                dps: if query.status_dps.is_finite() && query.status_dps >= 0.0 {
                    query.status_dps
                } else {
                    0.0
                },
                duration_s,
                base_chance: if query.status_chance.is_finite() {
                    query.status_chance.clamp(0.0, 1.0)
                } else {
                    0.0
                },
            });
        }
    }

    profile
}

// ---------------------------------------------------------------------------------------------------------------
// DefStore + ObjectSpace extraction convenience wrapper
// ---------------------------------------------------------------------------------------------------------------

fn space_read_prop<'a>(space: &'a ObjectSpace, obj: ObjRef, name: &str) -> Option<&'a Value> {
    let class = space.heap.get(obj).ok()?.class;
    let p = space.prop(class, name)?;
    space.read(obj, PropAddr::scalar(p)).ok()
}

fn space_read_f64(space: &ObjectSpace, obj: ObjRef, name: &str) -> Option<f64> {
    match space_read_prop(space, obj, name)? {
        Value::Float(f) if f.is_finite() => Some(f64::from(*f)),
        Value::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn space_read_i32(space: &ObjectSpace, obj: ObjRef, name: &str) -> Option<i32> {
    match space_read_prop(space, obj, name)? {
        Value::Int(i) => Some(*i),
        Value::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn space_read_bool(space: &ObjectSpace, obj: ObjRef, name: &str) -> Option<bool> {
    match space_read_prop(space, obj, name)? {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

fn space_read_obj(space: &ObjectSpace, obj: ObjRef, name: &str) -> Option<ObjRef> {
    match space_read_prop(space, obj, name)? {
        Value::Object(o) => *o,
        _ => None,
    }
}

fn space_struct_field<'a>(space: &'a ObjectSpace, val: &'a Value, name: &str) -> Option<&'a Value> {
    let s = val.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let id = space.names.find(name)?;
    let (idx, _) = layout.field(id)?;
    s.fields.get(usize::try_from(idx).ok()?)
}

fn space_struct_f64(space: &ObjectSpace, val: &Value, name: &str) -> Option<f64> {
    match space_struct_field(space, val, name)? {
        Value::Float(f) if f.is_finite() => Some(f64::from(*f)),
        Value::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn space_struct_i32(space: &ObjectSpace, val: &Value, name: &str) -> Option<i32> {
    match space_struct_field(space, val, name)? {
        Value::Int(i) => Some(*i),
        Value::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn space_struct_init_const(space: &ObjectSpace, val: &Value) -> Option<f64> {
    if val.as_struct().is_some() {
        let base = space_struct_f64(space, val, "BaseValueConstant").unwrap_or(0.0);
        let scale = space_struct_f64(space, val, "BaseValueScaleConstant").unwrap_or(1.0);
        let prod = base * scale;
        return prod.is_finite().then_some(prod);
    }
    match val {
        Value::Float(f) if f.is_finite() => Some(f64::from(*f)),
        Value::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn space_load_opt(defs: &mut DefStore, space: &mut ObjectSpace, path: Option<&str>) -> Option<ObjRef> {
    let p = path.filter(|s| !s.is_empty())?;
    let parsed = ObjectPath::parse(p).ok()?;
    defs.find(space, &parsed).ok().flatten()
}

/// Extracts a [`WeaponFiringProfile`] from loaded objects in a [`DefStore`] + [`ObjectSpace`], falling back cleanly to
/// [`WeaponFiringProfile::default_hitscan()`] when any object or optional property is absent or fails to load.
///
/// Scope note: reads `WeaponTypeDefinition`, barrel spin-up, `FiringModeDefinition` (`FireType`, `Speed`,
/// `AirFriction`, `Lifetime`, `TraceExtent`, `FiringPatternLines`, `NumRicochets`), `ProjectileDefinition`
/// (`SpeedFormula`, `MaxLifespan`), and `ZoomedAutomaticBurstCount`. Child-export `Behavior_Explode` splash,
/// `ExplosionOverrideDefinition`, `ProjectileBehavior_Bounce`, and Tediore throw behaviors are extracted by
/// [`extract_firing_profile_from_package_objects`].
pub fn extract_firing_profile_from_defs(
    defs: &mut DefStore,
    space: &mut ObjectSpace,
    query: &WeaponPackageQuery<'_>,
) -> WeaponFiringProfile {
    let mut profile = WeaponFiringProfile::default_hitscan();
    if let Some(mfr) = query.manufacturer {
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr);
    } else if !query.weapon_type.is_empty() {
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(query.weapon_type);
    }
    if let Some(elem) = query.element_hint {
        profile.element = elem;
    }

    let wt_obj = space_load_opt(defs, space, Some(query.weapon_type));
    let barrel_obj = space_load_opt(defs, space, query.barrel_part);
    let elem_obj = space_load_opt(defs, space, query.elemental_part);

    let mfr_token = infer_manufacturer_token(query);
    if let Some(wt) = wt_obj {
        if let Some(range) = space_read_f64(space, wt, "Range")
            && range > 0.0
        {
            profile.max_range_uu = range;
        }
        if let Some(rcp) = space_read_f64(space, wt, "ReloadCompletePercent")
            && rcp > 0.0
            && rcp <= 1.0
        {
            profile.reload_complete_percent = rcp;
        }
        if let Some(zrec) = space_read_f64(space, wt, "ZoomedRecoilAnimScale")
            && zrec >= 0.0
        {
            profile.zoomed_recoil_anim_scale = zrec.clamp(0.0, 2.0);
        } else if mfr_token == Some("maliwan") {
            profile.zoomed_recoil_anim_scale = 0.9;
        }
        if space_read_bool(space, wt, "bAlternativeKickEnabled").unwrap_or(false) {
            profile.quirks.hyperion_reverse_recoil = true;
        }
        profile.quirks.jakobs_semi_auto = mfr_token == Some("jakobs");
        if let Some(zoom_burst) = space_read_i32(space, wt, "ZoomedAutomaticBurstCount")
            && zoom_burst > 1
        {
            profile.quirks.dahl_ads_burst_count = zoom_burst;
        }
    }

    if let Some(barrel) = barrel_obj
        && space_read_bool(space, barrel, "bIsSpinningEnabled").unwrap_or(false)
    {
        let spin_mode_ok = wt_obj
            .and_then(|wt| space_read_i32(space, wt, "BarrelSpinMode"))
            == Some(1); // BSM_SpinUpToFullFireRate == 1 (NATIVE_WEAPON_FIRING.md 1.5)
        if spin_mode_ok {
            let start_mult = space_read_f64(space, barrel, "StartingSpinUpFireIntervalMultiplier")
                .unwrap_or(1.0)
                .max(1.0);
            let up_dur = space_read_prop(space, barrel, "SpinUpDuration")
                .and_then(|v| space_struct_init_const(space, v))
                .unwrap_or(0.0)
                .max(0.0);
            let down_dur = space_read_prop(space, barrel, "SpinDownDuration")
                .and_then(|v| space_struct_init_const(space, v))
                .unwrap_or(0.0)
                .max(0.0);
            profile.spin_up = SpinUpSpec {
                spins_up_to_full_rate: true,
                start_multiplier: start_mult,
                spin_up_duration: up_dur,
                spin_down_duration: down_dur,
            };
        }
    }

    // Firing mode: Barrel -> Elemental -> WeaponType.
    let fm_ref = barrel_obj
        .and_then(|b| space_read_obj(space, b, "CustomFiringModeDefinition"))
        .or_else(|| elem_obj.and_then(|e| space_read_obj(space, e, "CustomFiringModeDefinition")))
        .or_else(|| wt_obj.and_then(|w| space_read_obj(space, w, "DefaultFiringModeDefinition")))
        .or_else(|| wt_obj.and_then(|w| space_read_obj(space, w, "FiringModeDefinition")));

    let speed_mult = query.effective_speed_multiplier();

    if let Some(fm) = fm_ref
        && defs.ensure_loaded(space, fm).is_ok()
    {
        let proj_ref = space_read_obj(space, fm, "ProjectileDefinition");
        let fire_type_byte = space_read_i32(space, fm, "FireType");
        profile.fire_kind = if proj_ref.is_some() {
            WeaponFireKind::RocketProjectile
        } else {
            match fire_type_byte {
                // Omitted FireType defaults to EWWFT_Bullet (0) in UE3.
                None | Some(0) => WeaponFireKind::LightBullet,
                Some(1) => WeaponFireKind::Beam,
                Some(2) => WeaponFireKind::RocketProjectile,
                Some(3) => WeaponFireKind::InstantHit,
                _ => WeaponFireKind::InstantHit,
            }
        };
        if let Some(af) = space_read_f64(space, fm, "AirFriction") {
            profile.air_friction = af;
        }
        if let Some(acc_val) = space_read_prop(space, fm, "Acceleration") {
            profile.acceleration_uu_s2 = [
                space_struct_f64(space, acc_val, "X").unwrap_or(0.0),
                space_struct_f64(space, acc_val, "Y").unwrap_or(0.0),
                space_struct_f64(space, acc_val, "Z").unwrap_or(0.0),
            ];
        }
        if let Some(life) = space_read_f64(space, fm, "Lifetime")
            && life > 0.0
        {
            profile.max_lifetime_s = life;
        }
        if let Some(ext_val) = space_read_prop(space, fm, "TraceExtent") {
            let x = space_struct_f64(space, ext_val, "X").unwrap_or(0.0).abs();
            let y = space_struct_f64(space, ext_val, "Y").unwrap_or(0.0).abs();
            let z = space_struct_f64(space, ext_val, "Z").unwrap_or(0.0).abs();
            profile.trace_extent_uu = x.max(y).max(z);
        }

        // Pattern lines from ObjectSpace.
        if let Some(b) = space_read_bool(space, fm, "bFireRandomlyFromPattern") {
            profile.pattern.fire_randomly = b;
        }
        if let Some(b) = space_read_bool(space, fm, "bScalePatternByWeaponSpread") {
            profile.pattern.scale_by_spread = b;
        }
        if let Some(v) = space_read_f64(space, fm, "BasePatternSpread")
            && v > 0.0
        {
            profile.pattern.base_pattern_spread = v;
        }
        if let Some(v) = space_read_f64(space, fm, "MinPatternScale")
            && v >= 0.0
        {
            profile.pattern.min_pattern_scale = v;
        }
        if let Some(Value::Array(lines)) = space_read_prop(space, fm, "FiringPatternLines") {
            for line_val in lines.iter() {
                let sp = space_struct_field(space, line_val, "StartPoint");
                let ep = space_struct_field(space, line_val, "EndPoint");
                let start_pitch = sp.and_then(|v| space_struct_i32(space, v, "Pitch")).unwrap_or(0);
                let start_yaw = sp.and_then(|v| space_struct_i32(space, v, "Yaw")).unwrap_or(0);
                let end_pitch = ep.and_then(|v| space_struct_i32(space, v, "Pitch")).unwrap_or(start_pitch);
                let end_yaw = ep.and_then(|v| space_struct_i32(space, v, "Yaw")).unwrap_or(start_yaw);
                let start_only = space_struct_field(space, line_val, "bUseStartPointOnly")
                    .and_then(|v| match v {
                        Value::Bool(b) => Some(*b),
                        _ => None,
                    })
                    .unwrap_or(false);
                profile.pattern.lines.push(PatternLine {
                    start_pitch,
                    start_yaw,
                    end_pitch,
                    end_yaw,
                    start_only,
                });
            }
        }

        let base_ricochets = space_read_i32(space, fm, "NumRicochets").unwrap_or(0).max(0);
        let total_ricochets = base_ricochets.saturating_add(query.additional_ricochets.max(0));
        profile.max_bounces = u8::try_from(total_ricochets).unwrap_or(u8::MAX);

        if let Some(proj) = proj_ref
            && defs.ensure_loaded(space, proj).is_ok()
        {
            let raw_speed = space_read_prop(space, proj, "SpeedFormula")
                .and_then(|v| space_struct_init_const(space, v))
                .filter(|&s| s > 0.0)
                .unwrap_or(DEFAULT_ROCKET_SPEED_UU_S);
            profile.speed_uu_s = raw_speed * speed_mult;
            // EPhysics::PHYS_Falling == 2; standard weapon rockets use PHYS_Projectile (6) with 0 gravity.
            let phys_byte = space_read_i32(space, proj, "PhysicsMode")
                .or_else(|| space_read_i32(space, proj, "Physics"));
            profile.gravity_scale = if phys_byte == Some(2) {
                space_read_f64(space, proj, "GravityScaling")
                    .filter(|&g| g.is_finite() && g >= 0.0)
                    .unwrap_or(1.0)
            } else {
                0.0
            };
            if let Some(life) = space_read_f64(space, proj, "MaxLifespan")
                && life > 0.0
            {
                profile.max_lifetime_s = life;
            }
        } else if matches!(profile.fire_kind, WeaponFireKind::LightBullet | WeaponFireKind::RocketProjectile) {
            let default_speed = match profile.fire_kind {
                WeaponFireKind::RocketProjectile => DEFAULT_ROCKET_SPEED_UU_S,
                _ => DEFAULT_LIGHT_BULLET_SPEED_UU_S,
            };
            let raw_speed = space_read_f64(space, fm, "Speed")
                .filter(|&s| s.is_finite() && s > 0.0)
                .unwrap_or(default_speed);
            let scaled = raw_speed * speed_mult;
            profile.speed_uu_s = if scaled.is_finite() && scaled > 0.0 {
                scaled
            } else {
                default_speed
            };
        }
    }

    if profile.element.has_status_effect() && (query.status_chance > 0.0 || query.status_dps > 0.0) {
        let duration_s = if query.status_duration_s.is_finite() && query.status_duration_s > 0.0 {
            query.status_duration_s
        } else if profile.element == DamageElement::Slag {
            8.0
        } else {
            0.0
        };
        if duration_s > 0.0 {
            profile.status = Some(StatusEffectSpec {
                element: profile.element,
                dps: if query.status_dps.is_finite() && query.status_dps >= 0.0 {
                    query.status_dps
                } else {
                    0.0
                },
                duration_s,
                base_chance: if query.status_chance.is_finite() {
                    query.status_chance.clamp(0.0, 1.0)
                } else {
                    0.0
                },
            });
        }
    }

    profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use ow_package::testkit::{Export, PackageBuilder};

    fn tagged_struct(b: &mut PackageBuilder, fields: &[u8]) -> Vec<u8> {
        let mut out = fields.to_vec();
        out.extend_from_slice(&b.none());
        out
    }

    fn init_data_tag(b: &mut PackageBuilder, prop: &str, base_const: f32, scale_const: f32, attr_ref: i32) -> Vec<u8> {
        let mut inner = Vec::new();
        inner.extend_from_slice(&b.float_tag("BaseValueConstant", base_const));
        inner.extend_from_slice(&b.float_tag("BaseValueScaleConstant", scale_const));
        if attr_ref != 0 {
            inner.extend_from_slice(&b.object_tag("BaseValueAttribute", attr_ref));
        }
        let body = tagged_struct(b, &inner);
        b.struct_tag(prop, "AttributeInitializationData", &body)
    }

    fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        out.extend_from_slice(&pitch.to_le_bytes());
        out.extend_from_slice(&yaw.to_le_bytes());
        out.extend_from_slice(&roll.to_le_bytes());
        out
    }

    fn vector_bytes(x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut out = Vec::with_capacity(12);
        out.extend_from_slice(&x.to_le_bytes());
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&z.to_le_bytes());
        out
    }

    fn export_payload(b: &mut PackageBuilder, tags: &[u8]) -> Vec<u8> {
        let mut payload = vec![0u8; 4]; // 4-byte NetIndex prefix
        payload.extend_from_slice(tags);
        payload.extend_from_slice(&b.none());
        payload
    }

    fn build_pkg(name: &str, b: &mut PackageBuilder) -> Package {
        let raw = b.build();
        Package::from_bytes(PathBuf::from(format!("{name}.upk")), name.to_string(), &raw).unwrap()
    }

    #[test]
    fn default_hitscan_fallback_when_objects_missing() {
        let mut b = PackageBuilder::new_empty();
        let pkg = build_pkg("SyntheticEmpty", &mut b);
        let q = WeaponPackageQuery::new("Missing.WeaponType");
        let prof = extract_firing_profile_from_package_objects(&pkg, None, &q);
        assert_eq!(prof, WeaponFiringProfile::default_hitscan());
    }

    #[test]
    fn extracts_gyrojet_bullet_with_pattern_trace_extent_and_impact_splash() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_part = b.add_import("Core", "Class", 0, "WeaponPartDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_exp = b.add_import("Core", "Class", 0, "Behavior_Explode");
        let cls_dt = b.add_import("Core", "Class", 0, "WillowDamageTypeDefinition");
        let attr_dmg = b.add_import("Engine", "AttributeDefinition", 0, "WeaponDamage");

        // Export 1: DamageType
        let mut dt_tags = Vec::new();
        dt_tags.extend_from_slice(&b.float_tag("MaxDamageRadius", 0.3));
        dt_tags.extend_from_slice(&b.float_tag("MinDamageRadius", 0.9));
        dt_tags.extend_from_slice(&b.float_tag("MinDamagePercent", 0.6));
        dt_tags.extend_from_slice(&b.enum_tag("DamageType", "EDamageType", "DAMAGE_TYPE_Explosive"));
        let dt_payload = export_payload(&mut b, &dt_tags);
        let dt_ref = b.add_export_with(Export::new(cls_dt, "SynthExplosiveDmg", dt_payload));

        // Export 2: FiringModeDefinition (custom gyrojet with AirFriction -10, TraceExtent 24, PatternLines)
        let mut line_fields = Vec::new();
        let sp = rotator_bytes(100, -455, 0);
        let ep = rotator_bytes(100, 455, 0);
        line_fields.extend_from_slice(&b.struct_tag("StartPoint", "Rotator", &sp));
        line_fields.extend_from_slice(&b.struct_tag("EndPoint", "Rotator", &ep));
        line_fields.extend_from_slice(&b.bool_tag("bUseStartPointOnly", false));
        let line_body = tagged_struct(&mut b, &line_fields);

        let mut fm_tags = Vec::new();
        fm_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Bullet"));
        fm_tags.extend_from_slice(&b.float_tag("Speed", 800.0));
        fm_tags.extend_from_slice(&b.float_tag("AirFriction", -10.0));
        fm_tags.extend_from_slice(&b.float_tag("Lifetime", 4.0));
        fm_tags.extend_from_slice(&b.int_tag("NumRicochets", 1));
        let ext = vector_bytes(24.0, 12.0, 8.0);
        fm_tags.extend_from_slice(&b.struct_tag("TraceExtent", "Vector", &ext));
        fm_tags.extend_from_slice(&b.object_tag("DamageTypeDefinition", dt_ref));
        fm_tags.extend_from_slice(&b.bool_tag("bScalePatternByWeaponSpread", true));
        fm_tags.extend_from_slice(&b.float_tag("BasePatternSpread", 2.0));
        fm_tags.extend_from_slice(&b.float_tag("MinPatternScale", 0.5));
        fm_tags.extend_from_slice(&b.array_tag("FiringPatternLines", 1, &line_body));
        let fm_payload = export_payload(&mut b, &fm_tags);
        let fm_ref = b.add_export_with(Export::new(cls_fm, "SynthGyroMode", fm_payload));

        // Export 3: Behavior_Explode nested under FiringModeDefinition
        let mut exp_tags = Vec::new();
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 180.0, 1.0, 0));
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageFormula", 0.0, 0.85, attr_dmg));
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "MomentumFormula", 1500.0, 1.0, 0));
        exp_tags.extend_from_slice(&b.bool_tag("bDisableRadiusDamageFalloff", true));
        let exp_payload = export_payload(&mut b, &exp_tags);
        let mut exp_export = Export::new(cls_exp, "SynthGyroExplode", exp_payload);
        exp_export.outer = fm_ref;
        b.add_export_with(exp_export);

        // Export 4: Barrel part pointing to CustomFiringModeDefinition + spin-up
        let mut barrel_tags = Vec::new();
        barrel_tags.extend_from_slice(&b.object_tag("CustomFiringModeDefinition", fm_ref));
        barrel_tags.extend_from_slice(&b.bool_tag("bIsSpinningEnabled", true));
        barrel_tags.extend_from_slice(&b.float_tag("StartingSpinUpFireIntervalMultiplier", 2.5));
        barrel_tags.extend_from_slice(&init_data_tag(&mut b, "SpinUpDuration", 1.2, 1.0, 0));
        barrel_tags.extend_from_slice(&init_data_tag(&mut b, "SpinDownDuration", 0.8, 1.0, 0));
        let barrel_payload = export_payload(&mut b, &barrel_tags);
        b.add_export_with(Export::new(cls_part, "SynthSpinBarrel", barrel_payload));

        // Export 5: WeaponTypeDefinition
        let mut wt_tags = Vec::new();
        wt_tags.extend_from_slice(&b.float_tag("Range", 12_000.0));
        wt_tags.extend_from_slice(&b.enum_tag("BarrelSpinMode", "EBarrelSpinMode", "BSM_SpinUpToFullFireRate"));
        let wt_payload = export_payload(&mut b, &wt_tags);
        b.add_export_with(Export::new(cls_wt, "SynthTorgueAR", wt_payload));

        let pkg = build_pkg("SynthGyro", &mut b);
        let mut q = WeaponPackageQuery::new("SynthGyro.SynthTorgueAR");
        q.barrel_part = Some("SynthGyro.SynthSpinBarrel");
        q.speed_multiplier = 1.5;
        q.additional_ricochets = 2;

        let prof = extract_firing_profile_from_package_objects(&pkg, None, &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof.speed_uu_s - 1200.0).abs() < 1e-6);
        assert!((prof.air_friction - (-10.0)).abs() < 1e-6);
        assert!((prof.gravity_scale - 0.0).abs() < 1e-6);
        assert!((prof.trace_extent_uu - 24.0).abs() < 1e-6);
        assert!((prof.max_range_uu - 12_000.0).abs() < 1e-6);
        assert!((prof.max_lifetime_s - 4.0).abs() < 1e-6);
        assert_eq!(prof.max_bounces, 3);
        assert_eq!(prof.element, DamageElement::Explosive);
        assert_eq!(prof.pattern.lines.len(), 1);
        assert_eq!(prof.pattern.lines[0].start_yaw, -455);
        assert_eq!(prof.pattern.lines[0].end_yaw, 455);
        assert!(prof.pattern.scale_by_spread);
        assert!((prof.pattern.base_pattern_spread - 2.0).abs() < 1e-6);
        assert!((prof.pattern.min_pattern_scale - 0.5).abs() < 1e-6);

        assert!(prof.spin_up.spins_up_to_full_rate);
        assert!((prof.spin_up.start_multiplier - 2.5).abs() < 1e-6);
        assert!((prof.spin_up.spin_up_duration - 1.2).abs() < 1e-6);
        assert!((prof.spin_up.spin_down_duration - 0.8).abs() < 1e-6);

        let splash = prof.impact_splash.expect("gyrojet splash expected");
        assert!((splash.radius - 180.0).abs() < 1e-6);
        assert!((splash.damage_scale - 0.85).abs() < 1e-6);
        assert!(splash.full_damage);
        assert!((splash.momentum - 1500.0).abs() < 1e-6);
        assert_eq!(splash.element, DamageElement::Explosive);
        assert!((splash.falloff.max_damage_radius - 0.3).abs() < 1e-6);
        assert!((splash.falloff.min_damage_radius - 0.9).abs() < 1e-6);
        assert!((splash.falloff.min_damage_percent - 0.6).abs() < 1e-6);
    }

    #[test]
    fn extracts_rocket_projectile_and_tediore_throw_behavior() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_pd = b.add_import("Core", "Class", 0, "ProjectileDefinition");
        let cls_bp = b.add_import("Core", "Class", 0, "BehaviorProviderDefinition");
        let cls_exp = b.add_import("Core", "Class", 0, "Behavior_Explode");
        let cls_spawn = b.add_import("Core", "Class", 0, "Behavior_SpawnProjectile");
        let cls_bounce = b.add_import("Core", "Class", 0, "ProjectileBehavior_Bounce");

        // Rocket ProjectileDefinition + Behavior_Explode (radius 0 -> 256) + 2 bounce behaviors
        let bp_payload = export_payload(&mut b, &[]);
        let bp_ref = b.add_export_with(Export::new(cls_bp, "RocketBehaviors", bp_payload));

        let mut exp_tags = Vec::new();
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 0.0, 1.0, 0));
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "MomentumFormula", 10_000.0, 1.0, 0));
        exp_tags.extend_from_slice(&b.bool_tag("bDisableRadiusDamageFalloff", false));
        let exp_payload = export_payload(&mut b, &exp_tags);
        let mut exp_export = Export::new(cls_exp, "RocketExplode", exp_payload);
        exp_export.outer = bp_ref;
        b.add_export_with(exp_export);

        for name in ["BounceA", "BounceB"] {
            let p = export_payload(&mut b, &[]);
            let mut ex = Export::new(cls_bounce, name, p);
            ex.outer = bp_ref;
            b.add_export_with(ex);
        }

        let mut pd_tags = Vec::new();
        pd_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 3000.0, 1.0, 0));
        pd_tags.extend_from_slice(&b.float_tag("GravityScaling", 1.0));
        pd_tags.extend_from_slice(&b.float_tag("MaxLifespan", 8.0));
        pd_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", bp_ref));
        let pd_payload = export_payload(&mut b, &pd_tags);
        let pd_ref = b.add_export_with(Export::new(cls_pd, "SynthRocketProj", pd_payload));

        let mut fm_tags = Vec::new();
        fm_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Rocket"));
        fm_tags.extend_from_slice(&b.object_tag("ProjectileDefinition", pd_ref));
        let fm_payload = export_payload(&mut b, &fm_tags);
        let fm_ref = b.add_export_with(Export::new(cls_fm, "SynthRocketFM", fm_payload));

        // Tediore throw ProjectileDefinition & WeaponType BehaviorProviderDefinition
        let mut t_pd_tags = Vec::new();
        t_pd_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 1400.0, 1.0, 0));
        t_pd_tags.extend_from_slice(&b.float_tag("GravityScaling", 0.85));
        let t_pd_payload = export_payload(&mut b, &t_pd_tags);
        let t_pd_ref = b.add_export_with(Export::new(cls_pd, "SynthThrowProj", t_pd_payload));

        let wt_bp_payload = export_payload(&mut b, &[]);
        let wt_bp_ref = b.add_export_with(Export::new(cls_bp, "WtBehaviors", wt_bp_payload));

        let mut sp_tags = Vec::new();
        sp_tags.extend_from_slice(&b.object_tag("ProjectileDefinition", t_pd_ref));
        let sp_payload = export_payload(&mut b, &sp_tags);
        let mut sp_ex = Export::new(cls_spawn, "ThrowSpawn", sp_payload);
        sp_ex.outer = wt_bp_ref;
        b.add_export_with(sp_ex);

        let mut wt_tags = Vec::new();
        wt_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_ref));
        wt_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", wt_bp_ref));
        let wt_payload = export_payload(&mut b, &wt_tags);
        b.add_export_with(Export::new(cls_wt, "SynthTedioreRL", wt_payload));

        let pkg = build_pkg("SynthRocket", &mut b);
        let mut q = WeaponPackageQuery::new("SynthRocket.SynthTedioreRL");
        q.speed_multiplier = 2.6;

        let prof = extract_firing_profile_from_package_objects(&pkg, None, &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::RocketProjectile);
        assert!((prof.speed_uu_s - 7800.0).abs() < 1e-6); // 3000 * 2.6 = 7800 (WEAPON_PROJECTILES.md:60)
        assert!((prof.gravity_scale - 0.0).abs() < 1e-6); // rockets do not fall (WEAPON_PROJECTILES.md:61)
        assert!((prof.max_lifetime_s - 8.0).abs() < 1e-6);
        assert_eq!(prof.max_bounces, 2);

        let splash = prof.impact_splash.expect("rocket splash expected");
        assert!((splash.radius - 256.0).abs() < 1e-6); // radius 0 -> 256
        assert!(!splash.full_damage);
        assert!((splash.momentum - 10_000.0).abs() < 1e-6);

        assert!(prof.quirks.tediore_reload_throw.enabled);
        assert!((prof.quirks.tediore_reload_throw.speed - 1400.0).abs() < 1e-6);
        assert!((prof.quirks.tediore_reload_throw.gravity_scale - 0.85).abs() < 1e-6);
    }

    #[test]
    fn extracts_maliwan_override_explosion_by_element() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_exp = b.add_import("Core", "Class", 0, "Behavior_Explode");
        let cls_coll = b.add_import("Core", "Class", 0, "ExplosionCollectionDefinition");
        let cls_expr = b.add_import("Core", "Class", 0, "AttributeExpressionEvaluator");
        let cls_edef = b.add_import("Core", "Class", 0, "ExplosionDefinition");
        let cls_dt = b.add_import("Core", "Class", 0, "WillowDamageTypeDefinition");
        let attr_shock = b.add_import("Engine", "AttributeDefinition", 0, "WeaponDamage_Is_Shock");
        let attr_dmg = b.add_import("Engine", "AttributeDefinition", 0, "WeaponDamage");

        let mut dt_tags = Vec::new();
        dt_tags.extend_from_slice(&b.float_tag("MaxDamageRadius", 0.25));
        dt_tags.extend_from_slice(&b.float_tag("MinDamageRadius", 0.85));
        dt_tags.extend_from_slice(&b.float_tag("MinDamagePercent", 0.3));
        let dt_payload = export_payload(&mut b, &dt_tags);
        let dt_ref = b.add_export_with(Export::new(cls_dt, "DmgType_Shock_Impact", dt_payload));

        let mut edef_tags = Vec::new();
        edef_tags.extend_from_slice(&b.object_tag("DamageTypeDef", dt_ref));
        let edef_payload = export_payload(&mut b, &edef_tags);
        let edef_ref = b.add_export_with(Export::new(cls_edef, "Explosion_ShockMaster", edef_payload));

        let mut expr_tags = Vec::new();
        expr_tags.extend_from_slice(&b.object_tag("AttributeOperand1", attr_shock));
        let expr_payload = export_payload(&mut b, &expr_tags);
        let expr_ref = b.add_export_with(Export::new(cls_expr, "IsShockExpr", expr_payload));

        let mut entry_fields = Vec::new();
        entry_fields.extend_from_slice(&b.object_tag("Expression", expr_ref));
        entry_fields.extend_from_slice(&b.object_tag("Explosion", edef_ref));
        let entry_body = tagged_struct(&mut b, &entry_fields);
        let mut coll_tags = Vec::new();
        coll_tags.extend_from_slice(&b.array_tag("Explosions", 1, &entry_body));
        let coll_payload = export_payload(&mut b, &coll_tags);
        let coll_ref = b.add_export_with(Export::new(cls_coll, "Default_Elemental_Explosions", coll_payload));

        let mut fm_tags = Vec::new();
        fm_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Bullet"));
        fm_tags.extend_from_slice(&b.float_tag("Speed", 21_500.0));
        fm_tags.extend_from_slice(&b.object_tag("ExplosionOverrideDefinition", coll_ref));
        let fm_payload = export_payload(&mut b, &fm_tags);
        let fm_ref = b.add_export_with(Export::new(cls_fm, "Bullet_Pistol_Maliwan", fm_payload));

        let mut exp_tags = Vec::new();
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 106.0, 1.0, 0));
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageFormula", 0.0, 0.8, attr_dmg));
        exp_tags.extend_from_slice(&init_data_tag(&mut b, "MomentumFormula", 1000.0, 1.0, 0));
        exp_tags.extend_from_slice(&b.bool_tag("bDisableRadiusDamageFalloff", true));
        let exp_payload = export_payload(&mut b, &exp_tags);
        let mut exp_ex = Export::new(cls_exp, "MaliwanImpactExplode", exp_payload);
        exp_ex.outer = fm_ref;
        b.add_export_with(exp_ex);

        let mut wt_tags = Vec::new();
        wt_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_ref));
        let wt_payload = export_payload(&mut b, &wt_tags);
        b.add_export_with(Export::new(cls_wt, "WeaponType_Maliwan_Pistol", wt_payload));

        let pkg = build_pkg("SynthMaliwan", &mut b);
        let mut q = WeaponPackageQuery::new("SynthMaliwan.WeaponType_Maliwan_Pistol");
        q.element_hint = Some(DamageElement::Shock);
        q.status_dps = 18.5;
        q.status_duration_s = 2.0;
        q.status_chance = 0.117;

        let prof = extract_firing_profile_from_package_objects(&pkg, None, &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof.speed_uu_s - 21_500.0).abs() < 1e-6);
        let splash = prof.impact_splash.expect("maliwan splash expected");
        assert!((splash.radius - 106.0).abs() < 1e-6);
        assert!((splash.damage_scale - 0.8).abs() < 1e-6);
        assert!(splash.full_damage);
        assert_eq!(splash.element, DamageElement::Shock);
        assert!((splash.falloff.max_damage_radius - 0.25).abs() < 1e-6);
        let st = prof.status.expect("shock status expected");
        assert_eq!(st.element, DamageElement::Shock);
        assert!((st.dps - 18.5).abs() < 1e-6);
        assert!((st.duration_s - 2.0).abs() < 1e-6);
        assert!((st.base_chance - 0.117).abs() < 1e-6);
    }

    #[test]
    fn damage_element_amp_matches_token_only_and_defs_fallback_is_safe() {
        assert_eq!(DamageElement::from_str_lossy("DamageType_Amp"), DamageElement::Slag);
        assert_eq!(DamageElement::from_str_lossy("GD_Swamp_Camp_Sample"), DamageElement::Normal);
        assert_eq!(DamageElement::from_str_lossy("DAMAGE_TYPE_Normal"), DamageElement::Normal);

        // DefStore extractor falls back cleanly on missing objects while preserving manufacturer quirks & hints.
        let mut defs = DefStore::new(
            ow_package::PackageStore::default(),
            ow_defs::identity::IdentityPolicy::default(),
            ow_core::ParityMode::Off,
        );
        let mut space = ObjectSpace::new();
        let mut q = WeaponPackageQuery::new("Missing.WeaponType");
        q.manufacturer = Some("Dahl");
        q.element_hint = Some(DamageElement::Corrosive);
        let prof = extract_firing_profile_from_defs(&mut defs, &mut space, &q);
        assert_eq!(prof.fire_kind, WeaponFireKind::InstantHit);
        assert_eq!(prof.element, DamageElement::Corrosive);
        assert_eq!(prof.quirks.dahl_ads_burst_count, 3);
    }

    fn attr_effect_body(
        b: &mut PackageBuilder,
        attr_ref: i32,
        mod_type: Option<&str>,
        base_const: f32,
        scale_const: f32,
        val_attr_ref: i32,
    ) -> Vec<u8> {
        let mut fields = Vec::new();
        fields.extend_from_slice(&b.object_tag("AttributeToModify", attr_ref));
        if let Some(mt) = mod_type {
            fields.extend_from_slice(&b.enum_tag("ModifierType", "EModifierType", mt));
        }
        fields.extend_from_slice(&init_data_tag(b, "BaseModifierValue", base_const, scale_const, val_attr_ref));
        tagged_struct(b, &fields)
    }

    fn slot_effect_body(
        b: &mut PackageBuilder,
        slot_name: &str,
        attr_ref: i32,
        mod_type: &str,
        base_const: f32,
        per_grade: f32,
    ) -> Vec<u8> {
        let mut fields = Vec::new();
        fields.extend_from_slice(&b.name_tag("SlotName", slot_name));
        fields.extend_from_slice(&b.bool_tag("bExternalSlot", false));
        fields.extend_from_slice(&b.object_tag("AttributeToModify", attr_ref));
        fields.extend_from_slice(&b.enum_tag("ModifierType", "EModifierType", mod_type));
        fields.extend_from_slice(&init_data_tag(b, "BaseModifierValue", base_const, 1.0, 0));
        fields.extend_from_slice(&init_data_tag(b, "PerGradeUpgrade", per_grade, 1.0, 0));
        tagged_struct(b, &fields)
    }

    fn slot_upgrade_body(b: &mut PackageBuilder, slot_name: &str, grade_inc: i32, activate: bool) -> Vec<u8> {
        let mut fields = Vec::new();
        fields.extend_from_slice(&b.name_tag("SlotName", slot_name));
        fields.extend_from_slice(&b.int_tag("GradeIncrease", grade_inc));
        fields.extend_from_slice(&b.bool_tag("bActivateSlot", activate));
        tagged_struct(b, &fields)
    }

    #[test]
    fn omitted_fire_type_defaults_to_light_bullet() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");

        // Omitted FireType (UE3 default EWWFT_Bullet = 0) with cooked Speed = 21500.
        let fm_omitted_tags = b.float_tag("Speed", 21_500.0);
        let fm_omitted_payload = export_payload(&mut b, &fm_omitted_tags);
        let fm_omitted_ref = b.add_export_with(Export::new(cls_fm, "SynthOmittedFireTypeFM", fm_omitted_payload));

        // Explicit EWWFT_HitScan stays InstantHit with speed 0.
        let mut fm_hitscan_tags = Vec::new();
        fm_hitscan_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_HitScan"));
        fm_hitscan_tags.extend_from_slice(&b.float_tag("Speed", 21_500.0));
        let fm_hitscan_payload = export_payload(&mut b, &fm_hitscan_tags);
        let fm_hitscan_ref = b.add_export_with(Export::new(cls_fm, "SynthHitScanFM", fm_hitscan_payload));

        let wt_bullet_tags = b.object_tag("DefaultFiringModeDefinition", fm_omitted_ref);
        let wt_bullet_payload = export_payload(&mut b, &wt_bullet_tags);
        b.add_export_with(Export::new(cls_wt, "SynthPistolBulletWT", wt_bullet_payload));

        let wt_hitscan_tags = b.object_tag("DefaultFiringModeDefinition", fm_hitscan_ref);
        let wt_hitscan_payload = export_payload(&mut b, &wt_hitscan_tags);
        b.add_export_with(Export::new(cls_wt, "SynthHitScanWT", wt_hitscan_payload));

        let wt_nofm_payload = export_payload(&mut b, &[]);
        b.add_export_with(Export::new(cls_wt, "SynthNoFmWT", wt_nofm_payload));

        let pkg = build_pkg("SynthOmittedFT", &mut b);

        let prof_bullet =
            extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthOmittedFT.SynthPistolBulletWT"));
        assert_eq!(prof_bullet.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof_bullet.speed_uu_s - 21_500.0).abs() < 1e-6);

        let prof_hitscan =
            extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthOmittedFT.SynthHitScanWT"));
        assert_eq!(prof_hitscan.fire_kind, WeaponFireKind::InstantHit);
        assert!((prof_hitscan.speed_uu_s - 0.0).abs() < 1e-6);

        let prof_nofm =
            extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthOmittedFT.SynthNoFmWT"));
        assert_eq!(prof_nofm.fire_kind, WeaponFireKind::InstantHit);
    }

    #[test]
    fn projectile_speed_multiplier_applied_to_rockets_and_bullets() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_part = b.add_import("Core", "Class", 0, "WeaponPartDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_pd = b.add_import("Core", "Class", 0, "ProjectileDefinition");
        let attr_spd = b.add_import("Engine", "AttributeDefinition", 0, "WeaponProjectileSpeedMultiplier");

        // 1. Rocket Launcher: SpeedFormula = 3000, AttributeSlotEffects WeaponRocketSpeed (MT_Scale, +0.4/grade),
        //    equipped part activates WeaponRocketSpeed with GradeIncrease = 4 -> grade 5 -> (5-1)*0.4 = +1.6 -> 2.6x = 7800.
        let mut pd_tags = Vec::new();
        pd_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 3000.0, 1.0, 0));
        pd_tags.extend_from_slice(&b.enum_tag("PhysicsMode", "EPhysics", "PHYS_Projectile"));
        let pd_payload = export_payload(&mut b, &pd_tags);
        let pd_ref = b.add_export_with(Export::new(cls_pd, "SynthRocketPD", pd_payload));

        let mut fm_rl_tags = Vec::new();
        fm_rl_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Rocket"));
        fm_rl_tags.extend_from_slice(&b.object_tag("ProjectileDefinition", pd_ref));
        let fm_rl_payload = export_payload(&mut b, &fm_rl_tags);
        let fm_rl_ref = b.add_export_with(Export::new(cls_fm, "SynthRocketFM", fm_rl_payload));

        let slot_eff = slot_effect_body(&mut b, "WeaponRocketSpeed", attr_spd, "MT_Scale", 0.0, 0.4);
        let mut wt_rl_tags = Vec::new();
        wt_rl_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_rl_ref));
        wt_rl_tags.extend_from_slice(&b.array_tag("AttributeSlotEffects", 1, &slot_eff));
        let wt_rl_payload = export_payload(&mut b, &wt_rl_tags);
        b.add_export_with(Export::new(cls_wt, "WT_Bandit_Launcher", wt_rl_payload));

        let upg_p4 = slot_upgrade_body(&mut b, "WeaponRocketSpeed", 4, true);
        let part_p4_tags = b.array_tag("AttributeSlotUpgrades", 1, &upg_p4);
        let part_p4_payload = export_payload(&mut b, &part_p4_tags);
        b.add_export_with(Export::new(cls_part, "L_Exhaust_Maliwan", part_p4_payload));

        let upg_m4 = slot_upgrade_body(&mut b, "WeaponRocketSpeed", -4, true);
        let part_m4_tags = b.array_tag("AttributeSlotUpgrades", 1, &upg_m4);
        let part_m4_payload = export_payload(&mut b, &part_m4_tags);
        b.add_export_with(Export::new(cls_part, "L_Barrel_Torgue", part_m4_payload));

        // 2. Hyperion Pistol: Speed = 21500, WeaponAttributeEffects +0.60 PreAdd -> 1.6x -> 34400.
        let fm_pistol_tags = b.float_tag("Speed", 21_500.0);
        let fm_pistol_payload = export_payload(&mut b, &fm_pistol_tags);
        let fm_pistol_ref = b.add_export_with(Export::new(cls_fm, "SynthPistolFM", fm_pistol_payload));

        let hyp_eff = attr_effect_body(&mut b, attr_spd, Some("MT_PreAdd"), 0.60, 1.0, 0);
        let mut wt_hyp_tags = Vec::new();
        wt_hyp_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_pistol_ref));
        wt_hyp_tags.extend_from_slice(&b.array_tag("WeaponAttributeEffects", 1, &hyp_eff));
        let wt_hyp_payload = export_payload(&mut b, &wt_hyp_tags);
        b.add_export_with(Export::new(cls_wt, "WeaponType_Hyperion_Pistol", wt_hyp_payload));

        // 3. Maliwan SMG: Speed = 20000, WeaponAttributeEffects -0.20 PreAdd -> 0.8x -> 16000.
        let fm_smg_tags = b.float_tag("Speed", 20_000.0);
        let fm_smg_payload = export_payload(&mut b, &fm_smg_tags);
        let fm_smg_ref = b.add_export_with(Export::new(cls_fm, "SynthSmgFM", fm_smg_payload));

        let mal_eff = attr_effect_body(&mut b, attr_spd, Some("MT_PreAdd"), -0.20, 1.0, 0);
        let mut wt_mal_tags = Vec::new();
        wt_mal_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_smg_ref));
        wt_mal_tags.extend_from_slice(&b.array_tag("WeaponAttributeEffects", 1, &mal_eff));
        let wt_mal_payload = export_payload(&mut b, &wt_mal_tags);
        b.add_export_with(Export::new(cls_wt, "WT_SMG_Maliwan", wt_mal_payload));

        let pkg = build_pkg("SynthSpeedMult", &mut b);

        // Launcher with +4 WeaponRocketSpeed part -> 7800.0 uu/s.
        let mut q_rl = WeaponPackageQuery::new("SynthSpeedMult.WT_Bandit_Launcher");
        q_rl.extra_parts.push("SynthSpeedMult.L_Exhaust_Maliwan");
        let prof_rl = extract_firing_profile_from_package_objects(&pkg, None, &q_rl);
        assert_eq!(prof_rl.fire_kind, WeaponFireKind::RocketProjectile);
        assert!((prof_rl.speed_uu_s - 7800.0).abs() < 1e-2, "expected 7800, got {}", prof_rl.speed_uu_s);

        // Launcher with -4 WeaponRocketSpeed part -> 3000 / 2.6 = 1153.85 uu/s (split scale rule).
        let mut q_rl_slow = WeaponPackageQuery::new("SynthSpeedMult.WT_Bandit_Launcher");
        q_rl_slow.barrel_part = Some("SynthSpeedMult.L_Barrel_Torgue");
        let prof_rl_slow = extract_firing_profile_from_package_objects(&pkg, None, &q_rl_slow);
        assert!((prof_rl_slow.speed_uu_s - (3000.0 / 2.6)).abs() < 1e-1);

        // Hyperion Pistol -> 21500 * 1.6 = 34400.0 uu/s.
        let prof_hyp = extract_firing_profile_from_package_objects(
            &pkg,
            None,
            &WeaponPackageQuery::new("SynthSpeedMult.WeaponType_Hyperion_Pistol"),
        );
        assert_eq!(prof_hyp.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof_hyp.speed_uu_s - 34_400.0).abs() < 1e-1, "expected 34400, got {}", prof_hyp.speed_uu_s);

        // Maliwan SMG -> 20000 * 0.8 = 16000.0 uu/s.
        let prof_mal = extract_firing_profile_from_package_objects(
            &pkg,
            None,
            &WeaponPackageQuery::new("SynthSpeedMult.WT_SMG_Maliwan"),
        );
        assert_eq!(prof_mal.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof_mal.speed_uu_s - 16_000.0).abs() < 1e-1, "expected 16000, got {}", prof_mal.speed_uu_s);
    }

    #[test]
    fn dahl_zoom_attribute_effects_burst_counts() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_part = b.add_import("Core", "Class", 0, "WeaponPartDefinition");
        let attr_burst = b.add_import("Engine", "AttributeDefinition", 0, "WeaponAutomaticBurstCount");
        let attr_is_dahl = b.add_import("Engine", "AttributeDefinition", 0, "Weapon_Is_Dahl");

        // Dahl Pistol: AutomaticBurstCount=1, ZoomWeaponAttributeEffects +1 -> 2; +Dahl barrel (+2)->4; +Hornet (+3)->5.
        let z_pistol = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 1.0, 1.0, 0);
        let mut wt_dp_tags = Vec::new();
        wt_dp_tags.extend_from_slice(&b.int_tag("AutomaticBurstCount", 1));
        wt_dp_tags.extend_from_slice(&b.array_tag("ZoomWeaponAttributeEffects", 1, &z_pistol));
        let wt_dp_payload = export_payload(&mut b, &wt_dp_tags);
        b.add_export_with(Export::new(cls_wt, "WeaponType_Dahl_Pistol", wt_dp_payload));

        let z_pb_dahl = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 2.0, attr_is_dahl);
        let pb_dahl_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_pb_dahl);
        let pb_dahl_payload = export_payload(&mut b, &pb_dahl_tags);
        b.add_export_with(Export::new(cls_part, "Pistol_Barrel_Dahl", pb_dahl_payload));

        let z_pb_hornet = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 3.0, attr_is_dahl);
        let pb_hornet_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_pb_hornet);
        let pb_hornet_payload = export_payload(&mut b, &pb_hornet_tags);
        b.add_export_with(Export::new(cls_part, "Pistol_Barrel_Dahl_Hornet", pb_hornet_payload));

        // Dahl SMG: base 0, WT +3 -> 3; +Barrel (+1)->4; +Stock (+1)->5; +Emperor (+3)->6.
        let z_smg = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 3.0, 1.0, 0);
        let wt_ds_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_smg);
        let wt_ds_payload = export_payload(&mut b, &wt_ds_tags);
        b.add_export_with(Export::new(cls_wt, "WT_SMG_Dahl", wt_ds_payload));

        let z_sb_dahl = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 1.0, attr_is_dahl);
        let sb_dahl_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_sb_dahl);
        let sb_dahl_payload = export_payload(&mut b, &sb_dahl_tags);
        b.add_export_with(Export::new(cls_part, "SMG_Barrel_Dahl", sb_dahl_payload));

        let z_ss_dahl = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 1.0, attr_is_dahl);
        let ss_dahl_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_ss_dahl);
        let ss_dahl_payload = export_payload(&mut b, &ss_dahl_tags);
        b.add_export_with(Export::new(cls_part, "SMG_Stock_Dahl", ss_dahl_payload));

        let z_sb_emp = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 3.0, attr_is_dahl);
        let sb_emp_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_sb_emp);
        let sb_emp_payload = export_payload(&mut b, &sb_emp_tags);
        b.add_export_with(Export::new(cls_part, "SMG_Barrel_Dahl_Emperor", sb_emp_payload));

        // Dahl AR: base 0, WT +3 -> 3; +AR_Barrel_Dahl (+2)->5; Scorpio (+2 on base 0)->2.
        let z_ar = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 3.0, 1.0, 0);
        let wt_dar_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_ar);
        let wt_dar_payload = export_payload(&mut b, &wt_dar_tags);
        b.add_export_with(Export::new(cls_wt, "WT_Dahl_AssaultRifle", wt_dar_payload));

        let wt_bar_payload = export_payload(&mut b, &[]);
        b.add_export_with(Export::new(cls_wt, "WT_Bandit_AssaultRifle", wt_bar_payload));

        let z_ab_dahl = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 2.0, attr_is_dahl);
        let ab_dahl_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_ab_dahl);
        let ab_dahl_payload = export_payload(&mut b, &ab_dahl_tags);
        b.add_export_with(Export::new(cls_part, "AR_Barrel_Dahl", ab_dahl_payload));

        let z_ab_scorp = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 2.0, 1.0, 0);
        let ab_scorp_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_ab_scorp);
        let ab_scorp_payload = export_payload(&mut b, &ab_scorp_tags);
        b.add_export_with(Export::new(cls_part, "AR_Barrel_Jakobs_Scorpio", ab_scorp_payload));

        // Dahl Sniper: base 1, WT +2 -> 3; +SR_Barrel_Dahl (+2)->5; +SR_Stock_Dahl (+1)->6.
        let z_sr = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 2.0, 1.0, 0);
        let mut wt_dsr_tags = Vec::new();
        wt_dsr_tags.extend_from_slice(&b.int_tag("AutomaticBurstCount", 1));
        wt_dsr_tags.extend_from_slice(&b.array_tag("ZoomWeaponAttributeEffects", 1, &z_sr));
        let wt_dsr_payload = export_payload(&mut b, &wt_dsr_tags);
        b.add_export_with(Export::new(cls_wt, "WeaponType_Dahl_Sniper", wt_dsr_payload));

        let z_srb_dahl = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 2.0, attr_is_dahl);
        let srb_dahl_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_srb_dahl);
        let srb_dahl_payload = export_payload(&mut b, &srb_dahl_tags);
        b.add_export_with(Export::new(cls_part, "SR_Barrel_Dahl", srb_dahl_payload));

        let z_srs_dahl = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 0.0, 1.0, attr_is_dahl);
        let srs_dahl_tags = b.array_tag("ZoomWeaponAttributeEffects", 1, &z_srs_dahl);
        let srs_dahl_payload = export_payload(&mut b, &srs_dahl_tags);
        b.add_export_with(Export::new(cls_part, "SR_Stock_Dahl", srs_dahl_payload));

        // Jakobs Pistol (true semi-auto) & Maliwan SMG with VarB spinning body (omitted BarrelSpinMode -> no ramp).
        let wt_jp_tags = b.int_tag("AutomaticBurstCount", 1);
        let wt_jp_payload = export_payload(&mut b, &wt_jp_tags);
        b.add_export_with(Export::new(cls_wt, "WeaponType_Jakobs_Pistol", wt_jp_payload));

        let wt_ms_payload = export_payload(&mut b, &[]);
        b.add_export_with(Export::new(cls_wt, "WT_SMG_Maliwan", wt_ms_payload));
        let mb_tags = b.bool_tag("bIsSpinningEnabled", true);
        let mb_payload = export_payload(&mut b, &mb_tags);
        b.add_export_with(Export::new(cls_part, "SMG_Body_Maliwan_VarB", mb_payload));

        let pkg = build_pkg("SynthDahlZoom", &mut b);

        // Dahl Pistol: 2 / 4 / 5, never jakobs_semi_auto.
        let p_dp2 = extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthDahlZoom.WeaponType_Dahl_Pistol"));
        assert_eq!(p_dp2.quirks.dahl_ads_burst_count, 2);
        assert!(!p_dp2.quirks.jakobs_semi_auto);

        let mut q_dp4 = WeaponPackageQuery::new("SynthDahlZoom.WeaponType_Dahl_Pistol");
        q_dp4.barrel_part = Some("SynthDahlZoom.Pistol_Barrel_Dahl");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_dp4).quirks.dahl_ads_burst_count, 4);

        let mut q_dp5 = WeaponPackageQuery::new("SynthDahlZoom.WeaponType_Dahl_Pistol");
        q_dp5.barrel_part = Some("SynthDahlZoom.Pistol_Barrel_Dahl_Hornet");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_dp5).quirks.dahl_ads_burst_count, 5);

        // Dahl SMG: 3 / 4 / 5 / 6.
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthDahlZoom.WT_SMG_Dahl")).quirks.dahl_ads_burst_count, 3);
        let mut q_ds4 = WeaponPackageQuery::new("SynthDahlZoom.WT_SMG_Dahl");
        q_ds4.barrel_part = Some("SynthDahlZoom.SMG_Barrel_Dahl");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_ds4).quirks.dahl_ads_burst_count, 4);
        let mut q_ds5 = q_ds4.clone();
        q_ds5.extra_parts.push("SynthDahlZoom.SMG_Stock_Dahl");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_ds5).quirks.dahl_ads_burst_count, 5);
        let mut q_ds6 = WeaponPackageQuery::new("SynthDahlZoom.WT_SMG_Dahl");
        q_ds6.barrel_part = Some("SynthDahlZoom.SMG_Barrel_Dahl_Emperor");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_ds6).quirks.dahl_ads_burst_count, 6);

        // Dahl AR: 3 / 5 / 2 (Scorpio on base 0).
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthDahlZoom.WT_Dahl_AssaultRifle")).quirks.dahl_ads_burst_count, 3);
        let mut q_dar5 = WeaponPackageQuery::new("SynthDahlZoom.WT_Dahl_AssaultRifle");
        q_dar5.barrel_part = Some("SynthDahlZoom.AR_Barrel_Dahl");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_dar5).quirks.dahl_ads_burst_count, 5);
        let mut q_scorp2 = WeaponPackageQuery::new("SynthDahlZoom.WT_Bandit_AssaultRifle");
        q_scorp2.barrel_part = Some("SynthDahlZoom.AR_Barrel_Jakobs_Scorpio");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_scorp2).quirks.dahl_ads_burst_count, 2);

        // Dahl Sniper: 3 / 5 / 6, never jakobs_semi_auto.
        let p_sr3 = extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthDahlZoom.WeaponType_Dahl_Sniper"));
        assert_eq!(p_sr3.quirks.dahl_ads_burst_count, 3);
        assert!(!p_sr3.quirks.jakobs_semi_auto);
        let mut q_sr5 = WeaponPackageQuery::new("SynthDahlZoom.WeaponType_Dahl_Sniper");
        q_sr5.barrel_part = Some("SynthDahlZoom.SR_Barrel_Dahl");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_sr5).quirks.dahl_ads_burst_count, 5);
        let mut q_sr6 = q_sr5.clone();
        q_sr6.extra_parts.push("SynthDahlZoom.SR_Stock_Dahl");
        assert_eq!(extract_firing_profile_from_package_objects(&pkg, None, &q_sr6).quirks.dahl_ads_burst_count, 6);

        // Jakobs Pistol IS jakobs_semi_auto.
        assert!(extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthDahlZoom.WeaponType_Jakobs_Pistol")).quirks.jakobs_semi_auto);

        // Maliwan SMG with VarB spinning body has omitted BarrelSpinMode -> no fire-rate spin-up ramp.
        let mut q_ms = WeaponPackageQuery::new("SynthDahlZoom.WT_SMG_Maliwan");
        q_ms.extra_parts.push("SynthDahlZoom.SMG_Body_Maliwan_VarB");
        assert!(!extract_firing_profile_from_package_objects(&pkg, None, &q_ms).spin_up.spins_up_to_full_rate);
    }

    #[test]
    fn tediore_throw_prefers_standard_over_legendary_and_keeps_upward_vel() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_pd = b.add_import("Core", "Class", 0, "ProjectileDefinition");
        let cls_bp = b.add_import("Core", "Class", 0, "BehaviorProviderDefinition");
        let cls_spawn = b.add_import("Core", "Class", 0, "Behavior_SpawnProjectile");
        let cls_exp = b.add_import("Core", "Class", 0, "Behavior_Explode");

        // Legendary Deliverance throw (PHYS_Projectile, speed 800, radius 230) sorts BEFORE standard shotgun throw!
        let bp_leg_payload = export_payload(&mut b, &[]);
        let bp_leg_ref = b.add_export_with(Export::new(cls_bp, "LegThrowBP", bp_leg_payload));
        let mut exp_leg_tags = Vec::new();
        exp_leg_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 230.0, 1.0, 0));
        let exp_leg_payload = export_payload(&mut b, &exp_leg_tags);
        let mut exp_leg_ex = Export::new(cls_exp, "LegExplode", exp_leg_payload);
        exp_leg_ex.outer = bp_leg_ref;
        b.add_export_with(exp_leg_ex);

        let mut pd_leg_tags = Vec::new();
        pd_leg_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 800.0, 1.0, 0));
        pd_leg_tags.extend_from_slice(&b.enum_tag("PhysicsMode", "EPhysics", "PHYS_Projectile"));
        pd_leg_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", bp_leg_ref));
        let pd_leg_payload = export_payload(&mut b, &pd_leg_tags);
        let pd_leg_ref = b.add_export_with(Export::new(cls_pd, "Projectile_TedioreReloadShotgun_Legendary", pd_leg_payload));

        // Standard Tediore Shotgun throw (PHYS_Falling, speed 2000, grav 0.9, UpwardVelocityBonus 400, radius 200, noFalloff false).
        let bp_std_payload = export_payload(&mut b, &[]);
        let bp_std_ref = b.add_export_with(Export::new(cls_bp, "StdThrowBP", bp_std_payload));
        let mut exp_std_tags = Vec::new();
        exp_std_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 200.0, 1.0, 0));
        exp_std_tags.extend_from_slice(&b.bool_tag("bDisableRadiusDamageFalloff", false));
        let exp_std_payload = export_payload(&mut b, &exp_std_tags);
        let mut exp_std_ex = Export::new(cls_exp, "StdExplode", exp_std_payload);
        exp_std_ex.outer = bp_std_ref;
        b.add_export_with(exp_std_ex);

        let mut pd_std_tags = Vec::new();
        pd_std_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 2000.0, 1.0, 0));
        pd_std_tags.extend_from_slice(&b.enum_tag("PhysicsMode", "EPhysics", "PHYS_Falling"));
        pd_std_tags.extend_from_slice(&b.float_tag("GravityScaling", 0.9));
        pd_std_tags.extend_from_slice(&b.float_tag("UpwardVelocityBonus", 400.0));
        pd_std_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", bp_std_ref));
        let pd_std_payload = export_payload(&mut b, &pd_std_tags);
        let pd_std_ref = b.add_export_with(Export::new(cls_pd, "Projectile_TedioreReloadShotgun", pd_std_payload));

        // WeaponType BehaviorProviderDefinition with Legendary at _73 (alphabetically FIRST) and Standard at _74.
        let wt_bp_payload = export_payload(&mut b, &[]);
        let wt_bp_ref = b.add_export_with(Export::new(cls_bp, "TedioreSgBP", wt_bp_payload));

        let sp73_tags = b.object_tag("ProjectileDefinition", pd_leg_ref);
        let sp73_payload = export_payload(&mut b, &sp73_tags);
        let mut sp73_ex = Export::new(cls_spawn, "Behavior_SpawnProjectile_73", sp73_payload);
        sp73_ex.outer = wt_bp_ref;
        b.add_export_with(sp73_ex);

        let sp74_tags = b.object_tag("ProjectileDefinition", pd_std_ref);
        let sp74_payload = export_payload(&mut b, &sp74_tags);
        let mut sp74_ex = Export::new(cls_spawn, "Behavior_SpawnProjectile_74", sp74_payload);
        sp74_ex.outer = wt_bp_ref;
        b.add_export_with(sp74_ex);

        let wt_tags = b.object_tag("BehaviorProviderDefinition", wt_bp_ref);
        let wt_payload = export_payload(&mut b, &wt_tags);
        b.add_export_with(Export::new(cls_wt, "WT_Tediore_Shotgun", wt_payload));

        let pkg = build_pkg("SynthTedioreSelect", &mut b);

        // Standard Tediore Shotgun must select Projectile_TedioreReloadShotgun (NOT _Legendary)!
        let prof_std = extract_firing_profile_from_package_objects(
            &pkg,
            None,
            &WeaponPackageQuery::new("SynthTedioreSelect.WT_Tediore_Shotgun"),
        );
        let t = prof_std.quirks.tediore_reload_throw;
        assert!(t.enabled);
        assert!((t.speed - 2000.0).abs() < 1e-6);
        assert!((t.gravity_scale - 0.9).abs() < 1e-6);
        assert!((t.upward_velocity_bonus - 400.0).abs() < 1e-6);
        assert!((t.splash_radius - 200.0).abs() < 1e-6);
        assert!(!t.full_damage);

        // Spawning via ProjectileWorld adds upward_velocity_bonus to initial vel[2].
        let mut pw = crate::projectiles::ProjectileWorld::new();
        let pid = pw
            .spawn_tediore_throw(&t, [0.0, 0.0, 60.0], [1.0, 0.0, 0.0], 50.0, 6, DamageElement::Normal, None, None)
            .expect("tediore throw spawned");
        let active = pw.active().iter().find(|p| p.id == pid).unwrap();
        assert!((active.vel[0] - 2000.0).abs() < 1e-6);
        assert!((active.vel[2] - 400.0).abs() < 1e-6);

        // Equipping a Deliverance barrel selects _Legendary (PHYS_Projectile, 0 gravity, speed 800, radius 230).
        let mut q_leg = WeaponPackageQuery::new("SynthTedioreSelect.WT_Tediore_Shotgun");
        q_leg.barrel_part = Some("SynthTedioreSelect.SG_Barrel_Tediore_Deliverance");
        let prof_leg = extract_firing_profile_from_package_objects(&pkg, None, &q_leg);
        let tl = prof_leg.quirks.tediore_reload_throw;
        assert!((tl.speed - 800.0).abs() < 1e-6);
        assert!((tl.gravity_scale - 0.0).abs() < 1e-6);
        assert!((tl.splash_radius - 230.0).abs() < 1e-6);
    }

    #[test]
    fn falling_projectiles_and_arcing_bullets_apply_gravity() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_pd = b.add_import("Core", "Class", 0, "ProjectileDefinition");

        // 1. PHYS_Falling projectile (e.g. SplatBall: GravityScaling = 0.8, Speed = 2100).
        let mut pd_fall_tags = Vec::new();
        pd_fall_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 2100.0, 1.0, 0));
        pd_fall_tags.extend_from_slice(&b.enum_tag("PhysicsMode", "EPhysics", "PHYS_Falling"));
        pd_fall_tags.extend_from_slice(&b.float_tag("GravityScaling", 0.8));
        let pd_fall_payload = export_payload(&mut b, &pd_fall_tags);
        let pd_fall_ref = b.add_export_with(Export::new(cls_pd, "Projectile_SplatBall", pd_fall_payload));

        let mut fm_fall_tags = Vec::new();
        fm_fall_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Rocket"));
        fm_fall_tags.extend_from_slice(&b.object_tag("ProjectileDefinition", pd_fall_ref));
        let fm_fall_payload = export_payload(&mut b, &fm_fall_tags);
        let fm_fall_ref = b.add_export_with(Export::new(cls_fm, "FM_SplatBall", fm_fall_payload));

        let wt_fall_tags = b.object_tag("DefaultFiringModeDefinition", fm_fall_ref);
        let wt_fall_payload = export_payload(&mut b, &wt_fall_tags);
        b.add_export_with(Export::new(cls_wt, "WT_SplatBall", wt_fall_payload));

        // 2. PHYS_Projectile rocket (GravityScaling = 1.0 ignored under PHYS_Projectile -> stays flat).
        let mut pd_flat_tags = Vec::new();
        pd_flat_tags.extend_from_slice(&init_data_tag(&mut b, "SpeedFormula", 3000.0, 1.0, 0));
        pd_flat_tags.extend_from_slice(&b.enum_tag("PhysicsMode", "EPhysics", "PHYS_Projectile"));
        pd_flat_tags.extend_from_slice(&b.float_tag("GravityScaling", 1.0));
        let pd_flat_payload = export_payload(&mut b, &pd_flat_tags);
        let pd_flat_ref = b.add_export_with(Export::new(cls_pd, "Projectile_Rocket_Flat", pd_flat_payload));

        let mut fm_flat_tags = Vec::new();
        fm_flat_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Rocket"));
        fm_flat_tags.extend_from_slice(&b.object_tag("ProjectileDefinition", pd_flat_ref));
        let fm_flat_payload = export_payload(&mut b, &fm_flat_tags);
        let fm_flat_ref = b.add_export_with(Export::new(cls_fm, "FM_Rocket_Flat", fm_flat_payload));

        let wt_flat_tags = b.object_tag("DefaultFiringModeDefinition", fm_flat_ref);
        let wt_flat_payload = export_payload(&mut b, &wt_flat_tags);
        b.add_export_with(Export::new(cls_wt, "WT_Rocket_Flat", wt_flat_payload));

        // 3. Arcing light bullet (Hail: Acceleration.Z = -1300, Speed = 2400, omitted FireType).
        let mut fm_arc_tags = Vec::new();
        fm_arc_tags.extend_from_slice(&b.float_tag("Speed", 2400.0));
        let acc = vector_bytes(0.0, 0.0, -1300.0);
        fm_arc_tags.extend_from_slice(&b.struct_tag("Acceleration", "Vector", &acc));
        let fm_arc_payload = export_payload(&mut b, &fm_arc_tags);
        let fm_arc_ref = b.add_export_with(Export::new(cls_fm, "Bullet_Assault_Hail", fm_arc_payload));

        let wt_arc_tags = b.object_tag("DefaultFiringModeDefinition", fm_arc_ref);
        let wt_arc_payload = export_payload(&mut b, &wt_arc_tags);
        b.add_export_with(Export::new(cls_wt, "WT_Hail", wt_arc_payload));

        let pkg = build_pkg("SynthArcGrav", &mut b);

        let prof_fall = extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthArcGrav.WT_SplatBall"));
        assert!((prof_fall.gravity_scale - 0.8).abs() < 1e-6);

        let prof_flat = extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthArcGrav.WT_Rocket_Flat"));
        assert!((prof_flat.gravity_scale - 0.0).abs() < 1e-6);

        let prof_arc = extract_firing_profile_from_package_objects(&pkg, None, &WeaponPackageQuery::new("SynthArcGrav.WT_Hail"));
        assert_eq!(prof_arc.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof_arc.acceleration_uu_s2[2] - (-1300.0)).abs() < 1e-6);

        // Simulate all 3 for t = 0.5 s in 500 substeps (dt = 0.001 s) in an empty world.
        let mut pw = crate::projectiles::ProjectileWorld::new();
        let cw = crate::movement::collide::CollisionWorld::new(Vec::new());
        let mut rng = ow_core::rand::GameRng::from_world_seed(1, ow_core::ParityMode::Off);
        let mut pat = 0;
        let origin = [0.0, 0.0, 500.0];
        let view = ow_core::units::Rotator::default();

        let id_fall = pw.spawn_shot(&prof_fall, origin, view, 1, 0.0, 100.0, None, &mut pat, &mut rng, &cw, &[]).spawned_ids[0];
        let id_flat = pw.spawn_shot(&prof_flat, origin, view, 1, 0.0, 100.0, None, &mut pat, &mut rng, &cw, &[]).spawned_ids[0];
        let id_arc = pw.spawn_shot(&prof_arc, origin, view, 1, 0.0, 100.0, None, &mut pat, &mut rng, &cw, &[]).spawned_ids[0];

        let t = 0.5_f64;
        for _ in 0..500 {
            pw.step(0.001, &cw, &[], &mut rng);
        }

        let p_fall = pw.active().iter().find(|p| p.id == id_fall).unwrap();
        let p_flat = pw.active().iter().find(|p| p.id == id_flat).unwrap();
        let p_arc = pw.active().iter().find(|p| p.id == id_arc).unwrap();

        let expected_fall_drop = 0.5 * 800.0 * t * t;
        assert!(
            ((origin[2] - p_fall.pos[2]) - expected_fall_drop).abs() < 1.0,
            "PHYS_Falling projectile drop expected ~{expected_fall_drop}, got {}",
            origin[2] - p_fall.pos[2]
        );
        assert!(
            (p_flat.pos[2] - origin[2]).abs() < 1e-6,
            "PHYS_Projectile rocket must stay flat, got z={}",
            p_flat.pos[2]
        );
        let expected_arc_drop = 0.5 * 1300.0 * t * t;
        assert!(
            ((origin[2] - p_arc.pos[2]) - expected_arc_drop).abs() < 1.0,
            "Acceleration.Z = -1300 bullet drop expected ~{expected_arc_drop:?}, got {:?}",
            origin[2] - p_arc.pos[2]
        );
    }

    struct TempDirGuard {
        dir: PathBuf,
    }

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow-wfd-{tag}-{}-{seq}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("create synthetic temp dir");
            Self { dir }
        }

        fn path(&self) -> &Path {
            &self.dir
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Builds a deterministic synthetic `.upk` buffer containing a `Default__WeaponTypeDefinition` archetype,
    /// `count` diverse `WeaponTypeDefinition` exports (LightBullet, Gyrojet+Splash, Rocket+Bounce+Explode,
    /// Dahl ADS burst, Tediore throw, Arcing bullet) in non-alphabetical order, plus non-weapon noise exports.
    /// Varying only `speed_offset` keeps the serialized byte length 100% identical for same-size rewrite tests.
    fn build_synthetic_multi_weapon_bytes(speed_offset: f32, count: usize) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_pd = b.add_import("Core", "Class", 0, "ProjectileDefinition");
        let cls_bp = b.add_import("Core", "Class", 0, "BehaviorProviderDefinition");
        let cls_exp = b.add_import("Core", "Class", 0, "Behavior_Explode");
        let cls_spawn = b.add_import("Core", "Class", 0, "Behavior_SpawnProjectile");
        let cls_bounce = b.add_import("Core", "Class", 0, "ProjectileBehavior_Bounce");
        let cls_dt = b.add_import("Core", "Class", 0, "WillowDamageTypeDefinition");
        let cls_noise = b.add_import("Core", "Class", 0, "StaticMesh");
        let attr_dmg = b.add_import("Engine", "AttributeDefinition", 0, "WeaponDamage");
        let attr_burst = b.add_import("Engine", "AttributeDefinition", 0, "WeaponAutomaticBurstCount");

        // Class default archetype: exercises Default__WeaponTypeDefinition overlay AND proves catalog skips it.
        let mut def_wt_tags = Vec::new();
        def_wt_tags.extend_from_slice(&b.float_tag("Range", 18_500.0));
        def_wt_tags.extend_from_slice(&b.float_tag("ReloadCompletePercent", 0.72));
        let def_wt_payload = export_payload(&mut b, &def_wt_tags);
        b.add_export_with(Export::new(cls_wt, "Default__WeaponTypeDefinition", def_wt_payload));

        // Shared explosive damage type.
        let mut dt_tags = Vec::new();
        dt_tags.extend_from_slice(&b.float_tag("MaxDamageRadius", 0.25));
        dt_tags.extend_from_slice(&b.float_tag("MinDamageRadius", 0.90));
        dt_tags.extend_from_slice(&b.float_tag("MinDamagePercent", 0.50));
        dt_tags.extend_from_slice(&b.enum_tag("DamageType", "EDamageType", "DAMAGE_TYPE_Explosive"));
        let dt_payload = export_payload(&mut b, &dt_tags);
        let dt_ref = b.add_export_with(Export::new(cls_dt, "SynthSharedExplosiveDmg", dt_payload));

        // Interleave non-weapon noise exports so indexing must filter by class cleanly.
        for n in 0..12usize {
            let p = export_payload(&mut b, &[]);
            b.add_export_with(Export::new(cls_noise, &format!("NoiseMesh_{n:02}"), p));
        }

        // Non-alphabetical prefixes so ascending export_idx order differs from alphabetical order.
        const PREFIXES: [&str; 6] = ["WT_Zeta", "WT_Alpha", "WT_Omega", "WT_Beta", "WT_Sigma", "WT_Delta"];

        for i in 0..count {
            let kind = i % 5;
            let prefix = PREFIXES[i % PREFIXES.len()];
            match kind {
                0 => {
                    // Omitted FireType -> LightBullet with custom speed and negative AirFriction + nested splash.
                    let mut fm_tags = Vec::new();
                    fm_tags.extend_from_slice(&b.float_tag("Speed", 1200.0 + (i as f32) * 50.0 + speed_offset));
                    fm_tags.extend_from_slice(&b.float_tag("AirFriction", -6.0 - (i % 4) as f32));
                    fm_tags.extend_from_slice(&b.float_tag("Lifetime", 4.5));
                    fm_tags.extend_from_slice(&b.object_tag("DamageTypeDefinition", dt_ref));
                    let fm_payload = export_payload(&mut b, &fm_tags);
                    let fm_ref = b.add_export_with(Export::new(cls_fm, &format!("FM_Gyro_{i:02}"), fm_payload));

                    let mut exp_tags = Vec::new();
                    exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 110.0 + i as f32, 1.0, 0));
                    exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageFormula", 0.0, 0.85, attr_dmg));
                    exp_tags.extend_from_slice(&b.bool_tag("bDisableRadiusDamageFalloff", true));
                    let exp_payload = export_payload(&mut b, &exp_tags);
                    let mut exp_ex = Export::new(cls_exp, &format!("GyroExplode_{i:02}"), exp_payload);
                    exp_ex.outer = fm_ref;
                    b.add_export_with(exp_ex);

                    let wt_tags = b.object_tag("DefaultFiringModeDefinition", fm_ref);
                    let wt_payload = export_payload(&mut b, &wt_tags);
                    b.add_export_with(Export::new(cls_wt, &format!("{prefix}_Torgue_Gun_{i:02}"), wt_payload));
                }
                1 => {
                    // RocketProjectile with BehaviorProviderDefinition -> Behavior_Explode + ProjectileBehavior_Bounce.
                    let bp_payload = export_payload(&mut b, &[]);
                    let bp_ref = b.add_export_with(Export::new(cls_bp, &format!("RocketBP_{i:02}"), bp_payload));

                    let mut exp_tags = Vec::new();
                    exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 260.0 + i as f32, 1.0, 0));
                    exp_tags.extend_from_slice(&init_data_tag(&mut b, "MomentumFormula", 8000.0, 1.0, 0));
                    let exp_payload = export_payload(&mut b, &exp_tags);
                    let mut exp_ex = Export::new(cls_exp, &format!("RocketExplode_{i:02}"), exp_payload);
                    exp_ex.outer = bp_ref;
                    b.add_export_with(exp_ex);

                    let bnc_payload = export_payload(&mut b, &[]);
                    let mut bnc_ex = Export::new(cls_bounce, &format!("RocketBounce_{i:02}"), bnc_payload);
                    bnc_ex.outer = bp_ref;
                    b.add_export_with(bnc_ex);

                    let mut pd_tags = Vec::new();
                    pd_tags.extend_from_slice(&init_data_tag(
                        &mut b,
                        "SpeedFormula",
                        3000.0 + (i as f32) * 25.0 + speed_offset,
                        1.0,
                        0,
                    ));
                    pd_tags.extend_from_slice(&b.enum_tag(
                        "PhysicsMode",
                        "EPhysics",
                        if i % 2 == 0 { "PHYS_Projectile" } else { "PHYS_Falling" },
                    ));
                    pd_tags.extend_from_slice(&b.float_tag("GravityScaling", 0.75));
                    pd_tags.extend_from_slice(&b.float_tag("MaxLifespan", 7.0));
                    pd_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", bp_ref));
                    let pd_payload = export_payload(&mut b, &pd_tags);
                    let pd_ref = b.add_export_with(Export::new(cls_pd, &format!("RocketPD_{i:02}"), pd_payload));

                    let mut fm_tags = Vec::new();
                    fm_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Rocket"));
                    fm_tags.extend_from_slice(&b.object_tag("ProjectileDefinition", pd_ref));
                    let fm_payload = export_payload(&mut b, &fm_tags);
                    let fm_ref = b.add_export_with(Export::new(cls_fm, &format!("FM_Rocket_{i:02}"), fm_payload));

                    let wt_tags = b.object_tag("DefaultFiringModeDefinition", fm_ref);
                    let wt_payload = export_payload(&mut b, &wt_tags);
                    b.add_export_with(Export::new(cls_wt, &format!("{prefix}_Bandit_Launcher_{i:02}"), wt_payload));
                }
                2 => {
                    // Dahl ADS burst via ZoomWeaponAttributeEffects + LightBullet with TraceExtent & PatternLines.
                    let mut line_fields = Vec::new();
                    let sp = rotator_bytes(0, -300, 0);
                    let ep = rotator_bytes(0, 300, 0);
                    line_fields.extend_from_slice(&b.struct_tag("StartPoint", "Rotator", &sp));
                    line_fields.extend_from_slice(&b.struct_tag("EndPoint", "Rotator", &ep));
                    let line_body = tagged_struct(&mut b, &line_fields);

                    let mut fm_tags = Vec::new();
                    fm_tags.extend_from_slice(&b.float_tag("Speed", 18_000.0 + (i as f32) * 40.0 + speed_offset));
                    let ext = vector_bytes(16.0, 8.0, 4.0);
                    fm_tags.extend_from_slice(&b.struct_tag("TraceExtent", "Vector", &ext));
                    fm_tags.extend_from_slice(&b.array_tag("FiringPatternLines", 1, &line_body));
                    let fm_payload = export_payload(&mut b, &fm_tags);
                    let fm_ref = b.add_export_with(Export::new(cls_fm, &format!("FM_Dahl_{i:02}"), fm_payload));

                    let z_eff = attr_effect_body(&mut b, attr_burst, Some("MT_PreAdd"), 3.0, 1.0, 0);
                    let mut wt_tags = Vec::new();
                    wt_tags.extend_from_slice(&b.int_tag("AutomaticBurstCount", 1));
                    wt_tags.extend_from_slice(&b.array_tag("ZoomWeaponAttributeEffects", 1, &z_eff));
                    wt_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_ref));
                    let wt_payload = export_payload(&mut b, &wt_tags);
                    b.add_export_with(Export::new(cls_wt, &format!("{prefix}_Dahl_Rifle_{i:02}"), wt_payload));
                }
                3 => {
                    // Tediore throw projectile nested under BehaviorProviderDefinition.
                    let t_bp_payload = export_payload(&mut b, &[]);
                    let t_bp_ref = b.add_export_with(Export::new(cls_bp, &format!("ThrowBP_{i:02}"), t_bp_payload));
                    let mut t_exp_tags = Vec::new();
                    t_exp_tags.extend_from_slice(&init_data_tag(&mut b, "DamageRadiusFormula", 160.0, 1.0, 0));
                    t_exp_tags.extend_from_slice(&b.bool_tag("bDisableRadiusDamageFalloff", true));
                    let t_exp_payload = export_payload(&mut b, &t_exp_tags);
                    let mut t_exp_ex = Export::new(cls_exp, &format!("ThrowExplode_{i:02}"), t_exp_payload);
                    t_exp_ex.outer = t_bp_ref;
                    b.add_export_with(t_exp_ex);

                    let mut t_pd_tags = Vec::new();
                    t_pd_tags.extend_from_slice(&init_data_tag(
                        &mut b,
                        "SpeedFormula",
                        2400.0 + (i as f32) * 10.0 + speed_offset,
                        1.0,
                        0,
                    ));
                    t_pd_tags.extend_from_slice(&b.enum_tag("PhysicsMode", "EPhysics", "PHYS_Falling"));
                    t_pd_tags.extend_from_slice(&b.float_tag("GravityScaling", 0.9));
                    t_pd_tags.extend_from_slice(&b.float_tag("UpwardVelocityBonus", 180.0));
                    t_pd_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", t_bp_ref));
                    let t_pd_payload = export_payload(&mut b, &t_pd_tags);
                    let t_pd_ref = b.add_export_with(Export::new(cls_pd, &format!("Proj_Tediore_{i:02}"), t_pd_payload));

                    let wt_bp_payload = export_payload(&mut b, &[]);
                    let wt_bp_ref = b.add_export_with(Export::new(cls_bp, &format!("WtTedioreBP_{i:02}"), wt_bp_payload));
                    let sp_tags = b.object_tag("ProjectileDefinition", t_pd_ref);
                    let sp_payload = export_payload(&mut b, &sp_tags);
                    let mut sp_ex = Export::new(cls_spawn, &format!("SpawnThrow_{i:02}"), sp_payload);
                    sp_ex.outer = wt_bp_ref;
                    b.add_export_with(sp_ex);

                    let fm_tags = b.float_tag("Speed", 20_000.0 + speed_offset);
                    let fm_payload = export_payload(&mut b, &fm_tags);
                    let fm_ref = b.add_export_with(Export::new(cls_fm, &format!("FM_Tediore_{i:02}"), fm_payload));

                    let mut wt_tags = Vec::new();
                    wt_tags.extend_from_slice(&b.object_tag("DefaultFiringModeDefinition", fm_ref));
                    wt_tags.extend_from_slice(&b.object_tag("BehaviorProviderDefinition", wt_bp_ref));
                    let wt_payload = export_payload(&mut b, &wt_tags);
                    b.add_export_with(Export::new(cls_wt, &format!("{prefix}_Tediore_SMG_{i:02}"), wt_payload));
                }
                _ => {
                    // Arcing LightBullet with constant Acceleration.Z.
                    let mut fm_tags = Vec::new();
                    fm_tags.extend_from_slice(&b.float_tag("Speed", 2600.0 + (i as f32) * 30.0 + speed_offset));
                    let acc = vector_bytes(0.0, 0.0, -900.0);
                    fm_tags.extend_from_slice(&b.struct_tag("Acceleration", "Vector", &acc));
                    let fm_payload = export_payload(&mut b, &fm_tags);
                    let fm_ref = b.add_export_with(Export::new(cls_fm, &format!("FM_Arc_{i:02}"), fm_payload));

                    let wt_tags = b.object_tag("DefaultFiringModeDefinition", fm_ref);
                    let wt_payload = export_payload(&mut b, &wt_tags);
                    b.add_export_with(Export::new(cls_wt, &format!("{prefix}_Vladof_Arc_{i:02}"), wt_payload));
                }
            }
        }

        b.build()
    }

    static WEAPON_CACHE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn cached_repeat_extraction_returns_identical_profiles_with_zero_reparse() {
        let _guard = WEAPON_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = TempDirGuard::new("cache-hit");
        let sub = tmp.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let pkg_path = tmp.path().join("SynthCachedWeapons.upk");
        let raw = build_synthetic_multi_weapon_bytes(0.0, 10);
        std::fs::write(&pkg_path, &raw).unwrap();

        clear_weapon_firing_cache();
        Package::clear_load_cache();

        let parse_before = TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed);
        let index_before = TEST_INDEX_BUILD_COUNT.load(Ordering::Relaxed);
        let prop_before = TEST_PROP_DECODE_COUNT.load(Ordering::Relaxed);

        let cat1 = load_weapon_firing_catalog(&pkg_path).expect("cold catalog load");
        assert_eq!(cat1.len(), 10, "Default__WeaponTypeDefinition archetype must be skipped");
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_before + 1);
        assert!(TEST_INDEX_BUILD_COUNT.load(Ordering::Relaxed) >= index_before + 1);
        assert!(TEST_PROP_DECODE_COUNT.load(Ordering::Relaxed) > prop_before);

        let parse_after_cold = TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed);

        // Repeat call on the exact same path hits the cache with zero re-parse and shares the Arc.
        let cat2 = load_weapon_firing_catalog(&pkg_path).expect("cached catalog load");
        assert!(Arc::ptr_eq(&cat1, &cat2), "cached repeat load must share Arc<WeaponFiringCatalog>");
        assert_eq!(*cat1, *cat2);
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_after_cold);

        // Equivalent unnormalized path (`sub/../SynthCachedWeapons.upk`) normalizes to the same cache key.
        let alias_path = sub.join("..").join("SynthCachedWeapons.upk");
        let cat3 = load_weapon_firing_catalog(&alias_path).expect("normalized alias cache hit");
        assert!(Arc::ptr_eq(&cat1, &cat3), "normalized alias path must hit the same cache entry");
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_after_cold);

        // Repeat extraction on the loaded Package reuses both the cached Arc index and its
        // per-index `decoded_props` cache with zero property re-decoding (per-instance counter
        // is strictly isolated from unrelated parallel unit tests).
        let pkg = Package::load(&pkg_path).unwrap();
        let wt_path = cat1.entries[0].weapon_type_path.as_str();
        let q = WeaponPackageQuery::new(wt_path);
        let idx1 = WeaponPackageIndex::cached_for_package(&pkg);
        let prof1 = idx1.extract_firing_profile(&pkg, Some(&pkg), Some(&idx1), &q);
        let props_after_first = idx1.prop_decode_count.load(Ordering::Relaxed);
        assert!(props_after_first > 0, "first extraction must populate per-index decoded_props");
        let prof2 = idx1.extract_firing_profile(&pkg, Some(&pkg), Some(&idx1), &q);
        assert_eq!(
            idx1.prop_decode_count.load(Ordering::Relaxed),
            props_after_first,
            "repeat extraction must hit decoded_props with zero property re-decodes"
        );
        let wt_idx = idx1.find_export(wt_path).expect("wt export index");
        let entries_a = idx1
            .read_export_entries_cached(&pkg, wt_idx, firing_typer())
            .expect("cached prop entries a");
        let entries_b = idx1
            .read_export_entries_cached(&pkg, wt_idx, firing_typer())
            .expect("cached prop entries b");
        assert!(
            Arc::ptr_eq(&entries_a, &entries_b),
            "read_export_entries_cached must share Arc<Vec<PropEntry>> on cache hit"
        );
        assert_eq!(
            idx1.prop_decode_count.load(Ordering::Relaxed),
            props_after_first,
            "cached read_export_entries_cached must not increment prop_decode_count"
        );
        let prof_pub = extract_firing_profile_from_package_objects(&pkg, Some(&pkg), &q);
        assert_eq!(prof1, prof2);
        assert_eq!(prof_pub, prof1);
        assert_eq!(prof1, cat1.entries[0].profile);

        // `clear_weapon_firing_cache()` drops cached entries so the next load re-parses cleanly.
        clear_weapon_firing_cache();
        let cat4 = load_weapon_firing_catalog(&pkg_path).expect("reload after cache clear");
        assert!(!Arc::ptr_eq(&cat1, &cat4));
        assert_eq!(*cat1, *cat4);
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_after_cold + 1);
    }

    #[test]
    fn small_file_same_size_rewrite_invalidates_cache_cleanly() {
        let _guard = WEAPON_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = TempDirGuard::new("rewrite");
        let pkg_path = tmp.path().join("SynthSameSize.upk");

        let bytes_v1 = build_synthetic_multi_weapon_bytes(0.0, 4);
        let bytes_v2 = build_synthetic_multi_weapon_bytes(3500.0, 4);
        assert_eq!(
            bytes_v1.len(),
            bytes_v2.len(),
            "synthetic v1 and v2 packages must have identical byte length for same-size rewrite test"
        );
        assert_ne!(bytes_v1, bytes_v2, "synthetic v1 and v2 payloads must differ");
        assert!(
            (bytes_v1.len() as u64) <= SMALL_FILE_FINGERPRINT_LIMIT,
            "synthetic fixture must stay within small-file FNV-1a fingerprint limit"
        );

        clear_weapon_firing_cache();
        Package::clear_load_cache();

        std::fs::write(&pkg_path, &bytes_v1).unwrap();
        let parse_before = TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed);
        let cat_v1 = load_weapon_firing_catalog(&pkg_path).expect("load v1");
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_before + 1);
        let wt0 = cat_v1.entries[0].weapon_type_path.clone();
        let speed_v1 = cat_v1.get(&wt0).expect("wt0 in v1").speed_uu_s;
        assert!((speed_v1 - 1200.0).abs() < 1e-3, "expected v1 speed 1200, got {speed_v1:?}");

        // Immediately overwrite in place with identical size (same NTFS mtime tick, different FNV-1a hash).
        std::fs::write(&pkg_path, &bytes_v2).unwrap();
        let cat_v2 = load_weapon_firing_catalog(&pkg_path).expect("load v2 after same-size rewrite");
        assert!(!Arc::ptr_eq(&cat_v1, &cat_v2), "same-size rewrite must invalidate cached catalog");
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_before + 2);
        let speed_v2 = cat_v2.get(&wt0).expect("wt0 in v2").speed_uu_s;
        assert!(
            (speed_v2 - 4700.0).abs() < 1e-3,
            "expected updated v2 speed 4700 after same-size rewrite, got {speed_v2:?}"
        );

        // Repeat call on v2 hits the cache cleanly with zero re-parse.
        let cat_v2_repeat = load_weapon_firing_catalog(&pkg_path).expect("cached v2 load");
        assert!(Arc::ptr_eq(&cat_v2, &cat_v2_repeat));
        assert_eq!(TEST_CATALOG_PARSE_COUNT.load(Ordering::Relaxed), parse_before + 2);

        // Direct package extraction on freshly loaded v2 also sees the new value without stale index reuse.
        let pkg_v2 = Package::load(&pkg_path).unwrap();
        let direct_v2 = extract_firing_profile_from_package_objects(&pkg_v2, Some(&pkg_v2), &WeaponPackageQuery::new(&wt0));
        assert!((direct_v2.speed_uu_s - 4700.0).abs() < 1e-3);
        assert_eq!(direct_v2, *cat_v2.get(&wt0).unwrap());
    }

    #[test]
    fn parallel_catalog_extraction_matches_sequential_identically() {
        let _guard = WEAPON_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let raw = build_synthetic_multi_weapon_bytes(0.0, 36);
        let pkg = Package::from_bytes(PathBuf::from("SynthParallel36.upk"), "SynthParallel36".to_string(), &raw)
            .expect("parse synthetic 36-weapon package");

        clear_weapon_firing_cache();

        let seq_index = WeaponPackageIndex::build(&pkg);
        let cat_seq = extract_weapon_firing_catalog_sequential(
            &pkg,
            &seq_index,
            Some(&pkg),
            Some(&seq_index),
            firing_typer(),
        );

        let par_index = WeaponPackageIndex::build(&pkg);
        let cat_par = extract_weapon_firing_catalog_parallel(
            &pkg,
            &par_index,
            Some(&pkg),
            Some(&par_index),
            firing_typer(),
            4,
        );

        let cat_pub = extract_weapon_firing_catalog_from_package(&pkg, Some(&pkg));

        assert_eq!(cat_seq.len(), 36, "expected 36 weapon types (archetype excluded)");
        assert_eq!(cat_par, cat_seq, "parallel catalog extraction must match sequential bit-for-bit");
        assert_eq!(cat_pub, cat_seq, "public catalog extractor must match sequential bit-for-bit");

        // Entries must be strictly folded in ascending export_idx order (not alphabetical).
        assert!(
            cat_par.entries.windows(2).all(|w| w[0].export_idx < w[1].export_idx),
            "catalog entries must be in strictly ascending export_idx order"
        );
        let is_alphabetical = cat_par
            .entries
            .windows(2)
            .all(|w| w[0].weapon_type_path <= w[1].weapon_type_path);
        assert!(!is_alphabetical, "test fixture should have non-alphabetical export order");

        // Every catalog entry must match direct `extract_firing_profile_from_package_objects` and lookup helpers.
        for entry in cat_par.iter() {
            let direct = extract_firing_profile_from_package_objects(
                &pkg,
                Some(&pkg),
                &WeaponPackageQuery::new(&entry.weapon_type_path),
            );
            assert_eq!(entry.profile, direct, "profile mismatch for {}", entry.weapon_type_path);
            assert_eq!(cat_par.get(&entry.weapon_type_path), Some(&entry.profile));
            let prefixed = format!("{}.{}", pkg.name, entry.weapon_type_path);
            assert_eq!(cat_par.get(&prefixed), Some(&entry.profile));
            // Default__WeaponTypeDefinition.Range (18500) and ReloadCompletePercent (0.72) must be inherited.
            assert!((entry.profile.max_range_uu - 18_500.0).abs() < 1e-6);
            assert!((entry.profile.reload_complete_percent - 0.72).abs() < 1e-6);
        }
    }

    #[test]
    fn index_queries_bounded_eviction_and_concurrent_access_stay_consistent() {
        let _guard = WEAPON_CACHE_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = TempDirGuard::new("concurrent-bound");
        clear_weapon_firing_cache();
        Package::clear_load_cache();

        // Populate more than MAX_CACHED_FIRING_CATALOGS distinct files to verify bounded eviction.
        let mut paths = Vec::new();
        for k in 0..(MAX_CACHED_FIRING_CATALOGS + 3) {
            let p = tmp.path().join(format!("SynthBound_{k:02}.upk"));
            let raw = build_synthetic_multi_weapon_bytes((k as f32) * 100.0, 2);
            std::fs::write(&p, &raw).unwrap();
            let cat = load_weapon_firing_catalog(&p).expect("load bounded catalog");
            assert_eq!(cat.len(), 2);
            paths.push(p);
        }
        {
            let guard = firing_catalog_cache().read().unwrap_or_else(|e| e.into_inner());
            assert!(
                guard.len() <= MAX_CACHED_FIRING_CATALOGS,
                "catalog cache exceeded bound: {} > {MAX_CACHED_FIRING_CATALOGS}",
                guard.len()
            );
        }

        // Concurrent readers hitting the same package and index via std::thread::scope return identical results.
        let shared_path = &paths[paths.len() - 1];
        let shared_pkg = Package::load(shared_path).unwrap();
        let expected_cat = load_weapon_firing_catalog(shared_path).unwrap();
        let expected_wt = expected_cat.entries[0].weapon_type_path.as_str();
        let expected_prof = &expected_cat.entries[0].profile;

        // Verify direct index queries (path with prefix, class listing, outer children).
        let idx = WeaponPackageIndex::cached_for_package(&shared_pkg);
        assert_eq!(idx.export_count(), shared_pkg.exports.len());
        let wt_idx = idx
            .find_export(&format!("{}.{expected_wt}", shared_pkg.name))
            .expect("prefixed find_export");
        assert_eq!(idx.export_path(wt_idx), Some(expected_wt));
        assert_eq!(idx.export_outer(wt_idx), Some(0));
        assert!(idx.child_exports_of_outer(0).contains(&wt_idx));
        assert_eq!(
            idx.extract_firing_profile(&shared_pkg, Some(&shared_pkg), Some(&idx), &WeaponPackageQuery::new(expected_wt)),
            *expected_prof
        );

        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                handles.push(scope.spawn(|| {
                    for _ in 0..8 {
                        let cat = load_weapon_firing_catalog(shared_path).unwrap();
                        assert_eq!(cat.entries, expected_cat.entries);
                        let prof = extract_firing_profile_from_package_objects(
                            &shared_pkg,
                            Some(&shared_pkg),
                            &WeaponPackageQuery::new(expected_wt),
                        );
                        assert_eq!(&prof, expected_prof);
                    }
                }));
            }
            for h in handles {
                h.join().expect("concurrent cache reader panicked");
            }
        });
    }
}
