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

/// Array schema lines matching `tools/weapon_firing.py::SCHEMA_LINES` for firing-mode, pattern, and explosion decoding.
const FIRING_ARRAY_SCHEMA: &str = "\
FiringPatternLines=StructProperty:FiringPatternLine\n\
StatusEffectChanceScales=StructProperty:StatusEffectChanceScale\n\
Explosions=StructProperty:ConditionalExplosionData\n\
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
    /// Gravity multiplier (`0.0` for light bullets & rockets per `WEAPON_PROJECTILES.md:61`; `> 0.0` for arcing
    /// projectiles / thrown weapons).
    pub gravity_scale: f64,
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
        Some(t) if t.eq_ignore_ascii_case("EWWFT_Bullet") => WeaponFireKind::LightBullet,
        Some(t) if t.eq_ignore_ascii_case("EWWFT_HitScan") => WeaponFireKind::InstantHit,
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
    if let Some(mfr) = query.manufacturer {
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr);
    } else if !query.weapon_type.is_empty() {
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(query.weapon_type);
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

    // WeaponType-level range & quirks.
    if let Some(range) = prop_f64(&wt_fields, "Range")
        && range > 0.0
    {
        profile.max_range_uu = range;
    }
    if prop_bool(&wt_fields, "bAlternativeKickEnabled").unwrap_or(false) {
        profile.quirks.hyperion_reverse_recoil = true;
    }
    if let Some(burst) = prop_i32(&wt_fields, "AutomaticBurstCount")
        && burst == 1
    {
        profile.quirks.jakobs_semi_auto = true;
    }
    if let Some(zoom_burst) = prop_i32(&wt_fields, "ZoomedAutomaticBurstCount")
        && zoom_burst > 1
    {
        profile.quirks.dahl_ads_burst_count = zoom_burst;
    }

    // Barrel spin-up (`NATIVE_WEAPON_FIRING.md` section 1.5; `WEAPON_PROJECTILES.md:71`, UNVERIFIED).
    let spin_enabled = prop_bool(&barrel_fields, "bIsSpinningEnabled").unwrap_or(false);
    let spin_mode = prop_text(&wt_fields, "BarrelSpinMode").unwrap_or("");
    if spin_enabled && (spin_mode.is_empty() || spin_mode.eq_ignore_ascii_case("BSM_SpinUpToFullFireRate")) {
        let start_mult = prop_f64(&barrel_fields, "StartingSpinUpFireIntervalMultiplier")
            .or_else(|| prop_init_constant(&barrel_fields, "StartingSpinUpFireIntervalMultiplier"))
            .unwrap_or(1.0)
            .max(1.0);
        let up_dur = prop_init_constant(&barrel_fields, "SpinUpDuration")
            .or_else(|| prop_init_constant(&barrel_fields, "BarrelSpinUpDuration"))
            .unwrap_or(0.0)
            .max(0.0);
        let down_dur = prop_init_constant(&barrel_fields, "SpinDownDuration")
            .or_else(|| prop_init_constant(&barrel_fields, "BarrelSpinDownDuration"))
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
    if let Some(provider_path) = prop_object_path(pkg, &wt_fields, "BehaviorProviderDefinition") {
        let spawns = find_child_exports_by_class(pkg, &provider_path, "Behavior_SpawnProjectile");
        if let Some(spawn_path) = spawns.first() {
            let spawn_fields = read_fields_with_defaults(pkg, defaults_pkg, spawn_path, &typer);
            let mut tediore = TedioreThrowSpec::default_enabled();
            if let Some(proj_path) = prop_object_path(pkg, &spawn_fields, "ProjectileDefinition") {
                let pd_fields = read_fields_with_defaults(pkg, defaults_pkg, &proj_path, &typer);
                if let Some(spd) = prop_init_constant(&pd_fields, "SpeedFormula")
                    && spd > 0.0
                {
                    tediore.speed = spd;
                }
                if let Some(grav) = prop_f64(&pd_fields, "GravityScaling")
                    && grav >= 0.0
                {
                    tediore.gravity_scale = grav;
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
                }
            }
            profile.quirks.tediore_reload_throw = tediore;
        }
    }

    // 2. Firing mode resolution: Barrel -> Elemental -> WeaponType.
    let fm_path = prop_object_path(pkg, &barrel_fields, "CustomFiringModeDefinition")
        .or_else(|| prop_object_path(pkg, &elem_fields, "CustomFiringModeDefinition"))
        .or_else(|| prop_object_path(pkg, &wt_fields, "DefaultFiringModeDefinition"))
        .or_else(|| prop_object_path(pkg, &wt_fields, "FiringModeDefinition"));

    let speed_mult = query.effective_speed_multiplier();

    if let Some(fm_path) = fm_path {
        let fm_fields = read_fields_with_defaults(pkg, defaults_pkg, &fm_path, &typer);
        let proj_def_path = prop_object_path(pkg, &fm_fields, "ProjectileDefinition");
        let fire_type = prop_text(&fm_fields, "FireType");
        profile.fire_kind = parse_fire_kind(fire_type, proj_def_path.is_some());

        // Pattern & trace extent.
        profile.pattern = read_pattern_from_entries(&fm_fields);
        if let Some(ext_val) = find_prop(&fm_fields, "TraceExtent") {
            profile.trace_extent_uu = read_vector_max_extent(ext_val);
        }

        // Element from firing mode's DamageTypeDefinition if not already hinted.
        let fm_damage_type = prop_object_path(pkg, &fm_fields, "DamageTypeDefinition");
        if profile.element == DamageElement::Normal
            && let Some(ref dt) = fm_damage_type
        {
            let (_, elem) = read_falloff_and_element(pkg, defaults_pkg, Some(dt.as_str()), DamageElement::Normal, &typer);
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
            let pd_fields = read_fields_with_defaults(pkg, defaults_pkg, &proj_path, &typer);
            let raw_speed = prop_init_constant(&pd_fields, "SpeedFormula")
                .filter(|&s| s > 0.0)
                .unwrap_or(DEFAULT_ROCKET_SPEED_UU_S);
            profile.speed_uu_s = raw_speed * speed_mult;
            // Weapon rockets do not fall in BL2 live captures (`WEAPON_PROJECTILES.md:61`).
            profile.gravity_scale = 0.0;
            if let Some(life) = prop_f64(&pd_fields, "MaxLifespan")
                && life > 0.0
            {
                profile.max_lifetime_s = life;
            }
            let pd_dt = prop_object_path(pkg, &pd_fields, "DefaultDamageTypeDefinition")
                .or_else(|| fm_damage_type.clone());
            if profile.element == DamageElement::Normal
                && let Some(ref dt) = pd_dt
            {
                let (_, elem) =
                    read_falloff_and_element(pkg, defaults_pkg, Some(dt.as_str()), DamageElement::Explosive, &typer);
                profile.element = elem;
            }

            let beh_owner = prop_object_path(pkg, &pd_fields, "BehaviorProviderDefinition")
                .unwrap_or_else(|| proj_path.clone());
            let bounce_count = find_child_exports_by_class(pkg, &beh_owner, "ProjectileBehavior_Bounce").len();
            if bounce_count > 0 {
                let b = u8::try_from(bounce_count).unwrap_or(u8::MAX);
                profile.max_bounces = profile.max_bounces.saturating_add(b);
            }
            let explodes = find_child_exports_by_class(pkg, &beh_owner, "Behavior_Explode");
            if let Some(exp_path) = explodes.first() {
                let fallback_elem = if profile.element == DamageElement::Normal {
                    DamageElement::Explosive
                } else {
                    profile.element
                };
                profile.impact_splash = Some(extract_splash_from_explode_behavior(
                    pkg,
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
            // Light bullets do not fall (`WEAPON_PROJECTILES.md:58`).
            profile.gravity_scale = 0.0;

            // Firing-mode own Behavior_Explode (Torgue gyrojets, Maliwan elemental pistols; `WEAPON_PROJECTILES.md:78`).
            let explodes = find_child_exports_by_class(pkg, &fm_path, "Behavior_Explode");
            if let Some(exp_path) = explodes.first() {
                let override_dt = prop_object_path(pkg, &fm_fields, "ExplosionOverrideDefinition").and_then(|coll| {
                    resolve_override_explosion_damage_type(pkg, defaults_pkg, &coll, profile.element, &typer)
                });
                let dt_path = override_dt.or_else(|| fm_damage_type.clone());
                let fallback_elem = if profile.element == DamageElement::Normal {
                    DamageElement::Explosive
                } else {
                    profile.element
                };
                profile.impact_splash = Some(extract_splash_from_explode_behavior(
                    pkg,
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

    if let Some(wt) = wt_obj {
        if let Some(range) = space_read_f64(space, wt, "Range")
            && range > 0.0
        {
            profile.max_range_uu = range;
        }
        if space_read_bool(space, wt, "bAlternativeKickEnabled").unwrap_or(false) {
            profile.quirks.hyperion_reverse_recoil = true;
        }
        if let Some(burst) = space_read_i32(space, wt, "AutomaticBurstCount")
            && burst == 1
        {
            profile.quirks.jakobs_semi_auto = true;
        }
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
            .is_none_or(|m| m == 1); // BSM_SpinUpToFullFireRate == 1 (NATIVE_WEAPON_FIRING.md 1.5)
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
                Some(0) => WeaponFireKind::LightBullet,
                Some(1) => WeaponFireKind::Beam,
                Some(2) => WeaponFireKind::RocketProjectile,
                Some(3) => WeaponFireKind::InstantHit,
                _ => WeaponFireKind::InstantHit,
            }
        };
        if let Some(af) = space_read_f64(space, fm, "AirFriction") {
            profile.air_friction = af;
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
            profile.gravity_scale = 0.0;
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
}
