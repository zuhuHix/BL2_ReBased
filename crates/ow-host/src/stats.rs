//! Owner: lane H1. Frame-time figures for `--frames` runs.
//!
//! AI-assisted (Claude Code). A frame time here is the wall-clock interval between two successive presents
//! (throughput, not GPU time), as the Phase 0R benchmark measured it.

use std::time::Duration;

use ow_core::fmt::fmt_f;
use ow_core::num::pow_f64;

/// Median, minimum and maximum of a set of frame intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameStats {
    pub intervals: usize,
    pub median: Duration,
    pub min: Duration,
    pub max: Duration,
}

/// `None` for an empty set. For an even count the median is the mean of the two middle values (rounded down to a
/// nanosecond).
pub fn frame_stats(intervals: &[Duration]) -> Option<FrameStats> {
    let mut sorted = intervals.to_vec();
    sorted.sort_unstable();
    let (&min, &max) = (sorted.first()?, sorted.last()?);
    let n = sorted.len();
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        let (a, b) = (sorted[n / 2 - 1], sorted[n / 2]);
        a + (b - a) / 2
    };
    Some(FrameStats { intervals: n, median, min, max })
}

/// How many intervals a `--frames` run keeps for its median: 100,000 (1.6 MB). A longer run takes the median of its
/// first 100,000 intervals; the count, minimum and maximum still cover every interval.
pub const MAX_SAMPLES: usize = 100_000;

/// Frame intervals in fixed memory: a running count, minimum and maximum over every interval, and the first `cap`
/// intervals kept for the median. A `--window` run uses a cap of 0, so it keeps nothing however long it runs.
#[derive(Debug, Clone, Default)]
pub struct FrameTimer {
    count: usize,
    min: Option<Duration>,
    max: Duration,
    samples: Vec<Duration>,
    cap: usize,
}

/// What a [`FrameTimer`] saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSummary {
    /// Every interval pushed.
    pub intervals: usize,
    pub min: Duration,
    pub max: Duration,
    /// Over the kept samples; `None` when none were kept.
    pub median: Option<Duration>,
    pub sampled: usize,
}

impl FrameTimer {
    pub fn new(cap: usize) -> Self {
        FrameTimer { cap, ..Self::default() }
    }

    pub fn push(&mut self, interval: Duration) {
        self.count += 1;
        self.min = Some(self.min.map_or(interval, |m| m.min(interval)));
        self.max = self.max.max(interval);
        if self.samples.len() < self.cap {
            self.samples.push(interval);
        }
    }

    /// `None` before the first interval.
    pub fn summary(&self) -> Option<FrameSummary> {
        let min = self.min?;
        Some(FrameSummary {
            intervals: self.count,
            min,
            max: self.max,
            median: frame_stats(&self.samples).map(|s| s.median),
            sampled: self.samples.len(),
        })
    }
}

/// Milliseconds with three decimals, through `ow_core::fmt` (architecture 5.1 N6).
pub fn millis(d: Duration) -> String {
    ow_core::fmt::fmt_f(d.as_secs_f64() * 1000.0, 3)
}

// =================================================================================================
// Wave 3 (W3-NAV-STATS-VEHICLES): Maya Level-Up Scaling, Badass Rank Bonuses & Combat Stat Sheet
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All XP thresholds, health scaling bases, skill-point grant rules, Badass Rank caps/curves, and
// stat-sheet formatting below are clean-room host stand-ins awaiting live bl-sdk calibration.
// =================================================================================================

/// Minimum valid Vault Hunter level (`UNVERIFIED`).
pub const MIN_PLAYER_LEVEL: u8 = 1;

/// Maximum valid Vault Hunter level (`UNVERIFIED` stand-in matching BL2's Level 80 cap).
pub const MAX_PLAYER_LEVEL: u8 = 80;

/// First player level at which a Skill Point is awarded (`UNVERIFIED`: 1 point per level from L5).
pub const FIRST_SKILL_POINT_LEVEL: u8 = 5;

/// Stand-in Level 1 base Max Health for Maya (`UNVERIFIED` host stand-in).
pub const MAYA_BASE_HEALTH_L1: f32 = 80.0;

/// Exponential per-level health scaling base `1.13^(level - 1)` (`UNVERIFIED` host stand-in).
pub const PLAYER_LEVEL_SCALE_BASE: f64 = 1.13;

/// Clean-room XP curve multiplier (`UNVERIFIED` host stand-in).
const XP_CURVE_COEFF: f64 = 60.0;

/// Clean-room XP curve exponent (`UNVERIFIED` host stand-in).
const XP_CURVE_EXPONENT: f64 = 2.8;

/// Minimum Badass Rank stat bonus percentage (`UNVERIFIED`).
pub const MIN_BAR_BONUS_PCT: f32 = 0.0;

/// Upper safety bound on any single Badass Rank stat bonus percentage (`UNVERIFIED`).
pub const MAX_BAR_BONUS_PCT: f32 = 500.0;

/// Diminishing-returns exponent for Badass Token redemptions (`UNVERIFIED` host stand-in).
const BAR_TOKEN_DIMINISHING_EXPONENT: f64 = 0.75;

fn sanitize_pct(pct: f32, max_pct: f32) -> f32 {
    if pct.is_finite() && pct > 0.0 {
        pct.min(max_pct)
    } else {
        0.0
    }
}

fn sanitize_non_neg_f32(v: f32, fallback: f32, max_val: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v.min(max_val)
    } else {
        fallback
    }
}

fn sanitize_pos_f32(v: f32, fallback: f32, max_val: f32) -> f32 {
    if v.is_finite() && v > 0.0 {
        v.min(max_val)
    } else {
        fallback
    }
}

/// Cumulative XP required to reach `level` (`UNVERIFIED` host stand-in curve).
///
/// Level 1 requires `0` XP; inputs below `MIN_PLAYER_LEVEL` or above `MAX_PLAYER_LEVEL` are
/// clamped to valid bounds. Strictly monotonic across `1..=MAX_PLAYER_LEVEL`.
pub fn xp_threshold_for_level(level: u8) -> u64 {
    let clamped = level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
    if clamped <= MIN_PLAYER_LEVEL {
        return 0;
    }
    let raw = XP_CURVE_COEFF * (pow_f64(f64::from(clamped), XP_CURVE_EXPONENT) - 1.0);
    if !raw.is_finite() || raw <= 0.0 {
        0
    } else {
        raw.floor() as u64
    }
}

/// XP required to advance from `level` to `level + 1`, or `None` at/above `max_level` (`UNVERIFIED`).
pub fn xp_to_next_level(level: u8, max_level: u8) -> Option<u64> {
    let cap = max_level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
    let cur = level.clamp(MIN_PLAYER_LEVEL, cap);
    if cur >= cap {
        return None;
    }
    let now = xp_threshold_for_level(cur);
    let next = xp_threshold_for_level(cur + 1);
    Some(next.saturating_sub(now))
}

/// Skill points awarded specifically upon reaching `level` (`1` starting at Level 5; `UNVERIFIED`).
pub const fn skill_points_awarded_at_level(level: u8) -> u32 {
    if level >= FIRST_SKILL_POINT_LEVEL && level <= MAX_PLAYER_LEVEL {
        1
    } else {
        0
    }
}

/// Total cumulative Skill Points earned by a Vault Hunter of `level` (`UNVERIFIED`).
pub const fn total_skill_points_for_level(level: u8) -> u32 {
    let clamped = if level > MAX_PLAYER_LEVEL {
        MAX_PLAYER_LEVEL
    } else {
        level
    };
    if clamped < FIRST_SKILL_POINT_LEVEL {
        0
    } else {
        (clamped - FIRST_SKILL_POINT_LEVEL + 1) as u32
    }
}

/// Maya's base (pre-BAR, pre-skill) maximum health at `level` (`UNVERIFIED` host stand-in).
pub fn maya_base_max_health_at_level(level: u8) -> f32 {
    let clamped = level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
    let scale = pow_f64(PLAYER_LEVEL_SCALE_BASE, f64::from(clamped - MIN_PLAYER_LEVEL));
    let raw = f64::from(MAYA_BASE_HEALTH_L1) * scale;
    if raw.is_finite() && raw > 0.0 {
        raw as f32
    } else {
        MAYA_BASE_HEALTH_L1
    }
}

/// Identifier for each Badass Rank percentage bonus stat (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BadassStatKind {
    MaxHealth,
    ShieldCapacity,
    ShieldRechargeRate,
    ShieldRechargeDelay,
    GunDamage,
    GunAccuracy,
    FireRate,
    ReloadSpeed,
    ElementalEffectChance,
    ElementalEffectDamage,
    CriticalHitDamage,
    GrenadeDamage,
    MeleeDamage,
}

impl BadassStatKind {
    /// All 13 tracked Badass Rank bonus categories in deterministic display order.
    pub const fn all() -> &'static [BadassStatKind] {
        &[
            Self::MaxHealth,
            Self::ShieldCapacity,
            Self::ShieldRechargeRate,
            Self::ShieldRechargeDelay,
            Self::GunDamage,
            Self::GunAccuracy,
            Self::FireRate,
            Self::ReloadSpeed,
            Self::ElementalEffectChance,
            Self::ElementalEffectDamage,
            Self::CriticalHitDamage,
            Self::GrenadeDamage,
            Self::MeleeDamage,
        ]
    }

    /// Clean-room UI display label (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::MaxHealth => "Maximum Health",
            Self::ShieldCapacity => "Shield Capacity",
            Self::ShieldRechargeRate => "Shield Recharge Rate",
            Self::ShieldRechargeDelay => "Shield Recharge Delay",
            Self::GunDamage => "Gun Damage",
            Self::GunAccuracy => "Gun Accuracy",
            Self::FireRate => "Fire Rate",
            Self::ReloadSpeed => "Reload Speed",
            Self::ElementalEffectChance => "Elemental Effect Chance",
            Self::ElementalEffectDamage => "Elemental Effect Damage",
            Self::CriticalHitDamage => "Critical Hit Damage",
            Self::GrenadeDamage => "Grenade Damage",
            Self::MeleeDamage => "Melee Damage",
        }
    }
}

/// Badass Rank percentage bonus sheet (`UNVERIFIED` host stand-in).
///
/// Percentages are stored as human-readable points (e.g. `12.5` represents `+12.5%`). All read
/// helpers sanitize NaN/Inf/negative inputs and clamp every bonus to `0.0..=MAX_BAR_BONUS_PCT`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BadassRankBonuses {
    /// Whether Badass Rank bonuses are toggled active (players may disable BAR in BL2).
    pub enabled: bool,
    pub max_health_pct: f32,
    pub shield_capacity_pct: f32,
    pub shield_recharge_rate_pct: f32,
    pub shield_recharge_delay_pct: f32,
    pub gun_damage_pct: f32,
    pub gun_accuracy_pct: f32,
    pub fire_rate_pct: f32,
    pub reload_speed_pct: f32,
    pub elemental_effect_chance_pct: f32,
    pub elemental_effect_damage_pct: f32,
    pub critical_hit_damage_pct: f32,
    pub grenade_damage_pct: f32,
    pub melee_damage_pct: f32,
}

impl Default for BadassRankBonuses {
    fn default() -> Self {
        Self {
            enabled: true,
            max_health_pct: 0.0,
            shield_capacity_pct: 0.0,
            shield_recharge_rate_pct: 0.0,
            shield_recharge_delay_pct: 0.0,
            gun_damage_pct: 0.0,
            gun_accuracy_pct: 0.0,
            fire_rate_pct: 0.0,
            reload_speed_pct: 0.0,
            elemental_effect_chance_pct: 0.0,
            elemental_effect_damage_pct: 0.0,
            critical_hit_damage_pct: 0.0,
            grenade_damage_pct: 0.0,
            melee_damage_pct: 0.0,
        }
    }
}

impl BadassRankBonuses {
    /// Returns a copy with every bonus field sanitized to finite `MIN_BAR_BONUS_PCT..=MAX_BAR_BONUS_PCT`.
    pub fn sanitized(&self) -> Self {
        Self {
            enabled: self.enabled,
            max_health_pct: sanitize_pct(self.max_health_pct, MAX_BAR_BONUS_PCT),
            shield_capacity_pct: sanitize_pct(self.shield_capacity_pct, MAX_BAR_BONUS_PCT),
            shield_recharge_rate_pct: sanitize_pct(
                self.shield_recharge_rate_pct,
                MAX_BAR_BONUS_PCT,
            ),
            shield_recharge_delay_pct: sanitize_pct(
                self.shield_recharge_delay_pct,
                MAX_BAR_BONUS_PCT,
            ),
            gun_damage_pct: sanitize_pct(self.gun_damage_pct, MAX_BAR_BONUS_PCT),
            gun_accuracy_pct: sanitize_pct(self.gun_accuracy_pct, MAX_BAR_BONUS_PCT),
            fire_rate_pct: sanitize_pct(self.fire_rate_pct, MAX_BAR_BONUS_PCT),
            reload_speed_pct: sanitize_pct(self.reload_speed_pct, MAX_BAR_BONUS_PCT),
            elemental_effect_chance_pct: sanitize_pct(
                self.elemental_effect_chance_pct,
                MAX_BAR_BONUS_PCT,
            ),
            elemental_effect_damage_pct: sanitize_pct(
                self.elemental_effect_damage_pct,
                MAX_BAR_BONUS_PCT,
            ),
            critical_hit_damage_pct: sanitize_pct(
                self.critical_hit_damage_pct,
                MAX_BAR_BONUS_PCT,
            ),
            grenade_damage_pct: sanitize_pct(self.grenade_damage_pct, MAX_BAR_BONUS_PCT),
            melee_damage_pct: sanitize_pct(self.melee_damage_pct, MAX_BAR_BONUS_PCT),
        }
    }

    /// Stand-in diminishing-returns total percentage for `redemptions` Badass Tokens spent in one
    /// stat (`redemptions^0.75`, clamped to `MAX_BAR_BONUS_PCT`; `UNVERIFIED`).
    pub fn token_bonus_for_redemptions(redemptions: u32) -> f32 {
        if redemptions == 0 {
            return 0.0;
        }
        let raw = pow_f64(f64::from(redemptions), BAR_TOKEN_DIMINISHING_EXPONENT);
        sanitize_pct(raw as f32, MAX_BAR_BONUS_PCT)
    }

    /// Adds `delta_pct` (ignoring NaN/Inf/negative values) to `stat`, clamped to `MAX_BAR_BONUS_PCT`.
    pub fn add_pct(&mut self, stat: BadassStatKind, delta_pct: f32) {
        let safe_delta = sanitize_pct(delta_pct, MAX_BAR_BONUS_PCT);
        let slot = match stat {
            BadassStatKind::MaxHealth => &mut self.max_health_pct,
            BadassStatKind::ShieldCapacity => &mut self.shield_capacity_pct,
            BadassStatKind::ShieldRechargeRate => &mut self.shield_recharge_rate_pct,
            BadassStatKind::ShieldRechargeDelay => &mut self.shield_recharge_delay_pct,
            BadassStatKind::GunDamage => &mut self.gun_damage_pct,
            BadassStatKind::GunAccuracy => &mut self.gun_accuracy_pct,
            BadassStatKind::FireRate => &mut self.fire_rate_pct,
            BadassStatKind::ReloadSpeed => &mut self.reload_speed_pct,
            BadassStatKind::ElementalEffectChance => &mut self.elemental_effect_chance_pct,
            BadassStatKind::ElementalEffectDamage => &mut self.elemental_effect_damage_pct,
            BadassStatKind::CriticalHitDamage => &mut self.critical_hit_damage_pct,
            BadassStatKind::GrenadeDamage => &mut self.grenade_damage_pct,
            BadassStatKind::MeleeDamage => &mut self.melee_damage_pct,
        };
        let base = sanitize_pct(*slot, MAX_BAR_BONUS_PCT);
        *slot = sanitize_pct(base + safe_delta, MAX_BAR_BONUS_PCT);
    }

    /// Effective sanitized bonus percentage for `stat` (`0.0` whenever `self.enabled == false`).
    pub fn pct_for(&self, stat: BadassStatKind) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let raw = match stat {
            BadassStatKind::MaxHealth => self.max_health_pct,
            BadassStatKind::ShieldCapacity => self.shield_capacity_pct,
            BadassStatKind::ShieldRechargeRate => self.shield_recharge_rate_pct,
            BadassStatKind::ShieldRechargeDelay => self.shield_recharge_delay_pct,
            BadassStatKind::GunDamage => self.gun_damage_pct,
            BadassStatKind::GunAccuracy => self.gun_accuracy_pct,
            BadassStatKind::FireRate => self.fire_rate_pct,
            BadassStatKind::ReloadSpeed => self.reload_speed_pct,
            BadassStatKind::ElementalEffectChance => self.elemental_effect_chance_pct,
            BadassStatKind::ElementalEffectDamage => self.elemental_effect_damage_pct,
            BadassStatKind::CriticalHitDamage => self.critical_hit_damage_pct,
            BadassStatKind::GrenadeDamage => self.grenade_damage_pct,
            BadassStatKind::MeleeDamage => self.melee_damage_pct,
        };
        sanitize_pct(raw, MAX_BAR_BONUS_PCT)
    }

    /// Combines two bonus sheets additively with full NaN/Inf sanitization and clamping.
    /// The result is enabled if either input is enabled.
    pub fn combine(&self, other: &Self) -> Self {
        let a = self.sanitized();
        let b = other.sanitized();
        let sum = |x: f32, y: f32| sanitize_pct(x + y, MAX_BAR_BONUS_PCT);
        Self {
            enabled: a.enabled || b.enabled,
            max_health_pct: sum(a.max_health_pct, b.max_health_pct),
            shield_capacity_pct: sum(a.shield_capacity_pct, b.shield_capacity_pct),
            shield_recharge_rate_pct: sum(a.shield_recharge_rate_pct, b.shield_recharge_rate_pct),
            shield_recharge_delay_pct: sum(
                a.shield_recharge_delay_pct,
                b.shield_recharge_delay_pct,
            ),
            gun_damage_pct: sum(a.gun_damage_pct, b.gun_damage_pct),
            gun_accuracy_pct: sum(a.gun_accuracy_pct, b.gun_accuracy_pct),
            fire_rate_pct: sum(a.fire_rate_pct, b.fire_rate_pct),
            reload_speed_pct: sum(a.reload_speed_pct, b.reload_speed_pct),
            elemental_effect_chance_pct: sum(
                a.elemental_effect_chance_pct,
                b.elemental_effect_chance_pct,
            ),
            elemental_effect_damage_pct: sum(
                a.elemental_effect_damage_pct,
                b.elemental_effect_damage_pct,
            ),
            critical_hit_damage_pct: sum(a.critical_hit_damage_pct, b.critical_hit_damage_pct),
            grenade_damage_pct: sum(a.grenade_damage_pct, b.grenade_damage_pct),
            melee_damage_pct: sum(a.melee_damage_pct, b.melee_damage_pct),
        }
    }

    fn scale_up(&self, stat: BadassStatKind) -> f32 {
        1.0 + self.pct_for(stat) / 100.0
    }

    fn scale_inverse(&self, stat: BadassStatKind) -> f32 {
        1.0 / (1.0 + self.pct_for(stat) / 100.0)
    }

    /// Multiplicative Max Health scalar (`>= 1.0`).
    pub fn max_health_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::MaxHealth)
    }

    /// Multiplicative Shield Capacity scalar (`>= 1.0`).
    pub fn shield_capacity_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::ShieldCapacity)
    }

    /// Multiplicative Shield Recharge Rate scalar (`>= 1.0`).
    pub fn shield_recharge_rate_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::ShieldRechargeRate)
    }

    /// Inverse Shield Recharge Delay scalar in `(0.0, 1.0]`: higher BAR reduces delay safely.
    pub fn shield_recharge_delay_multiplier(&self) -> f32 {
        self.scale_inverse(BadassStatKind::ShieldRechargeDelay)
    }

    /// Multiplicative Gun Damage scalar (`>= 1.0`).
    pub fn gun_damage_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::GunDamage)
    }

    /// Inverse spread scalar in `(0.0, 1.0]`: higher BAR Gun Accuracy tightens weapon spread.
    pub fn gun_accuracy_spread_multiplier(&self) -> f32 {
        self.scale_inverse(BadassStatKind::GunAccuracy)
    }

    /// Multiplicative Fire Rate scalar (`>= 1.0`).
    pub fn fire_rate_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::FireRate)
    }

    /// Inverse Reload Time scalar in `(0.0, 1.0]`: higher BAR Reload Speed shortens reload time.
    pub fn reload_time_multiplier(&self) -> f32 {
        self.scale_inverse(BadassStatKind::ReloadSpeed)
    }

    /// Multiplicative Elemental Effect Chance scalar (`>= 1.0`).
    pub fn elemental_effect_chance_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::ElementalEffectChance)
    }

    /// Multiplicative Elemental Effect Damage scalar (`>= 1.0`).
    pub fn elemental_effect_damage_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::ElementalEffectDamage)
    }

    /// Multiplicative Critical Hit Damage scalar (`>= 1.0`).
    pub fn critical_hit_damage_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::CriticalHitDamage)
    }

    /// Multiplicative Grenade Damage scalar (`>= 1.0`).
    pub fn grenade_damage_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::GrenadeDamage)
    }

    /// Multiplicative Melee Damage scalar (`>= 1.0`).
    pub fn melee_damage_multiplier(&self) -> f32 {
        self.scale_up(BadassStatKind::MeleeDamage)
    }
}

/// Summary returned by [`PlayerProgressionState::award_xp`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelUpReport {
    pub previous_level: u8,
    pub new_level: u8,
    pub levels_gained: u8,
    pub skill_points_gained: u32,
    pub xp_applied: u64,
    pub refilled_health_and_shield: bool,
    pub new_max_health: f32,
    pub new_max_shield: f32,
}

/// Vault Hunter (Maya) XP, level-up, skill-point, and health/shield refill state (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerProgressionState {
    pub level: u8,
    pub max_level: u8,
    pub total_xp: u64,
    pub unspent_skill_points: u32,
    pub health: f32,
    pub max_health: f32,
    pub shield: f32,
    pub base_max_shield: f32,
    pub max_shield: f32,
}

impl PlayerProgressionState {
    /// Initializes Maya at `level` (clamped to `MIN_PLAYER_LEVEL..=MAX_PLAYER_LEVEL`) with full
    /// health and shield (`UNVERIFIED` host stand-in).
    pub fn new_maya(level: u8, base_max_shield: f32, bar: &BadassRankBonuses) -> Self {
        let clamped_level = level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
        let safe_base_shield = sanitize_non_neg_f32(base_max_shield, 0.0, 1e9);
        let max_health = maya_base_max_health_at_level(clamped_level) * bar.max_health_multiplier();
        let max_shield = safe_base_shield * bar.shield_capacity_multiplier();
        Self {
            level: clamped_level,
            max_level: MAX_PLAYER_LEVEL,
            total_xp: xp_threshold_for_level(clamped_level),
            unspent_skill_points: total_skill_points_for_level(clamped_level),
            health: max_health,
            max_health,
            shield: max_shield,
            base_max_shield: safe_base_shield,
            max_shield,
        }
    }

    /// Sets a custom level cap (clamped to `MIN_PLAYER_LEVEL..=MAX_PLAYER_LEVEL`) and reclamps
    /// current level/XP cleanly (`UNVERIFIED`).
    pub fn with_max_level(mut self, max_level: u8, bar: &BadassRankBonuses) -> Self {
        self.max_level = max_level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
        if self.level > self.max_level {
            self.level = self.max_level;
            self.total_xp = xp_threshold_for_level(self.level);
            self.unspent_skill_points = total_skill_points_for_level(self.level);
        }
        self.recompute_caps(bar);
        self.health = self.health.clamp(0.0, self.max_health);
        self.shield = self.shield.clamp(0.0, self.max_shield);
        self
    }

    /// Recomputes `max_health` and `max_shield` after BAR or shield equipment changes.
    pub fn recompute_caps(&mut self, bar: &BadassRankBonuses) {
        self.max_level = self.max_level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
        self.level = self.level.clamp(MIN_PLAYER_LEVEL, self.max_level);
        self.base_max_shield = sanitize_non_neg_f32(self.base_max_shield, 0.0, 1e9);
        self.max_health = maya_base_max_health_at_level(self.level) * bar.max_health_multiplier();
        self.max_shield = self.base_max_shield * bar.shield_capacity_multiplier();
        self.health = sanitize_non_neg_f32(self.health, 0.0, self.max_health);
        self.shield = sanitize_non_neg_f32(self.shield, 0.0, self.max_shield);
    }

    /// Awards `xp_gain`, handling single or multi-level-ups, granting 1 Skill Point per level
    /// starting at Level 5, updating scaled Max Health, and refilling Health + Shield to full on
    /// any level-up (`UNVERIFIED` host stand-in).
    pub fn award_xp(&mut self, xp_gain: u64, bar: &BadassRankBonuses) -> LevelUpReport {
        self.recompute_caps(bar);
        let prev_level = self.level;
        let cap_xp = xp_threshold_for_level(self.max_level);
        let prev_xp = self.total_xp.min(cap_xp);
        let next_xp = prev_xp.saturating_add(xp_gain).min(cap_xp);
        self.total_xp = next_xp;
        let xp_applied = next_xp.saturating_sub(prev_xp);

        let mut skill_points_gained: u32 = 0;
        while self.level < self.max_level {
            let next_threshold = xp_threshold_for_level(self.level + 1);
            if self.total_xp >= next_threshold {
                self.level += 1;
                skill_points_gained = skill_points_gained
                    .saturating_add(skill_points_awarded_at_level(self.level));
            } else {
                break;
            }
        }

        let levels_gained = self.level.saturating_sub(prev_level);
        self.unspent_skill_points = self
            .unspent_skill_points
            .saturating_add(skill_points_gained);

        self.recompute_caps(bar);
        let refilled = levels_gained > 0;
        if refilled {
            self.health = self.max_health;
            self.shield = self.max_shield;
        }

        LevelUpReport {
            previous_level: prev_level,
            new_level: self.level,
            levels_gained,
            skill_points_gained,
            xp_applied,
            refilled_health_and_shield: refilled,
            new_max_health: self.max_health,
            new_max_shield: self.max_shield,
        }
    }

    /// Returns `(xp_into_current_level, xp_span_to_next_level)`. At max level returns `(0, 0)`.
    pub fn xp_into_current_level(&self) -> (u64, u64) {
        let cap = self.max_level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
        let lvl = self.level.clamp(MIN_PLAYER_LEVEL, cap);
        let Some(span) = xp_to_next_level(lvl, cap) else {
            return (0, 0);
        };
        let floor = xp_threshold_for_level(lvl);
        let into = self.total_xp.saturating_sub(floor).min(span);
        (into, span)
    }

    /// Fractional progress `[0.0, 1.0]` within the current level (`1.0` at `max_level`).
    pub fn xp_progress_fraction(&self) -> f32 {
        let (into, span) = self.xp_into_current_level();
        if span == 0 {
            1.0
        } else {
            ((into as f64) / (span as f64)).clamp(0.0, 1.0) as f32
        }
    }
}

/// Base equipment and skill-tree modifiers fed into [`CombatStatSheet::compute`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStatInputs {
    pub base_shield_capacity: f32,
    pub base_shield_recharge_rate: f32,
    pub base_shield_recharge_delay_sec: f32,
    pub base_gun_damage: f32,
    pub base_fire_rate_rps: f32,
    pub base_reload_time_sec: f32,
    pub base_crit_multiplier: f32,
    pub base_grenade_damage: f32,
    pub base_melee_damage: f32,
    pub skill_max_health_pct: f32,
    pub skill_gun_damage_pct: f32,
    pub skill_fire_rate_pct: f32,
    pub skill_reload_speed_pct: f32,
}

impl Default for CombatStatInputs {
    fn default() -> Self {
        Self {
            base_shield_capacity: 60.0,
            base_shield_recharge_rate: 12.0,
            base_shield_recharge_delay_sec: 3.5,
            base_gun_damage: 20.0,
            base_fire_rate_rps: 4.5,
            base_reload_time_sec: 2.2,
            base_crit_multiplier: 2.0,
            base_grenade_damage: 90.0,
            base_melee_damage: 25.0,
            skill_max_health_pct: 0.0,
            skill_gun_damage_pct: 0.0,
            skill_fire_rate_pct: 0.0,
            skill_reload_speed_pct: 0.0,
        }
    }
}

/// Read-only Maya combat stat sheet snapshot for UI panels and telemetry logs (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatStatSheet {
    pub level: u8,
    pub max_level: u8,
    pub total_xp: u64,
    pub xp_in_level: u64,
    pub xp_for_next_level: u64,
    pub unspent_skill_points: u32,
    pub effective_max_health: f32,
    pub effective_shield_capacity: f32,
    pub effective_shield_recharge_rate: f32,
    pub effective_shield_recharge_delay_sec: f32,
    pub effective_gun_damage: f32,
    pub effective_fire_rate_rps: f32,
    pub effective_reload_time_sec: f32,
    pub effective_gun_accuracy_spread_mult: f32,
    pub effective_crit_multiplier: f32,
    pub effective_elemental_chance_mult: f32,
    pub effective_elemental_damage_mult: f32,
    pub effective_grenade_damage: f32,
    pub effective_melee_damage: f32,
    pub bar_enabled: bool,
    pub bar_bonuses: BadassRankBonuses,
}

impl CombatStatSheet {
    /// Computes a strictly finite, sanitized combat stat sheet from Maya's progression, equipped
    /// base values, skill bonuses, and Badass Rank bonuses (`UNVERIFIED` host stand-in).
    pub fn compute(
        progression: &PlayerProgressionState,
        inputs: &CombatStatInputs,
        bar: &BadassRankBonuses,
    ) -> Self {
        let safe_bar = bar.sanitized();
        let cap = progression.max_level.clamp(MIN_PLAYER_LEVEL, MAX_PLAYER_LEVEL);
        let level = progression.level.clamp(MIN_PLAYER_LEVEL, cap);
        let (xp_in_level, xp_for_next_level) = progression.xp_into_current_level();

        let skill_hp_mult = 1.0 + sanitize_pct(inputs.skill_max_health_pct, 1000.0) / 100.0;
        let skill_dmg_mult = 1.0 + sanitize_pct(inputs.skill_gun_damage_pct, 1000.0) / 100.0;
        let skill_rof_mult = 1.0 + sanitize_pct(inputs.skill_fire_rate_pct, 1000.0) / 100.0;
        let skill_reload_mult = 1.0 / (1.0 + sanitize_pct(inputs.skill_reload_speed_pct, 1000.0) / 100.0);

        let base_hp = maya_base_max_health_at_level(level);
        let base_shield = sanitize_non_neg_f32(inputs.base_shield_capacity, 0.0, 1e9);
        let base_recharge = sanitize_non_neg_f32(inputs.base_shield_recharge_rate, 0.0, 1e9);
        let base_delay = sanitize_non_neg_f32(inputs.base_shield_recharge_delay_sec, 0.0, 60.0);
        let base_gun_dmg = sanitize_non_neg_f32(inputs.base_gun_damage, 0.0, 1e9);
        let base_rof = sanitize_pos_f32(inputs.base_fire_rate_rps, 1.0, 100.0);
        let base_reload = sanitize_pos_f32(inputs.base_reload_time_sec, 1.0, 30.0);
        let base_crit = sanitize_pos_f32(inputs.base_crit_multiplier, 2.0, 50.0);
        let base_nade = sanitize_non_neg_f32(inputs.base_grenade_damage, 0.0, 1e9);
        let base_melee = sanitize_non_neg_f32(inputs.base_melee_damage, 0.0, 1e9);

        Self {
            level,
            max_level: cap,
            total_xp: progression.total_xp,
            xp_in_level,
            xp_for_next_level,
            unspent_skill_points: progression.unspent_skill_points,
            effective_max_health: base_hp * skill_hp_mult * safe_bar.max_health_multiplier(),
            effective_shield_capacity: base_shield * safe_bar.shield_capacity_multiplier(),
            effective_shield_recharge_rate: base_recharge
                * safe_bar.shield_recharge_rate_multiplier(),
            effective_shield_recharge_delay_sec: base_delay
                * safe_bar.shield_recharge_delay_multiplier(),
            effective_gun_damage: base_gun_dmg * skill_dmg_mult * safe_bar.gun_damage_multiplier(),
            effective_fire_rate_rps: base_rof * skill_rof_mult * safe_bar.fire_rate_multiplier(),
            effective_reload_time_sec: base_reload
                * skill_reload_mult
                * safe_bar.reload_time_multiplier(),
            effective_gun_accuracy_spread_mult: safe_bar.gun_accuracy_spread_multiplier(),
            effective_crit_multiplier: base_crit * safe_bar.critical_hit_damage_multiplier(),
            effective_elemental_chance_mult: safe_bar.elemental_effect_chance_multiplier(),
            effective_elemental_damage_mult: safe_bar.elemental_effect_damage_multiplier(),
            effective_grenade_damage: base_nade * safe_bar.grenade_damage_multiplier(),
            effective_melee_damage: base_melee * safe_bar.melee_damage_multiplier(),
            bar_enabled: safe_bar.enabled,
            bar_bonuses: safe_bar,
        }
    }

    /// Formats a clean read-only multi-line stat sheet for HUD/character menus, using
    /// `ow_core::fmt::fmt_f` so formatting stays deterministic across platforms (`UNVERIFIED`).
    pub fn format_ui_lines(&self) -> Vec<String> {
        let bar_state = if self.bar_enabled { "ON" } else { "OFF" };
        let xp_line = if self.xp_for_next_level == 0 {
            format!("XP: {} (MAX)", self.total_xp)
        } else {
            format!(
                "XP: {} / {} (Total {})",
                self.xp_in_level, self.xp_for_next_level, self.total_xp
            )
        };
        vec![
            format!(
                "Level {} / {} | Skill Points: {} | BAR: {}",
                self.level, self.max_level, self.unspent_skill_points, bar_state
            ),
            xp_line,
            format!(
                "Health: {} | Shield: {} (Rate {}/s, Delay {}s)",
                fmt_f(f64::from(self.effective_max_health), 1),
                fmt_f(f64::from(self.effective_shield_capacity), 1),
                fmt_f(f64::from(self.effective_shield_recharge_rate), 1),
                fmt_f(f64::from(self.effective_shield_recharge_delay_sec), 2),
            ),
            format!(
                "Gun Dmg: {} | RoF: {}/s | Reload: {}s | Crit: {}x | Spread: {}x",
                fmt_f(f64::from(self.effective_gun_damage), 1),
                fmt_f(f64::from(self.effective_fire_rate_rps), 2),
                fmt_f(f64::from(self.effective_reload_time_sec), 2),
                fmt_f(f64::from(self.effective_crit_multiplier), 2),
                fmt_f(f64::from(self.effective_gun_accuracy_spread_mult), 3),
            ),
            format!(
                "Elem Chance: {}x | Elem Dmg: {}x | Grenade: {} | Melee: {}",
                fmt_f(f64::from(self.effective_elemental_chance_mult), 2),
                fmt_f(f64::from(self.effective_elemental_damage_mult), 2),
                fmt_f(f64::from(self.effective_grenade_damage), 1),
                fmt_f(f64::from(self.effective_melee_damage), 1),
            ),
        ]
    }

    /// Formats a compact single-line telemetry summary for logs and test diagnostics (`UNVERIFIED`).
    pub fn format_telemetry_line(&self) -> String {
        format!(
            "lvl={}/{} xp={} sp={} bar={} hp={} sh={} dmg={} rof={} rld={} crit={} nade={} melee={}",
            self.level,
            self.max_level,
            self.total_xp,
            self.unspent_skill_points,
            if self.bar_enabled { "on" } else { "off" },
            fmt_f(f64::from(self.effective_max_health), 1),
            fmt_f(f64::from(self.effective_shield_capacity), 1),
            fmt_f(f64::from(self.effective_gun_damage), 1),
            fmt_f(f64::from(self.effective_fire_rate_rps), 2),
            fmt_f(f64::from(self.effective_reload_time_sec), 2),
            fmt_f(f64::from(self.effective_crit_multiplier), 2),
            fmt_f(f64::from(self.effective_grenade_damage), 1),
            fmt_f(f64::from(self.effective_melee_damage), 1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: &[u64]) -> Vec<Duration> {
        v.iter().map(|&m| Duration::from_millis(m)).collect()
    }

    #[test]
    fn empty_has_no_stats() {
        assert_eq!(frame_stats(&[]), None);
    }

    #[test]
    fn odd_and_even_medians() {
        let odd = frame_stats(&ms(&[9, 1, 5])).unwrap();
        assert_eq!(odd.intervals, 3);
        assert_eq!((odd.median, odd.min, odd.max), (Duration::from_millis(5), Duration::from_millis(1), Duration::from_millis(9)));
        let even = frame_stats(&ms(&[4, 1, 3, 2])).unwrap();
        assert_eq!(even.median, Duration::from_micros(2500));
    }

    #[test]
    fn the_timer_keeps_at_most_its_cap() {
        let mut timer = FrameTimer::new(3);
        assert_eq!(timer.summary(), None);
        for m in [7, 2, 9, 1, 30] {
            timer.push(Duration::from_millis(m));
        }
        let s = timer.summary().unwrap();
        assert_eq!((s.intervals, s.sampled), (5, 3));
        assert_eq!((s.min, s.max), (Duration::from_millis(1), Duration::from_millis(30)));
        assert_eq!(s.median, Some(Duration::from_millis(7)));
    }

    #[test]
    fn a_window_timer_keeps_nothing() {
        let mut timer = FrameTimer::new(0);
        for _ in 0..1000 {
            timer.push(Duration::from_millis(5));
        }
        let s = timer.summary().unwrap();
        assert_eq!((s.intervals, s.sampled, s.median), (1000, 0, None));
        assert_eq!(timer.samples.capacity(), 0);
    }

    #[test]
    fn millis_prints_three_decimals() {
        assert_eq!(millis(Duration::from_micros(16_667)), "16.667");
        assert_eq!(millis(Duration::ZERO), "0.000");
    }
}

#[cfg(test)]
mod progression_bar_tests {
    use super::*;

    #[test]
    fn xp_curve_is_strictly_monotonic_and_clamped_to_valid_bounds() {
        assert_eq!(xp_threshold_for_level(0), 0);
        assert_eq!(xp_threshold_for_level(1), 0);
        let mut prev = 0;
        for lvl in 2..=MAX_PLAYER_LEVEL {
            let cur = xp_threshold_for_level(lvl);
            assert!(
                cur > prev,
                "xp threshold must strictly increase at level {lvl}: cur={cur} prev={prev}"
            );
            prev = cur;
        }
        assert_eq!(
            xp_threshold_for_level(255),
            xp_threshold_for_level(MAX_PLAYER_LEVEL)
        );
        assert!(xp_to_next_level(1, MAX_PLAYER_LEVEL).is_some());
        assert_eq!(xp_to_next_level(MAX_PLAYER_LEVEL, MAX_PLAYER_LEVEL), None);
    }

    #[test]
    fn multi_level_up_awards_skill_points_from_level_5_and_refills_hp_and_shield() {
        let bar = BadassRankBonuses::default();
        let mut prog = PlayerProgressionState::new_maya(3, 120.0, &bar);
        assert_eq!(prog.level, 3);
        assert_eq!(prog.unspent_skill_points, 0);

        // Simulate Maya taking damage before a large XP drop (L3 -> L6).
        prog.health = 12.0;
        prog.shield = 0.0;
        let xp_to_l6 = xp_threshold_for_level(6) - prog.total_xp + 25;
        let rep = prog.award_xp(xp_to_l6, &bar);

        assert_eq!(rep.previous_level, 3);
        assert_eq!(rep.new_level, 6);
        assert_eq!(rep.levels_gained, 3);
        // L4 grants 0 SP, L5 grants +1 SP, L6 grants +1 SP -> total 2 SP.
        assert_eq!(rep.skill_points_gained, 2);
        assert_eq!(prog.unspent_skill_points, 2);
        assert!(rep.refilled_health_and_shield);
        assert!((prog.health - prog.max_health).abs() < 1e-4);
        assert!((prog.shield - prog.max_shield).abs() < 1e-4);
        assert!(prog.max_health > maya_base_max_health_at_level(3));

        // Non-leveling XP gain must NOT refill health/shield.
        prog.health = 40.0;
        prog.shield = 20.0;
        let small = prog.award_xp(10, &bar);
        assert_eq!(small.levels_gained, 0);
        assert!(!small.refilled_health_and_shield);
        assert!((prog.health - 40.0).abs() < 1e-4);
        assert!((prog.shield - 20.0).abs() < 1e-4);

        // Capping at max_level never overflows or exceeds cap.
        let capped_rep = prog.award_xp(u64::MAX, &bar);
        assert_eq!(prog.level, MAX_PLAYER_LEVEL);
        assert_eq!(capped_rep.new_level, MAX_PLAYER_LEVEL);
        assert_eq!(prog.xp_progress_fraction(), 1.0);
        assert_eq!(
            prog.unspent_skill_points,
            total_skill_points_for_level(MAX_PLAYER_LEVEL)
        );
    }

    #[test]
    fn badass_rank_sanitizes_nan_inf_bounds_toggle_and_all_13_stats() {
        assert_eq!(BadassStatKind::all().len(), 13);

        let mut bar = BadassRankBonuses {
            enabled: true,
            max_health_pct: f32::NAN,
            shield_capacity_pct: f32::INFINITY,
            shield_recharge_rate_pct: -25.0,
            shield_recharge_delay_pct: 9999.0,
            gun_damage_pct: 15.0,
            gun_accuracy_pct: 10.0,
            fire_rate_pct: 20.0,
            reload_speed_pct: 25.0,
            elemental_effect_chance_pct: 12.0,
            elemental_effect_damage_pct: 18.0,
            critical_hit_damage_pct: 30.0,
            grenade_damage_pct: 14.0,
            melee_damage_pct: 22.0,
        };

        assert_eq!(bar.pct_for(BadassStatKind::MaxHealth), 0.0);
        assert_eq!(bar.pct_for(BadassStatKind::ShieldCapacity), 0.0);
        assert_eq!(bar.pct_for(BadassStatKind::ShieldRechargeRate), 0.0);
        assert_eq!(
            bar.pct_for(BadassStatKind::ShieldRechargeDelay),
            MAX_BAR_BONUS_PCT
        );

        assert!((bar.gun_damage_multiplier() - 1.15).abs() < 1e-5);
        assert!((bar.fire_rate_multiplier() - 1.20).abs() < 1e-5);
        assert!((bar.reload_time_multiplier() - 0.80).abs() < 1e-5);
        assert!(bar.gun_accuracy_spread_multiplier() < 1.0);
        assert!(bar.shield_recharge_delay_multiplier() > 0.0);
        assert!((bar.elemental_effect_chance_multiplier() - 1.12).abs() < 1e-5);
        assert!((bar.elemental_effect_damage_multiplier() - 1.18).abs() < 1e-5);
        assert!((bar.critical_hit_damage_multiplier() - 1.30).abs() < 1e-5);
        assert!((bar.grenade_damage_multiplier() - 1.14).abs() < 1e-5);
        assert!((bar.melee_damage_multiplier() - 1.22).abs() < 1e-5);

        // Toggling BAR off neutralizes all multipliers cleanly.
        bar.enabled = false;
        assert_eq!(bar.gun_damage_multiplier(), 1.0);
        assert_eq!(bar.reload_time_multiplier(), 1.0);
        assert_eq!(bar.shield_recharge_delay_multiplier(), 1.0);

        // Token redemption diminishing returns & additive add_pct/combine.
        let r1 = BadassRankBonuses::token_bonus_for_redemptions(1);
        let r10 = BadassRankBonuses::token_bonus_for_redemptions(10);
        let r100 = BadassRankBonuses::token_bonus_for_redemptions(100);
        assert!(r1 > 0.0 && r10 > r1 && r100 > r10 && r100 < r1 * 100.0);

        let mut a = BadassRankBonuses::default();
        a.add_pct(BadassStatKind::MaxHealth, 10.0);
        a.add_pct(BadassStatKind::MaxHealth, f32::NAN);
        let mut b = BadassRankBonuses::default();
        b.add_pct(BadassStatKind::MaxHealth, 7.5);
        let merged = a.combine(&b);
        assert!((merged.pct_for(BadassStatKind::MaxHealth) - 17.5).abs() < 1e-5);
    }

    #[test]
    fn combat_stat_sheet_computes_and_formats_ui_and_telemetry() {
        let mut bar = BadassRankBonuses::default();
        bar.add_pct(BadassStatKind::MaxHealth, 10.0);
        bar.add_pct(BadassStatKind::ShieldCapacity, 20.0);
        bar.add_pct(BadassStatKind::GunDamage, 15.0);
        bar.add_pct(BadassStatKind::ReloadSpeed, 25.0);

        let prog = PlayerProgressionState::new_maya(8, 200.0, &bar);
        let inputs = CombatStatInputs {
            base_shield_capacity: 200.0,
            base_gun_damage: 100.0,
            base_reload_time_sec: 2.0,
            skill_gun_damage_pct: 20.0,
            ..CombatStatInputs::default()
        };

        let sheet = CombatStatSheet::compute(&prog, &inputs, &bar);
        assert_eq!(sheet.level, 8);
        assert_eq!(sheet.unspent_skill_points, 4); // L5, L6, L7, L8
        assert!((sheet.effective_shield_capacity - 240.0).abs() < 1e-3);
        // 100 * 1.20 (skill) * 1.15 (BAR) = 138.0
        assert!((sheet.effective_gun_damage - 138.0).abs() < 1e-3);
        // 2.0 / 1.25 = 1.60 s
        assert!((sheet.effective_reload_time_sec - 1.60).abs() < 1e-3);

        let ui = sheet.format_ui_lines();
        assert_eq!(ui.len(), 5);
        assert!(ui[0].contains("Level 8 / 80"));
        assert!(ui[0].contains("Skill Points: 4"));
        assert!(ui[0].contains("BAR: ON"));
        assert!(ui[2].contains("Shield: 240.0"));
        assert!(ui[3].contains("Gun Dmg: 138.0"));

        let telem = sheet.format_telemetry_line();
        assert!(telem.contains("lvl=8/80"));
        assert!(telem.contains("sp=4"));
        assert!(telem.contains("bar=on"));
        assert!(telem.contains("dmg=138.0"));
        assert!(!telem.contains("nan") && !telem.contains("inf"));
    }
}
