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

use ow_combat::firing::{Falloff, Pattern, PatternLine, explosion_radius};
use ow_core::ObjectPath;
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_package::package::Package;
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
        } else if lower.contains("fire") || lower.contains("incendiary") || lower.contains("ignite") {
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

fn firing_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text(FIRING_ARRAY_SCHEMA);
    typer
}

fn find_export_in_package(pkg: &Package, object_path: &str) -> Option<i32> {
    if object_path.is_empty() {
        return None;
    }
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        if let Ok(p) = pkg.path_of(export_i32)
            && p.eq_ignore_ascii_case(object_path)
        {
            return Some(export_i32);
        }
    }
    pkg.find_export(object_path).ok().flatten()
}

fn read_export_entries(pkg: &Package, export_idx: i32, typer: &SchemaTyper) -> Option<Vec<PropEntry>> {
    props::read_tagged(pkg, export_idx, 4, typer)
        .or_else(|_| props::read_tagged(pkg, export_idx, 4, &props::NoArrayTypes))
        .ok()
        .map(|t| t.entries)
}

fn class_short_name(pkg: &Package, export_idx: i32) -> String {
    let Ok(obj) = pkg.object(export_idx) else {
        return String::new();
    };
    if obj.class == 0 {
        return String::new();
    }
    pkg.object(obj.class)
        .map(|c| c.name.clone())
        .unwrap_or_default()
}

/// Reads an export's properties from `pkg` and fills any missing keys from `Default__<Class>` in `defaults_pkg`.
fn read_fields_with_defaults(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
    object_path: &str,
    typer: &SchemaTyper,
) -> Vec<PropEntry> {
    let Some(export_idx) = find_export_in_package(pkg, object_path) else {
        return Vec::new();
    };
    let mut entries = read_export_entries(pkg, export_idx, typer).unwrap_or_default();
    if let Some(def_pkg) = defaults_pkg {
        let cls = class_short_name(pkg, export_idx);
        if !cls.is_empty() {
            let def_name = format!("Default__{cls}");
            if let Some(def_idx) = find_export_in_package(def_pkg, &def_name)
                && let Some(def_entries) = read_export_entries(def_pkg, def_idx, typer)
            {
                for de in def_entries {
                    if !entries.iter().any(|e| e.name.eq_ignore_ascii_case(&de.name) && e.index == de.index) {
                        entries.push(de);
                    }
                }
            }
        }
    }
    entries
}

fn find_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn prop_f64(entries: &[PropEntry], name: &str) -> Option<f64> {
    match find_prop(entries, name)? {
        PropValue::Float(v) if v.is_finite() => Some(f64::from(*v)),
        PropValue::Int(i) => Some(f64::from(*i)),
        _ => None,
    }
}

fn prop_i32(entries: &[PropEntry], name: &str) -> Option<i32> {
    match find_prop(entries, name)? {
        PropValue::Int(i) => Some(*i),
        PropValue::Byte(b) => Some(i32::from(*b)),
        _ => None,
    }
}

fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match find_prop(entries, name)? {
        PropValue::Bool(b) => Some(*b),
        _ => None,
    }
}

fn prop_text<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    match find_prop(entries, name)? {
        PropValue::Enum(s) | PropValue::Name(s) | PropValue::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn prop_object_path(pkg: &Package, entries: &[PropEntry], name: &str) -> Option<String> {
    match find_prop(entries, name)? {
        PropValue::Object(r) if *r != 0 => pkg.path_of(*r).ok().filter(|s| !s.is_empty()),
        _ => None,
    }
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

fn prop_init_constant(entries: &[PropEntry], name: &str) -> Option<f64> {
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
        let amount = (amount as f32) as f64;
        if amount == 0.0 {
            return;
        }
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
fn eval_init_value_with_mfr(pkg: &Package, value: &PropValue, weapon_mfr: Option<&str>) -> Option<f64> {
    let PropValue::Struct { fields, .. } = value else {
        return match value {
            PropValue::Float(f) if f.is_finite() => Some(f64::from(*f)),
            PropValue::Int(i) => Some(f64::from(*i)),
            _ => None,
        };
    };
    let base_const = prop_f64(fields, "BaseValueConstant").unwrap_or(0.0);
    let scale_const = prop_f64(fields, "BaseValueScaleConstant").unwrap_or(1.0);
    if let Some(attr_path) = prop_object_path(pkg, fields, "BaseValueAttribute") {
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

fn fold_attribute_effects(
    pkg: &Package,
    entries: &[PropEntry],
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
        let Some(attr_path) = prop_object_path(pkg, fields, "AttributeToModify") else {
            continue;
        };
        if !attr_path_matches(&attr_path, target_attr) {
            continue;
        }
        let mod_type = prop_text(fields, "ModifierType");
        let Some(amount) = find_prop(fields, "BaseModifierValue")
            .and_then(|v| eval_init_value_with_mfr(pkg, v, weapon_mfr))
        else {
            continue;
        };
        bucket.add(mod_type, amount);
    }
}

fn collect_slot_upgrades(
    entries: &[PropEntry],
    grades: &mut std::collections::BTreeMap<String, i32>,
    activated: &mut std::collections::BTreeSet<String>,
) {
    let Some(PropValue::Array(items)) = find_prop(entries, "AttributeSlotUpgrades") else {
        return;
    };
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            continue;
        };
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

fn fold_attribute_slot_effects(
    pkg: &Package,
    wt_fields: &[PropEntry],
    grades: &std::collections::BTreeMap<String, i32>,
    activated: &std::collections::BTreeSet<String>,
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
        let Some(attr_path) = prop_object_path(pkg, fields, "AttributeToModify") else {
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
            .and_then(|v| eval_init_value_with_mfr(pkg, v, weapon_mfr))
            .unwrap_or(0.0);
        let per_grade = find_prop(fields, "PerGradeUpgrade")
            .and_then(|v| eval_init_value_with_mfr(pkg, v, weapon_mfr))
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
    let wt_fields = read_fields_with_defaults(pkg, defaults_pkg, query.weapon_type, &typer);
    let mfr = infer_manufacturer_token(query);
    let part_paths = deduplicated_part_paths(query);
    let part_entries: Vec<(&str, Vec<PropEntry>)> = part_paths
        .iter()
        .map(|&p| (p, read_fields_with_defaults(pkg, defaults_pkg, p, &typer)))
        .collect();
    evaluate_projectile_speed_multiplier_entries(
        pkg,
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
    wt_fields: &[PropEntry],
    part_entries: &[(&str, Vec<PropEntry>)],
    weapon_mfr: Option<&str>,
    rocket_speed_grade_override: Option<i32>,
) -> f64 {
    let mut bucket = AttrModBucket::default();
    let mut grades = std::collections::BTreeMap::new();
    let mut activated = std::collections::BTreeSet::new();

    fold_attribute_effects(
        pkg,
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
    defaults_pkg: Option<&Package>,
    wt_provider_path: &str,
    part_entries: &[(&str, Vec<PropEntry>)],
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
        if let Some(part_bp) = prop_object_path(pkg, p_fields, "BehaviorProviderDefinition") {
            let part_spawns = find_child_exports_by_class(pkg, &part_bp, "Behavior_SpawnProjectile");
            for sp in part_spawns {
                let sf = read_fields_with_defaults(pkg, defaults_pkg, &sp, typer);
                if let Some(proj) = prop_object_path(pkg, &sf, "ProjectileDefinition") {
                    return Some(proj);
                }
            }
        }
    }

    // 2. Collect all candidate (spawn_path, proj_path) pairs under the weapon type's BehaviorProviderDefinition.
    let spawns = find_child_exports_by_class(pkg, wt_provider_path, "Behavior_SpawnProjectile");
    let mut candidates: Vec<String> = Vec::new();
    for sp in spawns {
        let sf = read_fields_with_defaults(pkg, defaults_pkg, &sp, typer);
        if let Some(proj) = prop_object_path(pkg, &sf, "ProjectileDefinition") {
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

fn projectile_physics_gravity_scale(pd_fields: &[PropEntry]) -> f64 {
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
    let pitch = prop_i32(fields, "Pitch").unwrap_or(0);
    let yaw = prop_i32(fields, "Yaw").unwrap_or(0);
    (pitch, yaw)
}

fn read_pattern_from_entries(entries: &[PropEntry]) -> Pattern {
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

/// Finds all nested exports whose full path starts with `<owner_path>.` and matches `class_name` (short name).
fn find_child_exports_by_class(pkg: &Package, owner_path: &str, class_name: &str) -> Vec<String> {
    if owner_path.is_empty() {
        return Vec::new();
    }
    let prefix = format!("{}.", owner_path.to_ascii_lowercase());
    let mut found = Vec::new();
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        let Ok(path) = pkg.path_of(export_i32) else {
            continue;
        };
        if path.to_ascii_lowercase().starts_with(&prefix)
            && class_short_name(pkg, export_i32).eq_ignore_ascii_case(class_name)
        {
            found.push(path);
        }
    }
    found.sort();
    found
}

fn read_falloff_and_element(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
    damage_type_path: Option<&str>,
    fallback_element: DamageElement,
    typer: &SchemaTyper,
) -> (Falloff, DamageElement) {
    let mut falloff = Falloff::default();
    let mut element = fallback_element;
    let Some(dt_path) = damage_type_path else {
        return (falloff, element);
    };
    let dt_fields = read_fields_with_defaults(pkg, defaults_pkg, dt_path, typer);
    if let Some(v) = prop_f64(&dt_fields, "MaxDamageRadius") {
        falloff.max_damage_radius = v;
    }
    if let Some(v) = prop_f64(&dt_fields, "MinDamageRadius") {
        falloff.min_damage_radius = v;
    }
    if let Some(v) = prop_f64(&dt_fields, "MinDamagePercent") {
        falloff.min_damage_percent = v;
    }
    // Check explicit DamageType enum before path-name heuristics so `DAMAGE_TYPE_Normal` wins over incidental path text.
    if let Some(dt_enum) = prop_text(&dt_fields, "DamageType") {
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
    defaults_pkg: Option<&Package>,
    collection_path: &str,
    element: DamageElement,
    typer: &SchemaTyper,
) -> Option<String> {
    if element == DamageElement::Normal {
        return None;
    }
    let coll_fields = read_fields_with_defaults(pkg, defaults_pkg, collection_path, typer);
    let PropValue::Array(entries) = find_prop(&coll_fields, "Explosions")? else {
        return None;
    };
    for entry in entries {
        let PropValue::Struct { fields, .. } = entry else {
            continue;
        };
        let expr_path = prop_object_path(pkg, fields, "Expression");
        let exp_path = prop_object_path(pkg, fields, "Explosion");
        let (Some(expr_path), Some(exp_path)) = (expr_path, exp_path) else {
            continue;
        };
        let expr_fields = read_fields_with_defaults(pkg, defaults_pkg, &expr_path, typer);
        let attr_path = match find_prop(&expr_fields, "Expression") {
            Some(PropValue::Struct { fields: inner, .. }) => prop_object_path(pkg, inner, "AttributeOperand1"),
            _ => prop_object_path(pkg, &expr_fields, "AttributeOperand1"),
        };
        let Some(attr_path) = attr_path else {
            continue;
        };
        let Some(suffix) = attr_path.rsplit_once("WeaponDamage_Is_").map(|(_, s)| s) else {
            continue;
        };
        let cond_elem = DamageElement::from_str_lossy(suffix);
        if cond_elem == element {
            let exp_fields = read_fields_with_defaults(pkg, defaults_pkg, &exp_path, typer);
            if let Some(dt) = prop_object_path(pkg, &exp_fields, "DamageTypeDef") {
                return Some(dt);
            }
        }
    }
    None
}

fn extract_splash_from_explode_behavior(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
    behavior_path: &str,
    damage_type_path: Option<&str>,
    fallback_element: DamageElement,
    card_damage: f64,
    typer: &SchemaTyper,
) -> SplashSpec {
    let fields = read_fields_with_defaults(pkg, defaults_pkg, behavior_path, typer);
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

    let (falloff, element) = read_falloff_and_element(pkg, defaults_pkg, damage_type_path, fallback_element, typer);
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
/// Missing objects or optional fields fall back cleanly to [`WeaponFiringProfile::default_hitscan()`] plus any
/// manufacturer/query hints supplied in `query`.
pub fn extract_firing_profile_from_package_objects(
    pkg: &Package,
    defaults_pkg: Option<&Package>,
    query: &WeaponPackageQuery<'_>,
) -> WeaponFiringProfile {
    let typer = firing_typer();
    let mut profile = WeaponFiringProfile::default_hitscan();

    // 1. Manufacturer quirks baseline (overridden/refined by explicit cooked properties below).
    let mfr_token = infer_manufacturer_token(query);
    if let Some(mfr) = mfr_token {
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr);
    }

    if let Some(elem) = query.element_hint {
        profile.element = elem;
    }

    let wt_fields = read_fields_with_defaults(pkg, defaults_pkg, query.weapon_type, &typer);
    let barrel_fields = query
        .barrel_part
        .map(|p| read_fields_with_defaults(pkg, defaults_pkg, p, &typer))
        .unwrap_or_default();
    let elem_fields = query
        .elemental_part
        .map(|p| read_fields_with_defaults(pkg, defaults_pkg, p, &typer))
        .unwrap_or_default();

    let all_part_paths = deduplicated_part_paths(query);
    let part_entries: Vec<(&str, Vec<PropEntry>)> = all_part_paths
        .iter()
        .map(|&p| (p, read_fields_with_defaults(pkg, defaults_pkg, p, &typer)))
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
        &wt_fields,
        "WeaponAttributeEffects",
        "WeaponAutomaticBurstCount",
        mfr_token,
        &mut base_burst_bucket,
    );
    fold_attribute_effects(
        pkg,
        &wt_fields,
        "ZoomWeaponAttributeEffects",
        "WeaponAutomaticBurstCount",
        mfr_token,
        &mut zoom_burst_bucket,
    );
    fold_attribute_effects(
        pkg,
        &wt_fields,
        "ZoomWeaponAttributeEffects",
        "WeaponFireInterval",
        mfr_token,
        &mut zoom_interval_bucket,
    );
    fold_attribute_effects(
        pkg,
        &wt_fields,
        "ZoomWeaponAttributeEffects",
        "WeaponSpread",
        mfr_token,
        &mut zoom_spread_bucket,
    );
    for (_, p_fields) in &part_entries {
        fold_attribute_effects(
            pkg,
            p_fields,
            "WeaponAttributeEffects",
            "WeaponAutomaticBurstCount",
            mfr_token,
            &mut base_burst_bucket,
        );
        fold_attribute_effects(
            pkg,
            p_fields,
            "ZoomWeaponAttributeEffects",
            "WeaponAutomaticBurstCount",
            mfr_token,
            &mut zoom_burst_bucket,
        );
        fold_attribute_effects(
            pkg,
            p_fields,
            "ZoomWeaponAttributeEffects",
            "WeaponFireInterval",
            mfr_token,
            &mut zoom_interval_bucket,
        );
        fold_attribute_effects(
            pkg,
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
    let spin_part_fields: Option<&[PropEntry]> = if prop_bool(&barrel_fields, "bIsSpinningEnabled").unwrap_or(false) {
        Some(barrel_fields.as_slice())
    } else {
        part_entries
            .iter()
            .find(|(_, f)| prop_bool(f, "bIsSpinningEnabled").unwrap_or(false))
            .map(|(_, f)| f.as_slice())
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
    if let Some(provider_path) = prop_object_path(pkg, &wt_fields, "BehaviorProviderDefinition")
        && let Some(proj_path) =
            select_tediore_spawn_projectile(pkg, defaults_pkg, &provider_path, &part_entries, &typer)
    {
        let mut tediore = TedioreThrowSpec::default_enabled();
        let pd_fields = read_fields_with_defaults(pkg, defaults_pkg, &proj_path, &typer);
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
        let proj_owner = prop_object_path(pkg, &pd_fields, "BehaviorProviderDefinition")
            .unwrap_or_else(|| proj_path.clone());
        let explodes = find_child_exports_by_class(pkg, &proj_owner, "Behavior_Explode");
        if let Some(exp_path) = explodes.first() {
            let exp_fields = read_fields_with_defaults(pkg, defaults_pkg, exp_path, &typer);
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
    let fm_path = prop_object_path(pkg, &barrel_fields, "CustomFiringModeDefinition")
        .or_else(|| prop_object_path(pkg, &elem_fields, "CustomFiringModeDefinition"))
        .or_else(|| prop_object_path(pkg, &wt_fields, "DefaultFiringModeDefinition"))
        .or_else(|| prop_object_path(pkg, &wt_fields, "FiringModeDefinition"));

    let cooked_speed_mult = evaluate_projectile_speed_multiplier_entries(
        pkg,
        &wt_fields,
        &part_entries,
        mfr_token,
        query.rocket_speed_grade_override,
    );
    let speed_mult = cooked_speed_mult * query.effective_speed_multiplier();

    if let Some(fm_path) = fm_path
        && let Some((fm_pkg, fm_fields)) = if find_export_in_package(pkg, &fm_path).is_some() {
            Some((pkg, read_fields_with_defaults(pkg, defaults_pkg, &fm_path, &typer)))
        } else if let Some(dp) = defaults_pkg
            && find_export_in_package(dp, &fm_path).is_some()
        {
            Some((dp, read_fields_with_defaults(dp, Some(dp), &fm_path, &typer)))
        } else {
            None
        }
    {
        let proj_def_path = prop_object_path(fm_pkg, &fm_fields, "ProjectileDefinition");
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
        let fm_damage_type = prop_object_path(fm_pkg, &fm_fields, "DamageTypeDefinition");
        if profile.element == DamageElement::Normal
            && let Some(ref dt) = fm_damage_type
        {
            let (_, elem) =
                read_falloff_and_element(fm_pkg, defaults_pkg, Some(dt.as_str()), DamageElement::Normal, &typer);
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
            let pd_fields = read_fields_with_defaults(fm_pkg, defaults_pkg, &proj_path, &typer);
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
            let pd_dt = prop_object_path(fm_pkg, &pd_fields, "DefaultDamageTypeDefinition")
                .or_else(|| fm_damage_type.clone());
            if profile.element == DamageElement::Normal
                && let Some(ref dt) = pd_dt
            {
                let (_, elem) =
                    read_falloff_and_element(fm_pkg, defaults_pkg, Some(dt.as_str()), DamageElement::Explosive, &typer);
                profile.element = elem;
            }

            let beh_owner = prop_object_path(fm_pkg, &pd_fields, "BehaviorProviderDefinition")
                .unwrap_or_else(|| proj_path.clone());
            let bounce_count = find_child_exports_by_class(fm_pkg, &beh_owner, "ProjectileBehavior_Bounce").len();
            if bounce_count > 0 {
                let b = u8::try_from(bounce_count).unwrap_or(u8::MAX);
                profile.max_bounces = profile.max_bounces.saturating_add(b);
            }
            let explodes = find_child_exports_by_class(fm_pkg, &beh_owner, "Behavior_Explode");
            if let Some(exp_path) = explodes.first() {
                let fallback_elem = if profile.element == DamageElement::Normal {
                    DamageElement::Explosive
                } else {
                    profile.element
                };
                profile.impact_splash = Some(extract_splash_from_explode_behavior(
                    fm_pkg,
                    defaults_pkg,
                    exp_path,
                    pd_dt.as_deref(),
                    fallback_elem,
                    query.card_damage,
                    &typer,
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
            let explodes = find_child_exports_by_class(fm_pkg, &fm_path, "Behavior_Explode");
            if let Some(exp_path) = explodes.first() {
                let override_dt = prop_object_path(fm_pkg, &fm_fields, "ExplosionOverrideDefinition").and_then(|coll| {
                    resolve_override_explosion_damage_type(fm_pkg, defaults_pkg, &coll, profile.element, &typer)
                });
                let dt_path = override_dt.or_else(|| fm_damage_type.clone());
                let fallback_elem = if profile.element == DamageElement::Normal {
                    DamageElement::Explosive
                } else {
                    profile.element
                };
                profile.impact_splash = Some(extract_splash_from_explode_behavior(
                    fm_pkg,
                    defaults_pkg,
                    exp_path,
                    dt_path.as_deref(),
                    fallback_elem,
                    query.card_damage,
                    &typer,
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
            "Acceleration.Z = -1300 bullet drop expected ~{expected_arc_drop}, got {}",
            origin[2] - p_arc.pos[2]
        );
    }
}
