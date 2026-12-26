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

/// Returns `true` when Maya's action skill (Phaselock) and skill points are unlocked (`level >= 5`;
/// `UNVERIFIED`).
pub const fn action_skill_unlocked_at_level(level: u8) -> bool {
    level >= FIRST_SKILL_POINT_LEVEL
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
        } else {
            self.total_xp = self.total_xp.min(xp_threshold_for_level(self.max_level));
        }
        self.recompute_caps(bar);
        self.health = self.health.clamp(0.0, self.max_health);
        self.shield = self.shield.clamp(0.0, self.max_shield);
        self
    }

    /// Returns `true` once Maya has reached Level 5 (Phaselock & skill point unlock; `UNVERIFIED`).
    pub const fn is_action_skill_unlocked(&self) -> bool {
        action_skill_unlocked_at_level(self.level)
    }

    /// Applies positive finite damage against `shield` first, spilling any remainder into `health`,
    /// never producing `NaN`, `Inf`, or negative pools. Returns `true` if `health` reached `0.0`.
    pub fn apply_damage(&mut self, amount: f32) -> bool {
        if !amount.is_finite() || amount <= 0.0 {
            return false;
        }
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.max_shield = sanitize_non_neg_f32(self.max_shield, 0.0, 1e9);
        self.shield = sanitize_non_neg_f32(self.shield, 0.0, self.max_shield);
        self.health = sanitize_non_neg_f32(self.health, 0.0, self.max_health);

        let absorbed = amount.min(self.shield);
        self.shield = (self.shield - absorbed).max(0.0);
        let spill = (amount - absorbed).max(0.0);
        self.health = (self.health - spill).clamp(0.0, self.max_health);
        self.health <= 0.0
    }

    /// Restores positive finite `amount` of health, clamped to `0.0..=max_health`.
    pub fn heal(&mut self, amount: f32) {
        if !amount.is_finite() || amount <= 0.0 {
            return;
        }
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        let cur = sanitize_non_neg_f32(self.health, 0.0, self.max_health);
        self.health = (cur + amount).clamp(0.0, self.max_health);
    }

    /// Restores both `health` and `shield` to their sanitized maxima (e.g. on New-U respawn).
    pub fn restore_full(&mut self) {
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.max_shield = sanitize_non_neg_f32(self.max_shield, 0.0, 1e9);
        self.health = self.max_health;
        self.shield = self.max_shield;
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

// =================================================================================================
// Wave 5B: Shield Capacity / Recharge Delay / Recharge Rate, Elemental Resistance & DoT Application
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED host stand-in vitals runtime (`AGENTS.md` rules 4 & 7).
// =================================================================================================

/// Maximum single-step delta (seconds) accepted by [`PlayerVitalsState::step`] before clamping,
/// preventing extreme `dt` spikes (`f32::MAX`) from corrupting shield recharge or DoT timers
/// (`UNVERIFIED`).
pub const MAX_VITALS_STEP_DT_SEC: f32 = 60.0;

/// Maximum duration (seconds) accepted for any single status DoT application (`UNVERIFIED`).
pub const MAX_DOT_DURATION_SEC: f32 = 30.0;

/// Damage element channel for player shield/health resistance and elemental DoTs (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatElement {
    Kinetic,
    Fire,
    Shock,
    Corrosive,
    Explosive,
    Slag,
}

impl StatElement {
    /// Fixed DoT slot index `0..4` for elemental status effects (`None` for non-DoT channels).
    pub const fn dot_slot(self) -> Option<usize> {
        match self {
            Self::Fire => Some(0),
            Self::Shock => Some(1),
            Self::Corrosive => Some(2),
            Self::Slag => Some(3),
            Self::Kinetic | Self::Explosive => None,
        }
    }
}

/// Per-element fractional damage resistance in `0.0..=1.0` (`0.0` = no reduction, `1.0` = immune,
/// e.g. Inflammable / Grounded / Alkaline shields; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ElementalResistances {
    pub fire: f32,
    pub shock: f32,
    pub corrosive: f32,
    pub explosive: f32,
    pub slag: f32,
}

impl ElementalResistances {
    fn sanitize_unit_resist(v: f32) -> f32 {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Returns a sanitized copy with every resistance finite and clamped to `0.0..=1.0`.
    pub fn sanitized(&self) -> Self {
        Self {
            fire: Self::sanitize_unit_resist(self.fire),
            shock: Self::sanitize_unit_resist(self.shock),
            corrosive: Self::sanitize_unit_resist(self.corrosive),
            explosive: Self::sanitize_unit_resist(self.explosive),
            slag: Self::sanitize_unit_resist(self.slag),
        }
    }

    /// Fractional resistance (`0.0..=1.0`) for `element` (`0.0` for `Kinetic`).
    pub fn resistance_for(&self, element: StatElement) -> f32 {
        match element {
            StatElement::Kinetic => 0.0,
            StatElement::Fire => Self::sanitize_unit_resist(self.fire),
            StatElement::Shock => Self::sanitize_unit_resist(self.shock),
            StatElement::Corrosive => Self::sanitize_unit_resist(self.corrosive),
            StatElement::Explosive => Self::sanitize_unit_resist(self.explosive),
            StatElement::Slag => Self::sanitize_unit_resist(self.slag),
        }
    }

    /// Post-resistance damage multiplier (`1.0 - resistance`, in `0.0..=1.0`).
    pub fn damage_multiplier(&self, element: StatElement) -> f32 {
        (1.0 - self.resistance_for(element)).clamp(0.0, 1.0)
    }
}

/// Active elemental damage-over-time (DoT) status ticking on [`PlayerVitalsState`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveStatusDot {
    pub element: StatElement,
    pub dps: f32,
    pub remaining_sec: f32,
}

/// Equipped shield parameters driving [`PlayerVitalsState`] recharge delay and rate (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShieldRechargeConfig {
    pub capacity: f32,
    pub recharge_rate_per_sec: f32,
    pub recharge_delay_sec: f32,
}

impl Default for ShieldRechargeConfig {
    fn default() -> Self {
        Self {
            capacity: 60.0,
            recharge_rate_per_sec: 12.0,
            recharge_delay_sec: 3.5,
        }
    }
}

impl ShieldRechargeConfig {
    /// Returns a strictly finite, non-negative, bounded copy of this shield config.
    pub fn sanitized(&self) -> Self {
        Self {
            capacity: sanitize_non_neg_f32(self.capacity, 0.0, 1e9),
            recharge_rate_per_sec: sanitize_non_neg_f32(self.recharge_rate_per_sec, 0.0, 1e9),
            recharge_delay_sec: sanitize_non_neg_f32(self.recharge_delay_sec, 0.0, 60.0),
        }
    }

    /// Builds a sanitized shield config directly from a computed [`CombatStatSheet`].
    pub fn from_stat_sheet(sheet: &CombatStatSheet) -> Self {
        Self {
            capacity: sheet.effective_shield_capacity,
            recharge_rate_per_sec: sheet.effective_shield_recharge_rate,
            recharge_delay_sec: sheet.effective_shield_recharge_delay_sec,
        }
        .sanitized()
    }
}

/// Result of one [`PlayerVitalsState::apply_damage`] or [`PlayerVitalsState::step`] call (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShieldDamageReport {
    pub shield_absorbed: f32,
    pub health_damage: f32,
    pub shield_broke: bool,
    pub depleted_health: bool,
}

/// Zero-allocation runtime player vitals controller tracking Health, Shield capacity/delay/rate,
/// elemental resistances, and active elemental DoTs with strict `NaN`/`Inf`/negative guards
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerVitalsState {
    pub health: f32,
    pub max_health: f32,
    pub shield: f32,
    pub shield_config: ShieldRechargeConfig,
    pub recharge_delay_remaining_sec: f32,
    pub resistances: ElementalResistances,
    active_dots: [Option<ActiveStatusDot>; 4],
}

impl PlayerVitalsState {
    /// Initializes player vitals at full health and shield with zero active DoTs (`UNVERIFIED`).
    pub fn new(
        max_health: f32,
        shield_config: ShieldRechargeConfig,
        resistances: ElementalResistances,
    ) -> Self {
        let safe_max_hp = sanitize_pos_f32(max_health, MAYA_BASE_HEALTH_L1, 1e9);
        let safe_shield = shield_config.sanitized();
        let safe_res = resistances.sanitized();
        Self {
            health: safe_max_hp,
            max_health: safe_max_hp,
            shield: safe_shield.capacity,
            shield_config: safe_shield,
            recharge_delay_remaining_sec: 0.0,
            resistances: safe_res,
            active_dots: [None; 4],
        }
    }

    /// Builds vitals synced to a [`PlayerProgressionState`] and [`CombatStatSheet`] (`UNVERIFIED`).
    pub fn from_progression_and_sheet(
        progression: &PlayerProgressionState,
        sheet: &CombatStatSheet,
        resistances: ElementalResistances,
    ) -> Self {
        let safe_max_hp = sanitize_pos_f32(sheet.effective_max_health, MAYA_BASE_HEALTH_L1, 1e9);
        let safe_shield = ShieldRechargeConfig::from_stat_sheet(sheet);
        let safe_res = resistances.sanitized();
        Self {
            health: sanitize_non_neg_f32(progression.health, safe_max_hp, safe_max_hp),
            max_health: safe_max_hp,
            shield: sanitize_non_neg_f32(progression.shield, safe_shield.capacity, safe_shield.capacity),
            shield_config: safe_shield,
            recharge_delay_remaining_sec: 0.0,
            resistances: safe_res,
            active_dots: [None; 4],
        }
    }

    /// Resyncs caps from `sheet` without resetting active recharge delay or DoTs, clamping current
    /// health and shield strictly to finite bounds.
    pub fn sync_from_stat_sheet(&mut self, sheet: &CombatStatSheet) {
        self.max_health = sanitize_pos_f32(sheet.effective_max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.shield_config = ShieldRechargeConfig::from_stat_sheet(sheet);
        self.health = sanitize_non_neg_f32(self.health, 0.0, self.max_health);
        self.shield = sanitize_non_neg_f32(self.shield, 0.0, self.shield_config.capacity);
        self.recharge_delay_remaining_sec = sanitize_non_neg_f32(
            self.recharge_delay_remaining_sec,
            0.0,
            self.shield_config.recharge_delay_sec,
        );
    }

    /// Applies `raw_amount` damage of `element`, reduced by [`ElementalResistances`], draining
    /// shield before health and restarting shield recharge delay on any positive hit.
    ///
    /// Rejects `NaN`, `Inf`, and `<= 0.0` damage with zero state mutation (`UNVERIFIED`).
    pub fn apply_damage(&mut self, raw_amount: f32, element: StatElement) -> ShieldDamageReport {
        if !raw_amount.is_finite() || raw_amount <= 0.0 {
            return ShieldDamageReport::default();
        }
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.shield_config = self.shield_config.sanitized();
        self.resistances = self.resistances.sanitized();
        self.health = sanitize_non_neg_f32(self.health, 0.0, self.max_health);
        self.shield = sanitize_non_neg_f32(self.shield, 0.0, self.shield_config.capacity);

        let mult = self.resistances.damage_multiplier(element);
        let effective = raw_amount * mult;
        if !effective.is_finite() || effective <= 0.0 {
            return ShieldDamageReport::default();
        }

        // Any damage taken restarts shield recharge delay.
        self.recharge_delay_remaining_sec = self.shield_config.recharge_delay_sec;

        let prev_shield = self.shield;
        let shield_absorbed = effective.min(self.shield);
        self.shield = (self.shield - shield_absorbed).max(0.0);
        let shield_broke = prev_shield > 0.0 && self.shield <= 0.0;

        let spill = (effective - shield_absorbed).max(0.0);
        let prev_health = self.health;
        self.health = (self.health - spill).clamp(0.0, self.max_health);
        let health_damage = (prev_health - self.health).max(0.0);

        ShieldDamageReport {
            shield_absorbed,
            health_damage,
            shield_broke,
            depleted_health: self.health <= 0.0,
        }
    }

    /// Applies (or refreshes) an elemental DoT (`Fire`, `Shock`, `Corrosive`, `Slag`).
    ///
    /// Rejects non-DoT elements (`Kinetic`, `Explosive`), non-finite or `<= 0.0` `dps`/`duration_sec`,
    /// or full immunity (`resistance >= 1.0`). Returns `true` when accepted (`UNVERIFIED`).
    pub fn apply_dot(&mut self, element: StatElement, dps: f32, duration_sec: f32) -> bool {
        let Some(slot_idx) = element.dot_slot() else {
            return false;
        };
        if !dps.is_finite() || dps <= 0.0 || !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        self.resistances = self.resistances.sanitized();
        if self.resistances.damage_multiplier(element) <= 0.0 {
            return false;
        }
        let safe_dps = dps.min(1e9);
        let safe_dur = duration_sec.min(MAX_DOT_DURATION_SEC);
        let updated = match self.active_dots[slot_idx] {
            Some(existing) => ActiveStatusDot {
                element,
                dps: existing.dps.max(safe_dps),
                remaining_sec: existing.remaining_sec.max(safe_dur),
            },
            None => ActiveStatusDot {
                element,
                dps: safe_dps,
                remaining_sec: safe_dur,
            },
        };
        self.active_dots[slot_idx] = Some(updated);
        true
    }

    /// Returns the currently active DoT for `element`, if any.
    pub fn active_dot(&self, element: StatElement) -> Option<ActiveStatusDot> {
        element.dot_slot().and_then(|idx| self.active_dots[idx])
    }

    /// Clears all active elemental DoTs (e.g. on Second Wind, New-U respawn, or map transition).
    pub fn clear_dots(&mut self) {
        self.active_dots = [None; 4];
    }

    /// Steps active elemental DoTs and shield recharge delay / recharge rate by `dt_sec`.
    ///
    /// - Rejects `NaN`, `Inf`, and `<= 0.0` `dt_sec`; clamps spikes to [`MAX_VITALS_STEP_DT_SEC`].
    /// - Active DoTs tick first and keep shield recharge delay reset while dealing damage.
    /// - Once no DoT deals damage on this tick, counts down `recharge_delay_remaining_sec` and
    ///   carries any remaining `dt` smoothly into `shield += recharge_rate_per_sec * dt`, clamped
    ///   to `shield_config.capacity` (`UNVERIFIED`).
    pub fn step(&mut self, dt_sec: f32) -> ShieldDamageReport {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return ShieldDamageReport::default();
        }
        let dt = dt_sec.min(MAX_VITALS_STEP_DT_SEC);
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.shield_config = self.shield_config.sanitized();
        self.health = sanitize_non_neg_f32(self.health, 0.0, self.max_health);
        self.shield = sanitize_non_neg_f32(self.shield, 0.0, self.shield_config.capacity);
        self.recharge_delay_remaining_sec = sanitize_non_neg_f32(
            self.recharge_delay_remaining_sec,
            0.0,
            self.shield_config.recharge_delay_sec,
        );

        let mut total_report = ShieldDamageReport::default();
        let mut any_dot_hit = false;

        for idx in 0..self.active_dots.len() {
            if let Some(mut dot) = self.active_dots[idx] {
                if !dot.dps.is_finite()
                    || dot.dps <= 0.0
                    || !dot.remaining_sec.is_finite()
                    || dot.remaining_sec <= 0.0
                {
                    self.active_dots[idx] = None;
                    continue;
                }
                let tick_dt = dt.min(dot.remaining_sec);
                let raw_tick_dmg = dot.dps * tick_dt;
                let rep = self.apply_damage(raw_tick_dmg, dot.element);
                if rep.shield_absorbed > 0.0 || rep.health_damage > 0.0 {
                    any_dot_hit = true;
                    total_report.shield_absorbed += rep.shield_absorbed;
                    total_report.health_damage += rep.health_damage;
                    total_report.shield_broke |= rep.shield_broke;
                    total_report.depleted_health |= rep.depleted_health;
                }
                dot.remaining_sec = (dot.remaining_sec - tick_dt).max(0.0);
                self.active_dots[idx] = if dot.remaining_sec > 0.0 {
                    Some(dot)
                } else {
                    None
                };
            }
        }

        if !any_dot_hit && self.shield < self.shield_config.capacity {
            let mut recharge_dt = dt;
            if self.recharge_delay_remaining_sec > 0.0 {
                let consumed = recharge_dt.min(self.recharge_delay_remaining_sec);
                self.recharge_delay_remaining_sec =
                    (self.recharge_delay_remaining_sec - consumed).max(0.0);
                recharge_dt = (recharge_dt - consumed).max(0.0);
            }
            if recharge_dt > 0.0 && self.shield_config.recharge_rate_per_sec > 0.0 {
                let gain = self.shield_config.recharge_rate_per_sec * recharge_dt;
                if gain.is_finite() && gain > 0.0 {
                    self.shield = (self.shield + gain).clamp(0.0, self.shield_config.capacity);
                }
            }
        }

        total_report
    }

    /// Heals `health` by positive finite `amount`, clamped to `0.0..=max_health`.
    pub fn heal(&mut self, amount: f32) {
        if !amount.is_finite() || amount <= 0.0 {
            return;
        }
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        let cur = sanitize_non_neg_f32(self.health, 0.0, self.max_health);
        self.health = (cur + amount).clamp(0.0, self.max_health);
    }

    /// Restores full health & shield and clears recharge delay and all active DoTs (e.g. New-U
    /// respawn or level-up refill).
    pub fn restore_full(&mut self) {
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.shield_config = self.shield_config.sanitized();
        self.health = self.max_health;
        self.shield = self.shield_config.capacity;
        self.recharge_delay_remaining_sec = 0.0;
        self.clear_dots();
    }

    /// Applies Second Wind health/shield fraction recovery and clears active DoTs & recharge delay.
    pub fn apply_second_wind(&mut self, health_frac: f32, shield_frac: f32) {
        self.max_health = sanitize_pos_f32(self.max_health, MAYA_BASE_HEALTH_L1, 1e9);
        self.shield_config = self.shield_config.sanitized();
        let hf = if health_frac.is_finite() {
            health_frac.clamp(0.0, 1.0)
        } else {
            0.25
        };
        let sf = if shield_frac.is_finite() {
            shield_frac.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.health = (self.max_health * hf).clamp(0.0, self.max_health);
        self.shield = (self.shield_config.capacity * sf).clamp(0.0, self.shield_config.capacity);
        self.recharge_delay_remaining_sec = 0.0;
        self.clear_dots();
    }
}

/// Host stand-in full-shield comparison epsilon used by [`ShieldArchetype::try_fire_amp_shot`] and
/// [`ShieldArchetype::notify_shield_recharged`] (**UNVERIFIED**).
pub const SHIELD_ARCHETYPE_FULL_EPS: f32 = 1e-4;

/// Host stand-in upper bound for [`ShieldArchetype`] Nova blast radius, uu (**UNVERIFIED**).
pub const MAX_SHIELD_NOVA_RADIUS_UU: f32 = 10_000.0;

/// Host stand-in recharge delay multiplier for [`ShieldArchetype::TedioreFastRecharge`] (**UNVERIFIED**).
pub const TEDIORE_FAST_RECHARGE_DELAY_MULT: f32 = 0.55;

/// First-hour shield archetype behavior descriptor (**UNVERIFIED** host stand-in; `AGENTS.md` rules 4 & 7).
///
/// Covers `Standard`, `Amp`, `Nova`, `Spike`, `Turtle`, `Booster`, and `TedioreFastRecharge` with strictly
/// finite, bounds-clamped, zero-panic combat helpers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum ShieldArchetype {
    #[default]
    Standard,
    /// Grants bonus `amp_damage` and drains `amp_drain` **only** when fired at full shield (`UNVERIFIED`).
    Amp { amp_damage: f32, amp_drain: f32 },
    /// Emits a one-shot elemental nova on full depletion; re-arms **only** after full recharge (`UNVERIFIED`).
    Nova {
        element: StatElement,
        nova_damage: f32,
        nova_radius_uu: f32,
        armed: bool,
    },
    /// Reflects elemental `spike_damage` to melee attackers while shield charge remains `> 0.0` (`UNVERIFIED`).
    Spike {
        element: StatElement,
        spike_damage: f32,
    },
    /// Trades maximum health (`max_hp_penalty`, clamped so max HP stays `>= 1.0`) for higher capacity (`UNVERIFIED`).
    Turtle { max_hp_penalty: f32 },
    /// Rolls a shield-restore booster drop (`restore_frac` of `max_shield`) on hit (`UNVERIFIED`).
    Booster { drop_chance: f32, restore_frac: f32 },
    /// Fast-recharge Tediore shield variant with reduced recharge delay (`UNVERIFIED`).
    TedioreFastRecharge,
}

impl ShieldArchetype {
    /// Returns a strictly finite, non-negative, bounds-clamped copy of this archetype (`UNVERIFIED`).
    pub fn sanitized(self) -> Self {
        match self {
            Self::Standard => Self::Standard,
            Self::Amp { amp_damage, amp_drain } => Self::Amp {
                amp_damage: sanitize_non_neg_f32(amp_damage, 0.0, 1e9),
                amp_drain: sanitize_non_neg_f32(amp_drain, 0.0, 1e9),
            },
            Self::Nova {
                element,
                nova_damage,
                nova_radius_uu,
                armed,
            } => Self::Nova {
                element,
                nova_damage: sanitize_non_neg_f32(nova_damage, 0.0, 1e9),
                nova_radius_uu: sanitize_non_neg_f32(nova_radius_uu, 0.0, MAX_SHIELD_NOVA_RADIUS_UU),
                armed,
            },
            Self::Spike {
                element,
                spike_damage,
            } => Self::Spike {
                element,
                spike_damage: sanitize_non_neg_f32(spike_damage, 0.0, 1e9),
            },
            Self::Turtle { max_hp_penalty } => Self::Turtle {
                max_hp_penalty: sanitize_non_neg_f32(max_hp_penalty, 0.0, 1e9),
            },
            Self::Booster {
                drop_chance,
                restore_frac,
            } => Self::Booster {
                drop_chance: sanitize_non_neg_f32(drop_chance, 0.0, 1.0),
                restore_frac: sanitize_non_neg_f32(restore_frac, 0.0, 1.0),
            },
            Self::TedioreFastRecharge => Self::TedioreFastRecharge,
        }
    }

    /// Evaluates an Amp shot, returning `(bonus_damage, next_shield)`.
    ///
    /// Fires **only** when `current_shield >= max_shield` (within [`SHIELD_ARCHETYPE_FULL_EPS`]) with finite
    /// positive `max_shield` and positive `amp_damage` (`UNVERIFIED`). Non-finite inputs return `(0.0, 0.0)`
    /// safely without mutating caller expectations.
    pub fn try_fire_amp_shot(&self, current_shield: f32, max_shield: f32) -> (f32, f32) {
        if !max_shield.is_finite() || max_shield <= 0.0 {
            return (0.0, 0.0);
        }
        let safe_max = max_shield.min(1e9);
        let safe_cur = sanitize_non_neg_f32(current_shield, 0.0, safe_max);
        if safe_cur + SHIELD_ARCHETYPE_FULL_EPS < safe_max {
            return (0.0, safe_cur);
        }
        match *self {
            Self::Amp { amp_damage, amp_drain } => {
                let dmg = sanitize_non_neg_f32(amp_damage, 0.0, 1e9);
                if dmg <= 0.0 {
                    return (0.0, safe_cur);
                }
                let drain = sanitize_non_neg_f32(amp_drain, 0.0, safe_max);
                let next = (safe_cur - drain).clamp(0.0, safe_max);
                (dmg, next)
            }
            _ => (0.0, safe_cur),
        }
    }

    /// Triggers a one-shot Nova blast on full depletion (`prev_shield > 0.0 && new_shield <= 0.0`) when
    /// `armed == true`, disarming the shield until [`Self::notify_shield_recharged`] observes full recharge
    /// (`UNVERIFIED`).
    ///
    /// Returns `Some((element, nova_damage, nova_radius_uu))` on the firing transition, otherwise `None`.
    pub fn try_trigger_nova(
        &mut self,
        prev_shield: f32,
        new_shield: f32,
    ) -> Option<(StatElement, f32, f32)> {
        if !prev_shield.is_finite() || !new_shield.is_finite() {
            return None;
        }
        if !(prev_shield > 0.0 && new_shield <= 0.0) {
            return None;
        }
        match self {
            Self::Nova {
                element,
                nova_damage,
                nova_radius_uu,
                armed,
            } if *armed => {
                let dmg = sanitize_non_neg_f32(*nova_damage, 0.0, 1e9);
                let rad = sanitize_non_neg_f32(*nova_radius_uu, 0.0, MAX_SHIELD_NOVA_RADIUS_UU);
                if dmg <= 0.0 || rad <= 0.0 {
                    return None;
                }
                *armed = false;
                Some((*element, dmg, rad))
            }
            _ => None,
        }
    }

    /// Notifies the shield of its current charge level; re-arms [`Self::Nova`] **only** when
    /// `current_shield >= max_shield` (within [`SHIELD_ARCHETYPE_FULL_EPS`]) with finite positive `max_shield`
    /// (`UNVERIFIED`).
    ///
    /// Returns `true` if a disarmed Nova transitioned back to `armed = true`.
    pub fn notify_shield_recharged(&mut self, current_shield: f32, max_shield: f32) -> bool {
        if !current_shield.is_finite() || !max_shield.is_finite() || max_shield <= 0.0 {
            return false;
        }
        if current_shield + SHIELD_ARCHETYPE_FULL_EPS < max_shield {
            return false;
        }
        if let Self::Nova { armed, .. } = self
            && !*armed
        {
            *armed = true;
            return true;
        }
        false
    }

    /// Returns Spike melee reflection `(element, spike_damage)` when `current_shield > 0.0` and finite
    /// (`UNVERIFIED`).
    pub fn spike_melee_reflection(&self, current_shield: f32) -> Option<(StatElement, f32)> {
        if !current_shield.is_finite() || current_shield <= 0.0 {
            return None;
        }
        match *self {
            Self::Spike {
                element,
                spike_damage,
            } => {
                let dmg = sanitize_non_neg_f32(spike_damage, 0.0, 1e9);
                if dmg > 0.0 {
                    Some((element, dmg))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Applies a Turtle shield's max-health penalty to `base_max_hp`, clamping the result strictly `>= 1.0`
    /// (`UNVERIFIED`). Non-finite or non-positive `base_max_hp` sanitizes to `1.0`.
    pub fn apply_turtle_max_hp(&self, base_max_hp: f32) -> f32 {
        let base = sanitize_pos_f32(base_max_hp, 1.0, 1e9).max(1.0);
        match *self {
            Self::Turtle { max_hp_penalty } => {
                let penalty = sanitize_non_neg_f32(max_hp_penalty, 0.0, 1e9);
                (base - penalty).max(1.0)
            }
            _ => base,
        }
    }

    /// Rolls a Booster shield pickup restore amount (`max_shield * restore_frac`) when `roll_01` is in
    /// `[0.0, drop_chance)` with finite non-negative `current_shield` and positive `max_shield` (`UNVERIFIED`).
    pub fn roll_booster_pickup(
        &self,
        current_shield: f32,
        max_shield: f32,
        roll_01: f32,
    ) -> Option<f32> {
        if !current_shield.is_finite()
            || current_shield < 0.0
            || !max_shield.is_finite()
            || max_shield <= 0.0
            || !roll_01.is_finite()
            || roll_01 < 0.0
        {
            return None;
        }
        match *self {
            Self::Booster {
                drop_chance,
                restore_frac,
            } => {
                let chance = sanitize_non_neg_f32(drop_chance, 0.0, 1.0);
                let frac = sanitize_non_neg_f32(restore_frac, 0.0, 1.0);
                if chance <= 0.0 || frac <= 0.0 || roll_01 >= chance {
                    return None;
                }
                let safe_max = max_shield.min(1e9);
                let restore = (safe_max * frac).clamp(0.0, safe_max);
                if restore > 0.0 {
                    Some(restore)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// True for [`Self::TedioreFastRecharge`] (`UNVERIFIED`).
    pub const fn is_tediore_fast_recharge(&self) -> bool {
        matches!(self, Self::TedioreFastRecharge)
    }

    /// Recharge delay multiplier for this archetype (`0.55` for [`Self::TedioreFastRecharge`], `1.0` otherwise;
    /// **UNVERIFIED**).
    pub const fn recharge_delay_multiplier(&self) -> f32 {
        match self {
            Self::TedioreFastRecharge => TEDIORE_FAST_RECHARGE_DELAY_MULT,
            _ => 1.0,
        }
    }
}

// =================================================================================================
// Wave 25B #1: PlayerCombatStatsBreakdown (Base + Maya Skills + Class Mod + Relic + Badass 14-Stat)
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED host stand-in combat stat aggregation (`AGENTS.md` rules 4 & 7).
// All percentage caps, stacking rules (additive within each multiplier bucket, inverse scaling for
// delay/reload/spread/recoil), and floor bounds are finite-guarded clean-room host stand-ins.
// =================================================================================================

/// Maximum bonus percentage accepted from any single modifier source (`UNVERIFIED`).
pub const MAX_SOURCE_BONUS_PCT: f32 = 1000.0;

/// Minimum non-zero reload duration (seconds) after inverse reload-speed scaling so downstream
/// callers never encounter division-by-zero (`UNVERIFIED`).
pub const MIN_RELOAD_DURATION_SEC: f32 = 0.05;

/// Maximum effective fire rate (rounds per second) cap (`UNVERIFIED`).
pub const MAX_EFFECTIVE_FIRE_RATE_RPS: f32 = 500.0;

/// Maximum numeric stat value cap for health, damage, shield capacity, and recharge rate
/// (`UNVERIFIED`).
pub const MAX_EFFECTIVE_STAT_VALUE: f32 = 1.0e9;

/// Maximum shield recharge delay (seconds) (`UNVERIFIED`).
pub const MAX_SHIELD_DELAY_SEC: f32 = 60.0;

/// Additive percentage modifiers (`15.0` = `+15%`) contributed by one source such as Maya's
/// skill trees, an equipped Class Mod, or an equipped Relic (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CombatModifierSource {
    pub max_health_pct: f32,
    pub shield_capacity_pct: f32,
    pub shield_recharge_rate_pct: f32,
    pub shield_recharge_delay_pct: f32,
    pub gun_damage_pct: f32,
    pub gun_accuracy_pct: f32,
    pub recoil_reduction_pct: f32,
    pub fire_rate_pct: f32,
    pub reload_speed_pct: f32,
    pub elemental_effect_chance_pct: f32,
    pub elemental_effect_damage_pct: f32,
    pub crit_damage_pct: f32,
    pub grenade_damage_pct: f32,
    pub melee_damage_pct: f32,
}

impl CombatModifierSource {
    /// Returns a copy with every field guaranteed finite and clamped to `0.0..=MAX_SOURCE_BONUS_PCT`.
    pub fn sanitized(&self) -> Self {
        Self {
            max_health_pct: sanitize_pct(self.max_health_pct, MAX_SOURCE_BONUS_PCT),
            shield_capacity_pct: sanitize_pct(self.shield_capacity_pct, MAX_SOURCE_BONUS_PCT),
            shield_recharge_rate_pct: sanitize_pct(
                self.shield_recharge_rate_pct,
                MAX_SOURCE_BONUS_PCT,
            ),
            shield_recharge_delay_pct: sanitize_pct(
                self.shield_recharge_delay_pct,
                MAX_SOURCE_BONUS_PCT,
            ),
            gun_damage_pct: sanitize_pct(self.gun_damage_pct, MAX_SOURCE_BONUS_PCT),
            gun_accuracy_pct: sanitize_pct(self.gun_accuracy_pct, MAX_SOURCE_BONUS_PCT),
            recoil_reduction_pct: sanitize_pct(self.recoil_reduction_pct, MAX_SOURCE_BONUS_PCT),
            fire_rate_pct: sanitize_pct(self.fire_rate_pct, MAX_SOURCE_BONUS_PCT),
            reload_speed_pct: sanitize_pct(self.reload_speed_pct, MAX_SOURCE_BONUS_PCT),
            elemental_effect_chance_pct: sanitize_pct(
                self.elemental_effect_chance_pct,
                MAX_SOURCE_BONUS_PCT,
            ),
            elemental_effect_damage_pct: sanitize_pct(
                self.elemental_effect_damage_pct,
                MAX_SOURCE_BONUS_PCT,
            ),
            crit_damage_pct: sanitize_pct(self.crit_damage_pct, MAX_SOURCE_BONUS_PCT),
            grenade_damage_pct: sanitize_pct(self.grenade_damage_pct, MAX_SOURCE_BONUS_PCT),
            melee_damage_pct: sanitize_pct(self.melee_damage_pct, MAX_SOURCE_BONUS_PCT),
        }
    }
}

/// Complete 14-stat Badass Rank percentage bonus bundle (the 13 stats in [`BadassRankBonuses`]
/// plus `recoil_reduction_pct`; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Badass14StatBonuses {
    pub enabled: bool,
    pub max_health_pct: f32,
    pub shield_capacity_pct: f32,
    pub shield_recharge_rate_pct: f32,
    pub shield_recharge_delay_pct: f32,
    pub gun_damage_pct: f32,
    pub gun_accuracy_pct: f32,
    pub recoil_reduction_pct: f32,
    pub fire_rate_pct: f32,
    pub reload_speed_pct: f32,
    pub elemental_effect_chance_pct: f32,
    pub elemental_effect_damage_pct: f32,
    pub critical_hit_damage_pct: f32,
    pub grenade_damage_pct: f32,
    pub melee_damage_pct: f32,
}

impl Default for Badass14StatBonuses {
    fn default() -> Self {
        Self {
            enabled: true,
            max_health_pct: 0.0,
            shield_capacity_pct: 0.0,
            shield_recharge_rate_pct: 0.0,
            shield_recharge_delay_pct: 0.0,
            gun_damage_pct: 0.0,
            gun_accuracy_pct: 0.0,
            recoil_reduction_pct: 0.0,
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

impl Badass14StatBonuses {
    /// Total number of Badass Rank stats represented by this bundle (`14`).
    pub const STAT_COUNT: usize = 14;

    /// Builds a 14-stat bundle from an existing [`BadassRankBonuses`] sheet plus recoil reduction.
    pub fn from_bar_and_recoil(bar: &BadassRankBonuses, recoil_reduction_pct: f32) -> Self {
        let s = bar.sanitized();
        Self {
            enabled: s.enabled,
            max_health_pct: s.max_health_pct,
            shield_capacity_pct: s.shield_capacity_pct,
            shield_recharge_rate_pct: s.shield_recharge_rate_pct,
            shield_recharge_delay_pct: s.shield_recharge_delay_pct,
            gun_damage_pct: s.gun_damage_pct,
            gun_accuracy_pct: s.gun_accuracy_pct,
            recoil_reduction_pct: sanitize_pct(recoil_reduction_pct, MAX_BAR_BONUS_PCT),
            fire_rate_pct: s.fire_rate_pct,
            reload_speed_pct: s.reload_speed_pct,
            elemental_effect_chance_pct: s.elemental_effect_chance_pct,
            elemental_effect_damage_pct: s.elemental_effect_damage_pct,
            critical_hit_damage_pct: s.critical_hit_damage_pct,
            grenade_damage_pct: s.grenade_damage_pct,
            melee_damage_pct: s.melee_damage_pct,
        }
    }

    /// Returns a copy with all 14 percentage bonuses sanitized to `0.0..=MAX_BAR_BONUS_PCT`.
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
            recoil_reduction_pct: sanitize_pct(self.recoil_reduction_pct, MAX_BAR_BONUS_PCT),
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

    /// Converts the effective bonuses into a [`CombatModifierSource`] (all zeros when disabled).
    pub fn to_effective_source(&self) -> CombatModifierSource {
        if !self.enabled {
            return CombatModifierSource::default();
        }
        let s = self.sanitized();
        CombatModifierSource {
            max_health_pct: s.max_health_pct,
            shield_capacity_pct: s.shield_capacity_pct,
            shield_recharge_rate_pct: s.shield_recharge_rate_pct,
            shield_recharge_delay_pct: s.shield_recharge_delay_pct,
            gun_damage_pct: s.gun_damage_pct,
            gun_accuracy_pct: s.gun_accuracy_pct,
            recoil_reduction_pct: s.recoil_reduction_pct,
            fire_rate_pct: s.fire_rate_pct,
            reload_speed_pct: s.reload_speed_pct,
            elemental_effect_chance_pct: s.elemental_effect_chance_pct,
            elemental_effect_damage_pct: s.elemental_effect_damage_pct,
            crit_damage_pct: s.critical_hit_damage_pct,
            grenade_damage_pct: s.grenade_damage_pct,
            melee_damage_pct: s.melee_damage_pct,
        }
    }

    /// Returns all 14 Badass Rank stats as `(label, effective_pct)` pairs (zeros when disabled).
    pub fn effective_entries(&self) -> [(&'static str, f32); 14] {
        let s = self.to_effective_source();
        [
            ("Maximum Health", s.max_health_pct),
            ("Shield Capacity", s.shield_capacity_pct),
            ("Shield Recharge Rate", s.shield_recharge_rate_pct),
            ("Shield Recharge Delay", s.shield_recharge_delay_pct),
            ("Gun Damage", s.gun_damage_pct),
            ("Gun Accuracy", s.gun_accuracy_pct),
            ("Recoil Reduction", s.recoil_reduction_pct),
            ("Fire Rate", s.fire_rate_pct),
            ("Reload Speed", s.reload_speed_pct),
            ("Elemental Effect Chance", s.elemental_effect_chance_pct),
            ("Elemental Effect Damage", s.elemental_effect_damage_pct),
            ("Critical Hit Damage", s.crit_damage_pct),
            ("Grenade Damage", s.grenade_damage_pct),
            ("Melee Damage", s.melee_damage_pct),
        ]
    }
}

/// Base weapon, shield, health, elemental, grenade, and melee stats fed into
/// [`PlayerCombatStatsBreakdown::compute`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BaseEquipmentStats {
    pub max_health: f32,
    pub gun_damage: f32,
    pub fire_rate_rps: f32,
    pub reload_duration_sec: f32,
    pub crit_multiplier: f32,
    pub shield_capacity: f32,
    pub shield_recharge_rate: f32,
    pub shield_recharge_delay_sec: f32,
    /// Base status effect chance in `0.0..=1.0`.
    pub elemental_effect_chance: f32,
    pub elemental_effect_damage_dps: f32,
    pub grenade_damage: f32,
    pub melee_damage: f32,
}

impl Default for BaseEquipmentStats {
    fn default() -> Self {
        Self {
            max_health: MAYA_BASE_HEALTH_L1,
            gun_damage: 20.0,
            fire_rate_rps: 4.5,
            reload_duration_sec: 2.2,
            crit_multiplier: 2.0,
            shield_capacity: 60.0,
            shield_recharge_rate: 12.0,
            shield_recharge_delay_sec: 3.5,
            elemental_effect_chance: 0.12,
            elemental_effect_damage_dps: 14.0,
            grenade_damage: 90.0,
            melee_damage: 25.0,
        }
    }
}

impl BaseEquipmentStats {
    /// Returns a strictly finite, non-negative sanitized copy of base equipment stats.
    pub fn sanitized(&self) -> Self {
        Self {
            max_health: sanitize_pos_f32(
                self.max_health,
                MAYA_BASE_HEALTH_L1,
                MAX_EFFECTIVE_STAT_VALUE,
            ),
            gun_damage: sanitize_non_neg_f32(self.gun_damage, 0.0, MAX_EFFECTIVE_STAT_VALUE),
            fire_rate_rps: sanitize_non_neg_f32(
                self.fire_rate_rps,
                0.0,
                MAX_EFFECTIVE_FIRE_RATE_RPS,
            ),
            reload_duration_sec: sanitize_pos_f32(
                self.reload_duration_sec,
                MIN_RELOAD_DURATION_SEC,
                MAX_SHIELD_DELAY_SEC,
            )
            .max(MIN_RELOAD_DURATION_SEC),
            crit_multiplier: sanitize_pos_f32(self.crit_multiplier, 1.0, 100.0),
            shield_capacity: sanitize_non_neg_f32(
                self.shield_capacity,
                0.0,
                MAX_EFFECTIVE_STAT_VALUE,
            ),
            shield_recharge_rate: sanitize_non_neg_f32(
                self.shield_recharge_rate,
                0.0,
                MAX_EFFECTIVE_STAT_VALUE,
            ),
            shield_recharge_delay_sec: sanitize_non_neg_f32(
                self.shield_recharge_delay_sec,
                0.0,
                MAX_SHIELD_DELAY_SEC,
            ),
            elemental_effect_chance: sanitize_non_neg_f32(self.elemental_effect_chance, 0.0, 1.0),
            elemental_effect_damage_dps: sanitize_non_neg_f32(
                self.elemental_effect_damage_dps,
                0.0,
                MAX_EFFECTIVE_STAT_VALUE,
            ),
            grenade_damage: sanitize_non_neg_f32(
                self.grenade_damage,
                0.0,
                MAX_EFFECTIVE_STAT_VALUE,
            ),
            melee_damage: sanitize_non_neg_f32(self.melee_damage, 0.0, MAX_EFFECTIVE_STAT_VALUE),
        }
    }
}

/// One row showing the exact source-by-source breakdown for a single stat (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatContributionLine {
    pub stat_name: &'static str,
    pub base_value: f32,
    pub skill_pct: f32,
    pub class_mod_pct: f32,
    pub relic_pct: f32,
    pub badass_pct: f32,
    pub effective_value: f32,
    /// `true` when positive percentage bonuses reduce the effective value via `1 / (1 + sum/100)`.
    pub inverse_scaling: bool,
}

fn safe_direct_scale(base: f32, total_pct: f32, max_out: f32) -> f32 {
    let pct = if total_pct.is_finite() && total_pct > 0.0 {
        total_pct
    } else {
        0.0
    };
    let mult = 1.0 + pct / 100.0;
    let out = base * mult;
    if out.is_finite() && out >= 0.0 {
        out.min(max_out)
    } else {
        base.clamp(0.0, max_out)
    }
}

fn safe_inverse_scale(base: f32, total_pct: f32, min_out: f32, max_out: f32) -> f32 {
    let pct = if total_pct.is_finite() && total_pct > 0.0 {
        total_pct
    } else {
        0.0
    };
    let denom = (1.0 + pct / 100.0).max(1.0);
    let out = base / denom;
    if out.is_finite() && out >= 0.0 {
        out.clamp(min_out, max_out)
    } else {
        base.clamp(min_out, max_out)
    }
}

fn sum_pct4(a: f32, b: f32, c: f32, d: f32) -> f32 {
    let total = a + b + c + d;
    if total.is_finite() && total > 0.0 {
        total
    } else {
        0.0
    }
}

/// Deterministic, finite-guarded combat stat breakdown aggregating base weapon/shield stats +
/// Maya skill modifiers + Class Mod + Relic + Badass 14-stat bonuses (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerCombatStatsBreakdown {
    pub base: BaseEquipmentStats,
    pub maya_skills: CombatModifierSource,
    pub class_mod: CombatModifierSource,
    pub relic: CombatModifierSource,
    pub badass_14: Badass14StatBonuses,
    pub effective_max_health: f32,
    pub effective_gun_damage: f32,
    pub effective_fire_rate_rps: f32,
    pub effective_reload_duration_sec: f32,
    pub effective_crit_multiplier: f32,
    pub effective_gun_accuracy_spread_mult: f32,
    pub effective_recoil_mult: f32,
    pub effective_shield_capacity: f32,
    pub effective_shield_recharge_rate: f32,
    pub effective_shield_recharge_delay_sec: f32,
    pub effective_elemental_effect_chance: f32,
    pub effective_elemental_effect_damage_dps: f32,
    pub effective_grenade_damage: f32,
    pub effective_melee_damage: f32,
    pub effective_dps_estimate: f32,
}

impl PlayerCombatStatsBreakdown {
    /// Aggregates base equipment stats with Maya skills, Class Mod, Relic, and all 14 Badass Rank
    /// bonuses with zero division-by-zero or NaN/Inf leaks (`UNVERIFIED`).
    pub fn compute(
        base: &BaseEquipmentStats,
        maya_skills: &CombatModifierSource,
        class_mod: &CombatModifierSource,
        relic: &CombatModifierSource,
        badass_14: &Badass14StatBonuses,
    ) -> Self {
        let b = base.sanitized();
        let sk = maya_skills.sanitized();
        let cm = class_mod.sanitized();
        let rl = relic.sanitized();
        let bar = badass_14.sanitized();
        let br = bar.to_effective_source();

        let effective_max_health = safe_direct_scale(
            b.max_health,
            sum_pct4(sk.max_health_pct, cm.max_health_pct, rl.max_health_pct, br.max_health_pct),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let effective_gun_damage = safe_direct_scale(
            b.gun_damage,
            sum_pct4(sk.gun_damage_pct, cm.gun_damage_pct, rl.gun_damage_pct, br.gun_damage_pct),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let effective_fire_rate_rps = safe_direct_scale(
            b.fire_rate_rps,
            sum_pct4(sk.fire_rate_pct, cm.fire_rate_pct, rl.fire_rate_pct, br.fire_rate_pct),
            MAX_EFFECTIVE_FIRE_RATE_RPS,
        );
        let effective_reload_duration_sec = safe_inverse_scale(
            b.reload_duration_sec,
            sum_pct4(sk.reload_speed_pct, cm.reload_speed_pct, rl.reload_speed_pct, br.reload_speed_pct),
            MIN_RELOAD_DURATION_SEC,
            MAX_SHIELD_DELAY_SEC,
        );
        let effective_crit_multiplier = safe_direct_scale(
            b.crit_multiplier,
            sum_pct4(sk.crit_damage_pct, cm.crit_damage_pct, rl.crit_damage_pct, br.crit_damage_pct),
            100.0,
        );
        let effective_gun_accuracy_spread_mult = safe_inverse_scale(
            1.0,
            sum_pct4(sk.gun_accuracy_pct, cm.gun_accuracy_pct, rl.gun_accuracy_pct, br.gun_accuracy_pct),
            0.0,
            1.0,
        );
        let effective_recoil_mult = safe_inverse_scale(
            1.0,
            sum_pct4(
                sk.recoil_reduction_pct,
                cm.recoil_reduction_pct,
                rl.recoil_reduction_pct,
                br.recoil_reduction_pct,
            ),
            0.0,
            1.0,
        );
        let effective_shield_capacity = safe_direct_scale(
            b.shield_capacity,
            sum_pct4(
                sk.shield_capacity_pct,
                cm.shield_capacity_pct,
                rl.shield_capacity_pct,
                br.shield_capacity_pct,
            ),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let effective_shield_recharge_rate = safe_direct_scale(
            b.shield_recharge_rate,
            sum_pct4(
                sk.shield_recharge_rate_pct,
                cm.shield_recharge_rate_pct,
                rl.shield_recharge_rate_pct,
                br.shield_recharge_rate_pct,
            ),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let effective_shield_recharge_delay_sec = safe_inverse_scale(
            b.shield_recharge_delay_sec,
            sum_pct4(
                sk.shield_recharge_delay_pct,
                cm.shield_recharge_delay_pct,
                rl.shield_recharge_delay_pct,
                br.shield_recharge_delay_pct,
            ),
            0.0,
            MAX_SHIELD_DELAY_SEC,
        );
        let effective_elemental_effect_chance = safe_direct_scale(
            b.elemental_effect_chance,
            sum_pct4(
                sk.elemental_effect_chance_pct,
                cm.elemental_effect_chance_pct,
                rl.elemental_effect_chance_pct,
                br.elemental_effect_chance_pct,
            ),
            1.0,
        );
        let effective_elemental_effect_damage_dps = safe_direct_scale(
            b.elemental_effect_damage_dps,
            sum_pct4(
                sk.elemental_effect_damage_pct,
                cm.elemental_effect_damage_pct,
                rl.elemental_effect_damage_pct,
                br.elemental_effect_damage_pct,
            ),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let effective_grenade_damage = safe_direct_scale(
            b.grenade_damage,
            sum_pct4(
                sk.grenade_damage_pct,
                cm.grenade_damage_pct,
                rl.grenade_damage_pct,
                br.grenade_damage_pct,
            ),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let effective_melee_damage = safe_direct_scale(
            b.melee_damage,
            sum_pct4(
                sk.melee_damage_pct,
                cm.melee_damage_pct,
                rl.melee_damage_pct,
                br.melee_damage_pct,
            ),
            MAX_EFFECTIVE_STAT_VALUE,
        );
        let raw_dps = effective_gun_damage * effective_fire_rate_rps;
        let effective_dps_estimate = if raw_dps.is_finite() && raw_dps >= 0.0 {
            raw_dps.min(MAX_EFFECTIVE_STAT_VALUE)
        } else {
            0.0
        };

        Self {
            base: b,
            maya_skills: sk,
            class_mod: cm,
            relic: rl,
            badass_14: bar,
            effective_max_health,
            effective_gun_damage,
            effective_fire_rate_rps,
            effective_reload_duration_sec,
            effective_crit_multiplier,
            effective_gun_accuracy_spread_mult,
            effective_recoil_mult,
            effective_shield_capacity,
            effective_shield_recharge_rate,
            effective_shield_recharge_delay_sec,
            effective_elemental_effect_chance,
            effective_elemental_effect_damage_dps,
            effective_grenade_damage,
            effective_melee_damage,
            effective_dps_estimate,
        }
    }

    /// Returns `true` when every effective stat output is finite and non-negative.
    pub fn is_all_finite(&self) -> bool {
        let vals = [
            self.effective_max_health,
            self.effective_gun_damage,
            self.effective_fire_rate_rps,
            self.effective_reload_duration_sec,
            self.effective_crit_multiplier,
            self.effective_gun_accuracy_spread_mult,
            self.effective_recoil_mult,
            self.effective_shield_capacity,
            self.effective_shield_recharge_rate,
            self.effective_shield_recharge_delay_sec,
            self.effective_elemental_effect_chance,
            self.effective_elemental_effect_damage_dps,
            self.effective_grenade_damage,
            self.effective_melee_damage,
            self.effective_dps_estimate,
        ];
        vals.iter().all(|v| v.is_finite() && *v >= 0.0)
    }

    /// Returns the 14 per-stat contribution breakdown rows in deterministic display order.
    pub fn lines(&self) -> Vec<StatContributionLine> {
        let sk = self.maya_skills;
        let cm = self.class_mod;
        let rl = self.relic;
        let br = self.badass_14.to_effective_source();
        vec![
            StatContributionLine {
                stat_name: "Maximum Health",
                base_value: self.base.max_health,
                skill_pct: sk.max_health_pct,
                class_mod_pct: cm.max_health_pct,
                relic_pct: rl.max_health_pct,
                badass_pct: br.max_health_pct,
                effective_value: self.effective_max_health,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Shield Capacity",
                base_value: self.base.shield_capacity,
                skill_pct: sk.shield_capacity_pct,
                class_mod_pct: cm.shield_capacity_pct,
                relic_pct: rl.shield_capacity_pct,
                badass_pct: br.shield_capacity_pct,
                effective_value: self.effective_shield_capacity,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Shield Recharge Rate",
                base_value: self.base.shield_recharge_rate,
                skill_pct: sk.shield_recharge_rate_pct,
                class_mod_pct: cm.shield_recharge_rate_pct,
                relic_pct: rl.shield_recharge_rate_pct,
                badass_pct: br.shield_recharge_rate_pct,
                effective_value: self.effective_shield_recharge_rate,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Shield Recharge Delay",
                base_value: self.base.shield_recharge_delay_sec,
                skill_pct: sk.shield_recharge_delay_pct,
                class_mod_pct: cm.shield_recharge_delay_pct,
                relic_pct: rl.shield_recharge_delay_pct,
                badass_pct: br.shield_recharge_delay_pct,
                effective_value: self.effective_shield_recharge_delay_sec,
                inverse_scaling: true,
            },
            StatContributionLine {
                stat_name: "Gun Damage",
                base_value: self.base.gun_damage,
                skill_pct: sk.gun_damage_pct,
                class_mod_pct: cm.gun_damage_pct,
                relic_pct: rl.gun_damage_pct,
                badass_pct: br.gun_damage_pct,
                effective_value: self.effective_gun_damage,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Gun Accuracy Spread",
                base_value: 1.0,
                skill_pct: sk.gun_accuracy_pct,
                class_mod_pct: cm.gun_accuracy_pct,
                relic_pct: rl.gun_accuracy_pct,
                badass_pct: br.gun_accuracy_pct,
                effective_value: self.effective_gun_accuracy_spread_mult,
                inverse_scaling: true,
            },
            StatContributionLine {
                stat_name: "Recoil Multiplier",
                base_value: 1.0,
                skill_pct: sk.recoil_reduction_pct,
                class_mod_pct: cm.recoil_reduction_pct,
                relic_pct: rl.recoil_reduction_pct,
                badass_pct: br.recoil_reduction_pct,
                effective_value: self.effective_recoil_mult,
                inverse_scaling: true,
            },
            StatContributionLine {
                stat_name: "Fire Rate",
                base_value: self.base.fire_rate_rps,
                skill_pct: sk.fire_rate_pct,
                class_mod_pct: cm.fire_rate_pct,
                relic_pct: rl.fire_rate_pct,
                badass_pct: br.fire_rate_pct,
                effective_value: self.effective_fire_rate_rps,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Reload Duration",
                base_value: self.base.reload_duration_sec,
                skill_pct: sk.reload_speed_pct,
                class_mod_pct: cm.reload_speed_pct,
                relic_pct: rl.reload_speed_pct,
                badass_pct: br.reload_speed_pct,
                effective_value: self.effective_reload_duration_sec,
                inverse_scaling: true,
            },
            StatContributionLine {
                stat_name: "Critical Hit Multiplier",
                base_value: self.base.crit_multiplier,
                skill_pct: sk.crit_damage_pct,
                class_mod_pct: cm.crit_damage_pct,
                relic_pct: rl.crit_damage_pct,
                badass_pct: br.crit_damage_pct,
                effective_value: self.effective_crit_multiplier,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Elemental Effect Chance",
                base_value: self.base.elemental_effect_chance,
                skill_pct: sk.elemental_effect_chance_pct,
                class_mod_pct: cm.elemental_effect_chance_pct,
                relic_pct: rl.elemental_effect_chance_pct,
                badass_pct: br.elemental_effect_chance_pct,
                effective_value: self.effective_elemental_effect_chance,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Elemental Effect Damage",
                base_value: self.base.elemental_effect_damage_dps,
                skill_pct: sk.elemental_effect_damage_pct,
                class_mod_pct: cm.elemental_effect_damage_pct,
                relic_pct: rl.elemental_effect_damage_pct,
                badass_pct: br.elemental_effect_damage_pct,
                effective_value: self.effective_elemental_effect_damage_dps,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Grenade Damage",
                base_value: self.base.grenade_damage,
                skill_pct: sk.grenade_damage_pct,
                class_mod_pct: cm.grenade_damage_pct,
                relic_pct: rl.grenade_damage_pct,
                badass_pct: br.grenade_damage_pct,
                effective_value: self.effective_grenade_damage,
                inverse_scaling: false,
            },
            StatContributionLine {
                stat_name: "Melee Damage",
                base_value: self.base.melee_damage,
                skill_pct: sk.melee_damage_pct,
                class_mod_pct: cm.melee_damage_pct,
                relic_pct: rl.melee_damage_pct,
                badass_pct: br.melee_damage_pct,
                effective_value: self.effective_melee_damage,
                inverse_scaling: false,
            },
        ]
    }

    /// Formats deterministic single-platform summary strings using `ow_core::fmt::fmt_f`
    /// (`UNVERIFIED` UI readout).
    pub fn format_summary_lines(&self) -> Vec<String> {
        vec![
            format!(
                "RoF: {}/s | Reload: {}s | Crit: {}x | DPS: {}",
                fmt_f(f64::from(self.effective_fire_rate_rps), 2),
                fmt_f(f64::from(self.effective_reload_duration_sec), 2),
                fmt_f(f64::from(self.effective_crit_multiplier), 2),
                fmt_f(f64::from(self.effective_dps_estimate), 1),
            ),
            format!(
                "Shield: {} (Rate {}/s, Delay {}s)",
                fmt_f(f64::from(self.effective_shield_capacity), 1),
                fmt_f(f64::from(self.effective_shield_recharge_rate), 1),
                fmt_f(f64::from(self.effective_shield_recharge_delay_sec), 2),
            ),
            format!(
                "Elem Chance: {}% | Elem DPS: {} | Recoil: {}x",
                fmt_f(f64::from(self.effective_elemental_effect_chance * 100.0), 1),
                fmt_f(f64::from(self.effective_elemental_effect_damage_dps), 1),
                fmt_f(f64::from(self.effective_recoil_mult), 3),
            ),
        ]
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

    #[test]
    fn player_vitals_shield_break_delay_recharge_resistances_dot_and_nan_guards() {
        let cfg = ShieldRechargeConfig {
            capacity: 100.0,
            recharge_rate_per_sec: 25.0,
            recharge_delay_sec: 3.0,
        };
        let res = ElementalResistances {
            fire: 0.5,
            shock: 0.0,
            corrosive: 1.0, // immune (e.g. Alkaline shield)
            explosive: f32::NAN,
            slag: -0.5,
        };
        let mut v = PlayerVitalsState::new(120.0, cfg, res);
        assert_eq!(v.health, 120.0);
        assert_eq!(v.shield, 100.0);
        assert_eq!(v.resistances.explosive, 0.0);
        assert_eq!(v.resistances.slag, 0.0);

        // NaN / Inf / negative damage is strictly rejected with zero mutation.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -50.0] {
            let rep = v.apply_damage(bad, StatElement::Kinetic);
            assert_eq!(rep, ShieldDamageReport::default());
        }
        assert_eq!(v.shield, 100.0);
        assert_eq!(v.health, 120.0);

        // Break shield with 130 kinetic damage -> 100 absorbed, 30 spills into HP (90 remaining).
        let brk = v.apply_damage(130.0, StatElement::Kinetic);
        assert!(brk.shield_broke);
        assert!(!brk.depleted_health);
        assert!((brk.shield_absorbed - 100.0).abs() < 1e-4);
        assert!((brk.health_damage - 30.0).abs() < 1e-4);
        assert_eq!(v.shield, 0.0);
        assert!((v.health - 90.0).abs() < 1e-4);
        assert!((v.recharge_delay_remaining_sec - 3.0).abs() < 1e-4);

        // Stepping 2.0 s (< 3.0 s delay) does NOT recharge shield yet.
        let _ = v.step(2.0);
        assert_eq!(v.shield, 0.0);
        assert!((v.recharge_delay_remaining_sec - 1.0).abs() < 1e-4);

        // Stepping 3.0 s consumes the final 1.0 s delay and recharges 2.0 s * 25/s = 50 shield.
        let _ = v.step(3.0);
        assert_eq!(v.recharge_delay_remaining_sec, 0.0);
        assert!((v.shield - 50.0).abs() < 1e-4);

        // Stepping 10.0 s caps cleanly at full capacity (100.0).
        let _ = v.step(10.0);
        assert!((v.shield - 100.0).abs() < 1e-4);

        // Corrosive immunity rejects corrosive damage & DoT completely.
        assert_eq!(v.apply_damage(80.0, StatElement::Corrosive), ShieldDamageReport::default());
        assert!(!v.apply_dot(StatElement::Corrosive, 20.0, 5.0));
        assert_eq!(v.shield, 100.0);

        // Fire 50% resistance halves a 20 dps fire DoT to 10 dps effective and interrupts recharge.
        assert!(v.apply_dot(StatElement::Fire, 20.0, 2.0));
        assert!(v.active_dot(StatElement::Fire).is_some());
        let dot_rep = v.step(1.0);
        assert!((dot_rep.shield_absorbed - 10.0).abs() < 1e-4);
        assert!((v.shield - 90.0).abs() < 1e-4);
        assert!((v.recharge_delay_remaining_sec - 3.0).abs() < 1e-4);

        // DoT finishes after second 1.0 s, then recharge delay + recharge resume cleanly.
        let _ = v.step(1.0);
        assert!(v.active_dot(StatElement::Fire).is_none());
        assert!((v.shield - 80.0).abs() < 1e-4);

        // Bad dt values never corrupt state.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
            assert_eq!(v.step(bad_dt), ShieldDamageReport::default());
        }
        assert!(v.health.is_finite() && v.shield.is_finite());

        // Full restore clears delay, DoTs, and fills HP + shield.
        assert!(v.apply_dot(StatElement::Shock, 15.0, 4.0));
        v.restore_full();
        assert_eq!(v.health, 120.0);
        assert_eq!(v.shield, 100.0);
        assert_eq!(v.recharge_delay_remaining_sec, 0.0);
        assert!(v.active_dot(StatElement::Shock).is_none());
    }
}
