//! Owner: lane SM2-SKILLS-LIVE-AND-POLISH (`lane/sm2-live-maya-skill-effects-and-card-polish`);
//! extended by lane WC3-VAULT-HUNTER-PROFILES-AND-CLASS-MODIFIERS
//! (`lane/wc3-vault-hunter-profiles-and-class-modifiers`).
//! Data-driven live skill effect modifiers and multi-class [`VaultHunterCombatProfile`] baselines for
//! `ow-host --play`, computed dynamically at runtime from [`MayaSkillTreeState`] / extracted skill
//! tree stat descriptions (`SkillNodeDesc::stats_by_grade` extracted from the player's installed
//! Borderlands 2 packages) and combined via clean-room `ow-skills` / `ow-attr` rules.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & verification status (`AGENTS.md` rules 1 & 7):**
//! - Zero game-derived skill stat tables or descriptions are hardcoded here: [`LiveMayaSkillModifiers::from_skill_tree`]
//!   and [`compute_generic_skill_bonuses`] parse trained skill stat lines dynamically at runtime,
//!   yielding neutral (`0.0` bonus / `1.0` multiplier) modifiers whenever no skills are invested or
//!   stat lines are empty.
//! - **Verified in live `Borderlands2.exe`** (`bl-sdk`, Maya Level 8 `Save0008.sav` in `Sanctuary_P`, 2026-12-11,
//!   memory-only with `block_saves()`):
//!   - `Ward` (`g0 -> g2 -> g5`): additive shield capacity scaling (`+5%/grade`, exact `5:2` delta ratio) and
//!     **reciprocal** shield recharge delay reduction (`delay = base / (1 + reduction)`, verified via `1/delay` delta
//!     ratio `2.499:1 = 5:2` across `g0 -> g2 -> g5`).
//!   - `Fleet` (`g5`): `GroundSpeed` scales by exact `1.50x` (`440 -> 660`) ONLY when shield is depleted (`0.0`);
//!     remains `1.0x` (`440`) at full shield.
//!   - `Mind's Eye` (`g0 -> g3 -> g5`): linear per-grade critical hit damage scaling (`5:3` delta ratio).
//!   - `Accelerate` (`g5`): increases active weapon `InstantHitDamage`.
//!   - `Foresight` (`g5`): decreases active weapon `ReloadTime` reciprocally via reload speed bonus.
//! - **Remaining `UNVERIFIED`**: cooldown-rate scaling (`Quicken`), `Suspension` runtime Phaselock duration,
//!   `Wreck` Phaselock-active gating, `Elated` / `Sweet Release` healing, `Helios` / `Ruin` / `Converge` host
//!   stand-ins, all [`VaultHunterCombatProfile`] class baselines / [`ActionSkillArchetype`] parameters
//!   (non-Siren action skill durations/cooldowns and level-1 base health across classes),
//!   [`GenericSkillBonusSummary`] percentage folding, and `MIN_*`/`MAX_*` host guardrails remain
//!   **UNVERIFIED** in the running game.

use std::collections::BTreeSet;

use ow_assets::skill_tree::SkillStatLine;
use ow_attr::stack::ModifierType;

use crate::inventory_movie::status_tabs::MayaSkillTreeState;
use crate::pause_movie::VaultHunterClass;
use crate::weapon::WeaponSkillModifiers;

/// Clean-room verification record cited by this module.
pub const RECORD: &str = "crates/ow-skills/src/phaselock.rs; docs/verification/NATIVE_ATTRIBUTES.md; docs/verification/NATIVE_PROGRESSION.md; lane SM2-SKILLS-LIVE-AND-POLISH; lane WC3-VAULT-HUNTER-PROFILES-AND-CLASS-MODIFIERS";

/// Safe lower/upper bounds for sanitized skill multipliers (**UNVERIFIED** host guardrails).
const MIN_STAT_MULTIPLIER: f32 = 0.1;
const MAX_STAT_MULTIPLIER: f32 = 10.0;
const MIN_SHIELD_DELAY_MULTIPLIER: f32 = 0.15;
const MAX_SHIELD_DELAY_MULTIPLIER: f32 = 4.0;
const MIN_PHASELOCK_DURATION_SEC: f32 = 0.5;
const MAX_PHASELOCK_DURATION_SEC: f32 = 60.0;
const MIN_PHASELOCK_COOLDOWN_SEC: f32 = 0.5;
const MAX_PHASELOCK_COOLDOWN_SEC: f32 = 120.0;
const MAX_PARSED_MAGNITUDE: f32 = 1_000.0;

/// Host stand-in level-1 base maximum health (`80 * 1.13^1 = 90.4`, matching Maya's recorded L1
/// `HealthPool` in `docs/verification/NATIVE_PROGRESSION.md`; **UNVERIFIED** for other classes).
const DEFAULT_BASE_MAX_HEALTH_LV1: f32 = 90.4;
/// Safe lower/upper bounds for [`VaultHunterCombatProfile`] fields (**UNVERIFIED** host guardrails).
const MIN_BASE_HEALTH: f32 = 1.0;
const MAX_BASE_HEALTH: f32 = 1_000_000.0;
const MIN_ACTION_DURATION_SEC: f32 = MIN_PHASELOCK_DURATION_SEC;
const MAX_ACTION_DURATION_SEC: f32 = 120.0;
const MIN_ACTION_COOLDOWN_SEC: f32 = MIN_PHASELOCK_COOLDOWN_SEC;
const MAX_ACTION_COOLDOWN_SEC: f32 = 300.0;

/// Live aggregated Maya skill bonuses computed dynamically from [`MayaSkillTreeState`] (`stats_by_grade` +
/// Class Mod rank bonuses; **UNVERIFIED** host gameplay projection).
///
/// All fractional bonuses default to `0.0` (meaning `1.0x` neutral multiplier), keeping default `--play` and
/// `--slice-gate` behavior unchanged when no skills are invested.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiveMayaSkillModifiers {
    /// Additive fractional shield capacity bonus (e.g. `+0.10` for `+10%`).
    pub shield_capacity_bonus: f32,
    /// Additive fractional shield recharge delay bonus (e.g. `-0.16` for `-16%`).
    pub shield_recharge_delay_bonus: f32,
    /// Additive fractional shield recharge rate bonus.
    pub shield_recharge_rate_bonus: f32,
    /// Always-active fractional gun damage bonus.
    pub gun_damage_bonus: f32,
    /// Phaselock-active fractional gun damage bonus (e.g. Wreck; applied only while Phaselock is active).
    pub wreck_gun_damage_bonus: f32,
    /// Always-active fractional fire rate bonus.
    pub fire_rate_bonus: f32,
    /// Phaselock-active fractional fire rate bonus (e.g. Wreck; applied only while Phaselock is active).
    pub wreck_fire_rate_bonus: f32,
    /// Fractional bullet / projectile speed bonus.
    pub projectile_speed_bonus: f32,
    /// Fractional reload speed bonus.
    pub reload_speed_bonus: f32,
    /// Fractional magazine size bonus.
    pub mag_size_bonus: f32,
    /// Fractional critical hit damage bonus.
    pub crit_damage_bonus: f32,
    /// Fractional elemental status-effect chance bonus.
    pub elemental_chance_bonus: f32,
    /// Additive Phaselock duration bonus in seconds (combined via `ow_skills::phaselock::lock_duration`).
    pub phaselock_duration_add_sec: f32,
    /// Additive fractional Action Skill cooldown-rate bonus (`base / (1.0 + cooldown_rate_bonus)`, **UNVERIFIED**).
    pub cooldown_rate_bonus: f32,
    /// Fractional max-health-per-second regeneration active while Phaselock holds a target (e.g. Elated).
    pub phaselock_health_regen_pct: f32,
    /// Always-active fractional max-health-per-second regeneration.
    pub passive_health_regen_pct: f32,
    /// Fractional max-health burst restored when killing a Phaselocked enemy (e.g. Sweet Release).
    pub phaselock_kill_heal_pct: f32,
    /// Fractional movement speed bonus (e.g. Fleet when shield depleted).
    pub move_speed_bonus: f32,
    /// True once Maya's Action Skill (`Phaselock`) has at least 1 invested point.
    pub phaselock_unlocked: bool,
    /// Effective rank (`invested + class_mod_bonus`) of Helios (`0` if untrained).
    pub helios_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Ruin (`0` if untrained).
    pub ruin_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Converge (`0` if untrained).
    pub converge_rank: u8,
    /// Source [`MayaSkillTreeState::revision`] snapshot that produced these modifiers.
    pub revision: u64,
}

impl LiveMayaSkillModifiers {
    /// Computes live Maya skill modifiers strictly from `tree`'s trained nodes (`node.rank >= 1`),
    /// Class Mod rank bonuses (`tree.skill_bonus(&node.id)`), and per-grade `stats_by_grade` lines.
    ///
    /// Untrained skills (`rank == 0`) contribute nothing even when boosted by a Class Mod, matching
    /// Borderlands 2's Class Mod rule (`skills_movie.rs`).
    pub fn from_skill_tree(tree: &MayaSkillTreeState) -> Self {
        let mut out = Self {
            phaselock_unlocked: tree.action_skill_unlocked(),
            revision: tree.revision(),
            ..Self::default()
        };

        for branch in tree.branches() {
            for node in &branch.nodes {
                if node.rank == 0 {
                    continue;
                }
                let bonus = tree.skill_bonus(&node.id);
                let effective_grade = usize::from(node.rank).saturating_add(usize::from(bonus));
                let effective_rank_u8 = node.rank.saturating_add(bonus);

                let id_lower = node.id.to_ascii_lowercase();
                let name_lower = node.name.to_ascii_lowercase();
                let is_wreck = has_keyword(&id_lower, &name_lower, "wreck");
                let is_elated = has_keyword(&id_lower, &name_lower, "elated");
                let is_sweet_release = has_keyword(&id_lower, &name_lower, "sweetrelease")
                    || has_keyword(&id_lower, &name_lower, "sweet release")
                    || has_keyword(&id_lower, &name_lower, "sweet_release");

                if has_keyword(&id_lower, &name_lower, "helios") {
                    out.helios_rank = out.helios_rank.saturating_add(effective_rank_u8);
                }
                if has_keyword(&id_lower, &name_lower, "ruin") {
                    out.ruin_rank = out.ruin_rank.saturating_add(effective_rank_u8);
                }
                if has_keyword(&id_lower, &name_lower, "converge") {
                    out.converge_rank = out.converge_rank.saturating_add(effective_rank_u8);
                }

                let lines = lines_for_effective_grade(&node.stats_by_grade, effective_grade);
                for line in lines {
                    let Some((raw_value, is_percent)) = parse_stat_line_value(line) else {
                        continue;
                    };
                    if !raw_value.is_finite() {
                        continue;
                    }
                    let clamped_raw = raw_value.clamp(-MAX_PARSED_MAGNITUDE, MAX_PARSED_MAGNITUDE);
                    let frac = if is_percent {
                        clamped_raw / 100.0
                    } else {
                        clamped_raw
                    };
                    let label = format!("{} {}", line.before, line.after).to_ascii_lowercase();
                    classify_and_accumulate(
                        &mut out,
                        &label,
                        clamped_raw,
                        frac,
                        is_percent,
                        is_wreck,
                        is_elated,
                        is_sweet_release,
                    );
                }
            }
        }

        out.sanitize_fields();
        out
    }

    /// Converts these live skill bonuses into sanitized [`WeaponSkillModifiers`] for `Gun`.
    ///
    /// Wreck's gun damage and fire rate bonuses are folded in ONLY while `phaselock_active == true`
    /// (**UNVERIFIED** host gameplay rule).
    pub fn to_weapon_modifiers(&self, phaselock_active: bool) -> WeaponSkillModifiers {
        let gun_dmg = sanitize_f32(self.gun_damage_bonus, 0.0)
            + if phaselock_active {
                sanitize_f32(self.wreck_gun_damage_bonus, 0.0)
            } else {
                0.0
            };
        let fire_rate = sanitize_f32(self.fire_rate_bonus, 0.0)
            + if phaselock_active {
                sanitize_f32(self.wreck_fire_rate_bonus, 0.0)
            } else {
                0.0
            };
        let reload = sanitize_f32(self.reload_speed_bonus, 0.0);
        let mag = sanitize_f32(self.mag_size_bonus, 0.0);
        let proj_speed = sanitize_f32(self.projectile_speed_bonus, 0.0);
        let crit = sanitize_f32(self.crit_damage_bonus, 0.0);
        let elem = sanitize_f32(self.elemental_chance_bonus, 0.0);

        WeaponSkillModifiers {
            gun_damage_mult: (1.0 + gun_dmg).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            fire_rate_mult: (1.0 + fire_rate).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            reload_speed_mult: (1.0 + reload).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            mag_size_mult: (1.0 + mag).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            projectile_speed_mult: (1.0 + proj_speed).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            crit_damage_mult: (1.0 + crit).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            elemental_chance_mult: (1.0 + elem).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
        }
        .sanitized()
    }

    /// Computes effective Phaselock duration from `base_duration` via [`ow_skills::phaselock::lock_duration`]
    /// using `ModifierType::PostAdd` (`Att_Phaselock_Duration` stack rule; **UNVERIFIED** for `g > 0`).
    pub fn phaselock_duration(&self, base_duration: f32) -> f32 {
        let base = if base_duration.is_finite() && base_duration > 0.0 {
            base_duration
        } else {
            crate::loadout::PHASELOCK_DURATION_SECONDS
        };
        let add = sanitize_f32(self.phaselock_duration_add_sec, 0.0)
            .clamp(-(base - MIN_PHASELOCK_DURATION_SEC).max(0.0), MAX_PHASELOCK_DURATION_SEC);
        let combined = ow_skills::phaselock::lock_duration(base, &[(ModifierType::PostAdd, add)]);
        if combined.is_finite() {
            combined.clamp(MIN_PHASELOCK_DURATION_SEC, MAX_PHASELOCK_DURATION_SEC)
        } else {
            base.clamp(MIN_PHASELOCK_DURATION_SEC, MAX_PHASELOCK_DURATION_SEC)
        }
    }

    /// Computes effective Phaselock cooldown using `base_cooldown / (1.0 + cooldown_rate_bonus.max(0.0))`
    /// (**UNVERIFIED** standard BL2 cooldown-rate formula).
    pub fn phaselock_cooldown(&self, base_cooldown: f32) -> f32 {
        let base = if base_cooldown.is_finite() && base_cooldown > 0.0 {
            base_cooldown
        } else {
            crate::loadout::PHASELOCK_COOLDOWN_SECONDS
        };
        let rate = sanitize_f32(self.cooldown_rate_bonus, 0.0).clamp(0.0, MAX_STAT_MULTIPLIER);
        let raw = base / (1.0 + rate);
        if raw.is_finite() {
            raw.clamp(MIN_PHASELOCK_COOLDOWN_SEC, MAX_PHASELOCK_COOLDOWN_SEC)
        } else {
            base.clamp(MIN_PHASELOCK_COOLDOWN_SEC, MAX_PHASELOCK_COOLDOWN_SEC)
        }
    }

    /// Multiplier applied to the player's base shield capacity (`>= 0.1`, **UNVERIFIED**).
    pub fn shield_capacity_multiplier(&self) -> f32 {
        let bonus = sanitize_f32(self.shield_capacity_bonus, 0.0);
        (1.0 + bonus).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to the player's base shield recharge delay (`0.15..=4.0`).
    ///
    /// Delay reductions (`bonus < 0.0`, e.g. Maya's `Ward`) use BL2's reciprocal formula
    /// `1.0 / (1.0 - bonus)` (confirmed in live `Borderlands2.exe` `Ward` `g0 -> g2 -> g5` sweep
    /// where `1/delay` scaled linearly in an exact `5:2` ratio, preventing collapse to zero at high
    /// Class Mod ranks); positive delay penalties (`bonus >= 0.0`) scale linearly as `1.0 + bonus`
    /// (`UNVERIFIED` for positive penalties).
    pub fn shield_recharge_delay_multiplier(&self) -> f32 {
        let bonus = sanitize_f32(self.shield_recharge_delay_bonus, 0.0);
        let mult = if bonus < 0.0 {
            1.0 / (1.0 - bonus)
        } else {
            1.0 + bonus
        };
        mult.clamp(MIN_SHIELD_DELAY_MULTIPLIER, MAX_SHIELD_DELAY_MULTIPLIER)
    }

    /// Multiplier applied to the player's base shield recharge rate (`>= 0.1`, **UNVERIFIED**).
    pub fn shield_recharge_rate_multiplier(&self) -> f32 {
        let bonus = sanitize_f32(self.shield_recharge_rate_bonus, 0.0);
        (1.0 + bonus).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    fn sanitize_fields(&mut self) {
        self.shield_capacity_bonus = sanitize_f32(self.shield_capacity_bonus, 0.0).clamp(-0.9, 9.0);
        self.shield_recharge_delay_bonus = sanitize_f32(self.shield_recharge_delay_bonus, 0.0).clamp(-9.0, 3.0);
        self.shield_recharge_rate_bonus = sanitize_f32(self.shield_recharge_rate_bonus, 0.0).clamp(-0.9, 9.0);
        self.gun_damage_bonus = sanitize_f32(self.gun_damage_bonus, 0.0).clamp(-0.9, 9.0);
        self.wreck_gun_damage_bonus = sanitize_f32(self.wreck_gun_damage_bonus, 0.0).clamp(-0.9, 9.0);
        self.fire_rate_bonus = sanitize_f32(self.fire_rate_bonus, 0.0).clamp(-0.9, 9.0);
        self.wreck_fire_rate_bonus = sanitize_f32(self.wreck_fire_rate_bonus, 0.0).clamp(-0.9, 9.0);
        self.projectile_speed_bonus = sanitize_f32(self.projectile_speed_bonus, 0.0).clamp(-0.9, 9.0);
        self.reload_speed_bonus = sanitize_f32(self.reload_speed_bonus, 0.0).clamp(-0.9, 9.0);
        self.mag_size_bonus = sanitize_f32(self.mag_size_bonus, 0.0).clamp(-0.9, 9.0);
        self.crit_damage_bonus = sanitize_f32(self.crit_damage_bonus, 0.0).clamp(-0.9, 9.0);
        self.elemental_chance_bonus = sanitize_f32(self.elemental_chance_bonus, 0.0).clamp(-0.9, 9.0);
        self.phaselock_duration_add_sec = sanitize_f32(self.phaselock_duration_add_sec, 0.0).clamp(-4.5, 55.0);
        self.cooldown_rate_bonus = sanitize_f32(self.cooldown_rate_bonus, 0.0).clamp(0.0, 9.0);
        self.phaselock_health_regen_pct = sanitize_f32(self.phaselock_health_regen_pct, 0.0).clamp(0.0, 1.0);
        self.passive_health_regen_pct = sanitize_f32(self.passive_health_regen_pct, 0.0).clamp(0.0, 1.0);
        self.phaselock_kill_heal_pct = sanitize_f32(self.phaselock_kill_heal_pct, 0.0).clamp(0.0, 2.0);
        self.move_speed_bonus = sanitize_f32(self.move_speed_bonus, 0.0).clamp(-0.5, 2.0);
    }
}

fn sanitize_f32(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn has_keyword(id_lower: &str, name_lower: &str, needle: &str) -> bool {
    id_lower.contains(needle) || name_lower.contains(needle)
}

/// Returns the active grade stat lines for `effective_grade`, clamping to the last available non-empty grade
/// when Class Mod bonuses push past the end of `stats_by_grade`.
fn lines_for_effective_grade(stats_by_grade: &[Vec<SkillStatLine>], effective_grade: usize) -> &[SkillStatLine] {
    if stats_by_grade.is_empty() || effective_grade == 0 {
        return &[];
    }
    let clamped = effective_grade.min(stats_by_grade.len() - 1);
    if !stats_by_grade[clamped].is_empty() {
        return &stats_by_grade[clamped];
    }
    for idx in (1..clamped).rev() {
        if !stats_by_grade[idx].is_empty() {
            return &stats_by_grade[idx];
        }
    }
    &[]
}

/// Parses a signed finite number and percent flag from a [`SkillStatLine`] (`before` + `number` + `after`).
fn parse_stat_line_value(line: &SkillStatLine) -> Option<(f32, bool)> {
    let after_has_leading_pct = line.after.trim_start().starts_with('%');
    if let Some((val, num_pct)) = parse_first_signed_number(&line.number) {
        return Some((val, num_pct || after_has_leading_pct));
    }
    let combined = format!("{} {}", line.before, line.after);
    parse_first_signed_number(&combined)
}

/// Extracts the first finite signed decimal token (`[+-]?\d+(\.\d+)?` or Unicode minus `\u{2212}`) from `text`,
/// returning `(value, followed_by_percent)`.
fn parse_first_signed_number(text: &str) -> Option<(f32, bool)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let len = chars.len();
    let mut i = 0usize;
    while i < len {
        let (_, ch) = chars[i];
        let is_sign = ch == '+' || ch == '-' || ch == '\u{2212}';
        let starts_num = ch.is_ascii_digit()
            || (is_sign
                && i + 1 < len
                && (chars[i + 1].1.is_ascii_digit()
                    || (chars[i + 1].1 == '.'
                        && i + 2 < len
                        && chars[i + 2].1.is_ascii_digit())))
            || (ch == '.' && i + 1 < len && chars[i + 1].1.is_ascii_digit());
        if !starts_num {
            i += 1;
            continue;
        }

        let mut buf = String::new();
        if is_sign {
            buf.push(if ch == '+' { '+' } else { '-' });
            i += 1;
        }
        let mut saw_dot = false;
        let mut saw_digit = false;
        while i < len {
            let c = chars[i].1;
            if c.is_ascii_digit() {
                buf.push(c);
                saw_digit = true;
                i += 1;
            } else if c == '.' && !saw_dot {
                buf.push(c);
                saw_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if !saw_digit {
            continue;
        }
        let mut followed_by_pct = false;
        let mut j = i;
        while j < len && chars[j].1.is_ascii_whitespace() {
            j += 1;
        }
        if j < len && chars[j].1 == '%' {
            followed_by_pct = true;
        }
        if let Ok(val) = buf.parse::<f32>()
            && val.is_finite()
        {
            return Some((val, followed_by_pct));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn classify_and_accumulate(
    out: &mut LiveMayaSkillModifiers,
    label: &str,
    raw_value: f32,
    frac: f32,
    is_percent: bool,
    is_wreck: bool,
    is_elated: bool,
    is_sweet_release: bool,
) {
    if label.contains("shield capacity") {
        out.shield_capacity_bonus += frac;
    } else if label.contains("shield recharge delay") {
        out.shield_recharge_delay_bonus += frac;
    } else if label.contains("shield recharge rate") {
        out.shield_recharge_rate_bonus += frac;
    } else if label.contains("critical hit damage") || label.contains("critical damage") {
        out.crit_damage_bonus += frac;
    } else if label.contains("gun damage") || label.contains("weapon damage") {
        if is_wreck {
            out.wreck_gun_damage_bonus += frac;
        } else {
            out.gun_damage_bonus += frac;
        }
    } else if label.contains("fire rate") {
        if is_wreck {
            out.wreck_fire_rate_bonus += frac;
        } else {
            out.fire_rate_bonus += frac;
        }
    } else if label.contains("bullet speed") || label.contains("projectile speed") {
        out.projectile_speed_bonus += frac;
    } else if label.contains("reload speed") {
        out.reload_speed_bonus += frac;
    } else if label.contains("magazine size") || label.contains("clip size") {
        out.mag_size_bonus += frac;
    } else if label.contains("elemental effect chance") || label.contains("elemental chance") {
        out.elemental_chance_bonus += frac;
    } else if label.contains("phaselock duration") {
        out.phaselock_duration_add_sec += raw_value;
    } else if label.contains("cooldown rate") {
        out.cooldown_rate_bonus += frac;
    } else if label.contains("health regeneration")
        || (label.contains("regenerate") && !label.contains("shield"))
    {
        if is_elated || label.contains("phaselock") {
            out.phaselock_health_regen_pct += frac.abs();
        } else {
            out.passive_health_regen_pct += frac.abs();
        }
    } else if label.contains("health restored")
        || (label.contains("life orb") && is_percent)
        || (is_sweet_release && label.contains("health") && is_percent)
    {
        out.phaselock_kill_heal_pct += frac.abs();
    } else if label.contains("movement speed") || label.contains("move speed") {
        out.move_speed_bonus += frac;
    }
}

/// Mechanical Action Skill archetype for a playable Vault Hunter class
/// (`UNVERIFIED` host stand-in; Phase 6 multi-class readiness).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActionSkillArchetype {
    #[default]
    Phaselock,
    DeployTurret,
    DualWield,
    StealthDecoy,
    SummonCompanion,
    MeleeRampage,
}

/// Unified data-driven combat baseline and modifier profile for any Vault Hunter class
/// (`UNVERIFIED` host stand-in; Phase 6 multi-class readiness).
///
/// Gives `play.rs` a single finite, strictly bounded combat-modifier contract regardless of active
/// [`VaultHunterClass`]: [`VaultHunterCombatProfile::for_class`] supplies clean baselines (matching
/// Maya's live-play Phaselock constants for [`VaultHunterClass::Siren`]), and
/// [`VaultHunterCombatProfile::with_maya_skill_modifiers`] /
/// [`VaultHunterCombatProfile::with_generic_skill_bonuses`] fold live skill-tree bonuses into that
/// same contract.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VaultHunterCombatProfile {
    pub class: VaultHunterClass,
    pub archetype: ActionSkillArchetype,
    pub base_max_health_lv1: f32,
    pub base_action_cooldown_sec: f32,
    pub base_action_duration_sec: f32,
    pub move_speed_scale: f32,
    pub melee_damage_scale: f32,
    pub weapon_damage_scale: f32,
    pub shield_capacity_scale: f32,
    pub shield_recharge_rate_scale: f32,
    pub elemental_chance_scale: f32,
}

impl Default for VaultHunterCombatProfile {
    fn default() -> Self {
        Self::for_class(VaultHunterClass::Siren)
    }
}

impl VaultHunterCombatProfile {
    /// Returns a clean, finite, positive baseline combat profile for `class` (`UNVERIFIED` host
    /// stand-in).
    ///
    /// [`VaultHunterClass::Siren`] matches Maya's live-play baselines (`13.0 s` Phaselock cooldown,
    /// `5.0 s` Phaselock duration, `90.4` L1 max health, `1.0x` scales). The remaining five classes
    /// carry labelled `UNVERIFIED` host stand-in Action Skill timings and neutral `1.0x` scales.
    pub const fn for_class(class: VaultHunterClass) -> Self {
        let (archetype, base_action_cooldown_sec, base_action_duration_sec) = match class {
            VaultHunterClass::Siren => (
                ActionSkillArchetype::Phaselock,
                crate::loadout::PHASELOCK_COOLDOWN_SECONDS,
                crate::loadout::PHASELOCK_DURATION_SECONDS,
            ),
            VaultHunterClass::Commando => (ActionSkillArchetype::DeployTurret, 42.0, 20.0),
            VaultHunterClass::Gunzerker => (ActionSkillArchetype::DualWield, 42.0, 20.0),
            VaultHunterClass::Assassin => (ActionSkillArchetype::StealthDecoy, 15.0, 5.0),
            VaultHunterClass::Mechromancer => (ActionSkillArchetype::SummonCompanion, 60.0, 60.0),
            VaultHunterClass::Psycho => (ActionSkillArchetype::MeleeRampage, 120.0, 15.0),
        };
        Self {
            class,
            archetype,
            base_max_health_lv1: DEFAULT_BASE_MAX_HEALTH_LV1,
            base_action_cooldown_sec,
            base_action_duration_sec,
            move_speed_scale: 1.0,
            melee_damage_scale: 1.0,
            weapon_damage_scale: 1.0,
            shield_capacity_scale: 1.0,
            shield_recharge_rate_scale: 1.0,
            elemental_chance_scale: 1.0,
        }
    }

    /// Folds [`LiveMayaSkillModifiers`] into this profile with strict finite/clamp guards so
    /// `play.rs` can read one unified combat-modifier contract regardless of class (`UNVERIFIED`
    /// host projection).
    ///
    /// Always-active weapon bonuses (`to_weapon_modifiers(false)`) fold into `weapon_damage_scale`
    /// and `elemental_chance_scale`; Phaselock-gated bonuses (such as `Wreck`) remain separately
    /// gated on active Phaselock state via [`LiveMayaSkillModifiers::to_weapon_modifiers`].
    pub fn with_maya_skill_modifiers(&self, mods: &LiveMayaSkillModifiers) -> Self {
        let baseline = Self::for_class(self.class);
        let base_hp = sanitize_positive_clamped(
            self.base_max_health_lv1,
            baseline.base_max_health_lv1,
            MIN_BASE_HEALTH,
            MAX_BASE_HEALTH,
        );
        let base_cd = sanitize_positive_clamped(
            self.base_action_cooldown_sec,
            baseline.base_action_cooldown_sec,
            MIN_ACTION_COOLDOWN_SEC,
            MAX_ACTION_COOLDOWN_SEC,
        );
        let max_dur = if self.archetype == ActionSkillArchetype::Phaselock {
            MAX_PHASELOCK_DURATION_SEC
        } else {
            MAX_ACTION_DURATION_SEC
        };
        let base_dur = sanitize_positive_clamped(
            self.base_action_duration_sec,
            baseline.base_action_duration_sec,
            MIN_ACTION_DURATION_SEC,
            max_dur,
        );

        let cd_rate = sanitize_f32(mods.cooldown_rate_bonus, 0.0).clamp(0.0, MAX_STAT_MULTIPLIER);
        let raw_cd = base_cd / (1.0 + cd_rate);
        let folded_cd = if raw_cd.is_finite() {
            raw_cd.clamp(MIN_ACTION_COOLDOWN_SEC, MAX_ACTION_COOLDOWN_SEC)
        } else {
            base_cd
        };

        let dur_add = sanitize_f32(mods.phaselock_duration_add_sec, 0.0)
            .clamp(-(base_dur - MIN_ACTION_DURATION_SEC).max(0.0), MAX_PHASELOCK_DURATION_SEC);
        let raw_dur = ow_skills::phaselock::lock_duration(base_dur, &[(ModifierType::PostAdd, dur_add)]);
        let folded_dur = if raw_dur.is_finite() {
            raw_dur.clamp(MIN_ACTION_DURATION_SEC, max_dur)
        } else {
            base_dur
        };

        let weapon_mods = mods.to_weapon_modifiers(false);
        let move_bonus = sanitize_f32(mods.move_speed_bonus, 0.0).clamp(-0.5, 2.0);

        let base_move = sanitize_scale(self.move_speed_scale);
        let base_melee = sanitize_scale(self.melee_damage_scale);
        let base_weapon = sanitize_scale(self.weapon_damage_scale);
        let base_shield_cap = sanitize_scale(self.shield_capacity_scale);
        let base_shield_rate = sanitize_scale(self.shield_recharge_rate_scale);
        let base_elem = sanitize_scale(self.elemental_chance_scale);

        Self {
            class: self.class,
            archetype: self.archetype,
            base_max_health_lv1: base_hp,
            base_action_cooldown_sec: folded_cd,
            base_action_duration_sec: folded_dur,
            move_speed_scale: (base_move * (1.0 + move_bonus))
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            melee_damage_scale: base_melee,
            weapon_damage_scale: (base_weapon * weapon_mods.gun_damage_mult)
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            shield_capacity_scale: (base_shield_cap * mods.shield_capacity_multiplier())
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            shield_recharge_rate_scale: (base_shield_rate * mods.shield_recharge_rate_multiplier())
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            elemental_chance_scale: (base_elem * weapon_mods.elemental_chance_mult)
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
        }
    }

    /// Folds class-agnostic [`GenericSkillBonusSummary`] modifiers into this profile with strict
    /// finite/clamp guards (`UNVERIFIED` host projection).
    pub fn with_generic_skill_bonuses(&self, bonuses: &GenericSkillBonusSummary) -> Self {
        let baseline = Self::for_class(self.class);
        let base_hp = sanitize_positive_clamped(
            self.base_max_health_lv1,
            baseline.base_max_health_lv1,
            MIN_BASE_HEALTH,
            MAX_BASE_HEALTH,
        );
        let base_cd = sanitize_positive_clamped(
            self.base_action_cooldown_sec,
            baseline.base_action_cooldown_sec,
            MIN_ACTION_COOLDOWN_SEC,
            MAX_ACTION_COOLDOWN_SEC,
        );
        let max_dur = if self.archetype == ActionSkillArchetype::Phaselock {
            MAX_PHASELOCK_DURATION_SEC
        } else {
            MAX_ACTION_DURATION_SEC
        };
        let base_dur = sanitize_positive_clamped(
            self.base_action_duration_sec,
            baseline.base_action_duration_sec,
            MIN_ACTION_DURATION_SEC,
            max_dur,
        );

        let base_move = sanitize_scale(self.move_speed_scale);
        let base_melee = sanitize_scale(self.melee_damage_scale);
        let base_weapon = sanitize_scale(self.weapon_damage_scale);
        let base_shield_cap = sanitize_scale(self.shield_capacity_scale);
        let base_shield_rate = sanitize_scale(self.shield_recharge_rate_scale);
        let base_elem = sanitize_scale(self.elemental_chance_scale);

        Self {
            class: self.class,
            archetype: self.archetype,
            base_max_health_lv1: (base_hp * bonuses.max_health_multiplier())
                .clamp(MIN_BASE_HEALTH, MAX_BASE_HEALTH),
            base_action_cooldown_sec: bonuses.effective_cooldown(base_cd),
            base_action_duration_sec: base_dur,
            move_speed_scale: base_move,
            melee_damage_scale: (base_melee * bonuses.melee_damage_multiplier())
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            weapon_damage_scale: (base_weapon * bonuses.gun_damage_multiplier())
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            shield_capacity_scale: (base_shield_cap * bonuses.shield_capacity_multiplier())
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER),
            shield_recharge_rate_scale: base_shield_rate,
            elemental_chance_scale: base_elem,
        }
    }
}

/// Aggregated class-agnostic percentage skill bonuses parsed dynamically from extracted skill tree
/// stat descriptions (`UNVERIFIED` host stand-in; zero hardcoded skill names).
///
/// Every field is an additive fractional bonus defaulting to `0.0` (meaning `1.0x` neutral
/// multiplier) and strictly sanitized to finite values in `-0.9..=9.0`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GenericSkillBonusSummary {
    /// Additive fractional gun / weapon damage bonus (e.g. `+0.15` for `+15% Gun Damage`).
    pub gun_damage_bonus: f32,
    /// Additive fractional fire rate bonus (e.g. `+0.10` for `+10% Fire Rate`).
    pub fire_rate_bonus: f32,
    /// Additive fractional reload speed bonus (e.g. `+0.125` for `+12.5% Reload Speed`).
    pub reload_speed_bonus: f32,
    /// Additive fractional maximum health bonus (e.g. `+0.20` for `+20% Max Health`).
    pub max_health_bonus: f32,
    /// Additive fractional shield capacity bonus (e.g. `+0.15` for `+15% Shield Capacity`).
    pub shield_capacity_bonus: f32,
    /// Additive fractional Action Skill cooldown-rate bonus (`+0.20` for `+20% Cooldown Rate`
    /// or `-20% Cooldown`, applied reciprocally as `base / (1.0 + cooldown_rate_bonus)`,
    /// **UNVERIFIED**).
    pub cooldown_rate_bonus: f32,
    /// Additive fractional melee damage bonus (e.g. `+0.25` for `+25% Melee Damage`).
    pub melee_damage_bonus: f32,
    /// Additive fractional critical hit damage bonus (e.g. `+0.18` for `+18% Critical Hit Damage`).
    pub crit_damage_bonus: f32,
}

impl GenericSkillBonusSummary {
    /// Multiplier applied to base gun damage (`0.1..=10.0`, **UNVERIFIED**).
    pub fn gun_damage_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.gun_damage_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to base fire rate (`0.1..=10.0`, **UNVERIFIED**).
    pub fn fire_rate_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.fire_rate_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to base reload speed (`0.1..=10.0`, **UNVERIFIED**).
    pub fn reload_speed_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.reload_speed_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to base maximum health (`0.1..=10.0`, **UNVERIFIED**).
    pub fn max_health_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.max_health_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to base shield capacity (`0.1..=10.0`, **UNVERIFIED**).
    pub fn shield_capacity_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.shield_capacity_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to base melee damage (`0.1..=10.0`, **UNVERIFIED**).
    pub fn melee_damage_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.melee_damage_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to base critical hit damage (`0.1..=10.0`, **UNVERIFIED**).
    pub fn crit_damage_multiplier(&self) -> f32 {
        (1.0 + sanitize_f32(self.crit_damage_bonus, 0.0)).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Computes effective Action Skill cooldown via `base / (1.0 + cooldown_rate_bonus)` clamped
    /// to safe finite bounds (**UNVERIFIED**).
    pub fn effective_cooldown(&self, base_cooldown_sec: f32) -> f32 {
        let base = sanitize_positive_clamped(
            base_cooldown_sec,
            crate::loadout::PHASELOCK_COOLDOWN_SECONDS,
            MIN_ACTION_COOLDOWN_SEC,
            MAX_ACTION_COOLDOWN_SEC,
        );
        let rate_scale = (1.0 + sanitize_f32(self.cooldown_rate_bonus, 0.0))
            .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER);
        let raw = base / rate_scale;
        if raw.is_finite() {
            raw.clamp(MIN_ACTION_COOLDOWN_SEC, MAX_ACTION_COOLDOWN_SEC)
        } else {
            base
        }
    }

    fn sanitize_fields(&mut self) {
        self.gun_damage_bonus = sanitize_f32(self.gun_damage_bonus, 0.0).clamp(-0.9, 9.0);
        self.fire_rate_bonus = sanitize_f32(self.fire_rate_bonus, 0.0).clamp(-0.9, 9.0);
        self.reload_speed_bonus = sanitize_f32(self.reload_speed_bonus, 0.0).clamp(-0.9, 9.0);
        self.max_health_bonus = sanitize_f32(self.max_health_bonus, 0.0).clamp(-0.9, 9.0);
        self.shield_capacity_bonus = sanitize_f32(self.shield_capacity_bonus, 0.0).clamp(-0.9, 9.0);
        self.cooldown_rate_bonus = sanitize_f32(self.cooldown_rate_bonus, 0.0).clamp(-0.9, 9.0);
        self.melee_damage_bonus = sanitize_f32(self.melee_damage_bonus, 0.0).clamp(-0.9, 9.0);
        self.crit_damage_bonus = sanitize_f32(self.crit_damage_bonus, 0.0).clamp(-0.9, 9.0);
    }
}

/// Parses data-driven percentage stat descriptions for any Vault Hunter's active allocated skills
/// with zero hardcoded skill names and strict finite/clamp bounds (`UNVERIFIED` host stand-in).
///
/// - `allocated`: `(skill_id, rank)` pairs from the active skill tree; untrained entries
///   (`rank == 0`) contribute nothing.
/// - `stats_lines`: `(skill_id, stat_text)` pairs carrying the skill's active-grade formatted stat
///   descriptions (e.g. `"+15% Gun Damage"`, `"-20% Cooldown"`, `"+12.5% Reload Speed"`). Only lines
///   whose `skill_id` matches an allocated skill with `rank > 0` (ASCII case-insensitive, trimmed)
///   and contain a finite percentage token are accumulated.
pub fn compute_generic_skill_bonuses(
    allocated: &[(String, u8)],
    stats_lines: &[(&str, &str)],
) -> GenericSkillBonusSummary {
    let mut out = GenericSkillBonusSummary::default();
    if allocated.is_empty() || stats_lines.is_empty() {
        return out;
    }

    let active_skills: BTreeSet<String> = allocated
        .iter()
        .filter(|(id, rank)| *rank > 0 && !id.trim().is_empty())
        .map(|(id, _)| id.trim().to_ascii_lowercase())
        .collect();
    if active_skills.is_empty() {
        return out;
    }

    for &(skill_id, stat_text) in stats_lines {
        let key = skill_id.trim().to_ascii_lowercase();
        if !active_skills.contains(&key) {
            continue;
        }
        let Some(raw_pct) = parse_first_percent_number(stat_text) else {
            continue;
        };
        if !raw_pct.is_finite() {
            continue;
        }
        let clamped_raw = raw_pct.clamp(-MAX_PARSED_MAGNITUDE, MAX_PARSED_MAGNITUDE);
        let frac = clamped_raw / 100.0;
        let label = stat_text.to_ascii_lowercase();
        classify_generic_stat_line(&mut out, &label, frac);
    }

    out.sanitize_fields();
    out
}

fn sanitize_positive_clamped(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

fn sanitize_scale(value: f32) -> f32 {
    sanitize_positive_clamped(value, 1.0, MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
}

/// Extracts the first standalone finite signed decimal percentage token (`[+-]?\d+(\.\d+)?\s*%`,
/// also accepting Unicode minus `\u{2212}`) from `text`. Rejects non-percentage numbers, malformed
/// double signs, and alphanumeric-prefixed fragments such as scientific notation overflow (`1e999%`).
fn parse_first_percent_number(text: &str) -> Option<f32> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let len = chars.len();
    let mut i = 0usize;
    while i < len {
        let (_, ch) = chars[i];
        let is_sign = ch == '+' || ch == '-' || ch == '\u{2212}';
        let starts_num = ch.is_ascii_digit()
            || (is_sign
                && i + 1 < len
                && (chars[i + 1].1.is_ascii_digit()
                    || (chars[i + 1].1 == '.'
                        && i + 2 < len
                        && chars[i + 2].1.is_ascii_digit())))
            || (ch == '.' && i + 1 < len && chars[i + 1].1.is_ascii_digit());
        if !starts_num {
            i += 1;
            continue;
        }
        // Reject tokens glued onto an identifier, exponent, dot, or duplicate sign (`1e999%`, `++15%`).
        let invalid_prefix = i > 0 && {
            let prev = chars[i - 1].1;
            prev.is_ascii_alphanumeric()
                || prev == '+'
                || prev == '-'
                || prev == '\u{2212}'
                || prev == '.'
        };

        let mut buf = String::new();
        if is_sign {
            buf.push(if ch == '+' { '+' } else { '-' });
            i += 1;
        }
        let mut saw_dot = false;
        let mut saw_digit = false;
        while i < len {
            let c = chars[i].1;
            if c.is_ascii_digit() {
                buf.push(c);
                saw_digit = true;
                i += 1;
            } else if c == '.' && !saw_dot {
                buf.push(c);
                saw_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if !saw_digit || invalid_prefix {
            continue;
        }
        let mut j = i;
        while j < len && chars[j].1.is_ascii_whitespace() {
            j += 1;
        }
        if j < len
            && chars[j].1 == '%'
            && let Ok(val) = buf.parse::<f32>()
            && val.is_finite()
        {
            return Some(val);
        }
    }
    None
}

fn classify_generic_stat_line(out: &mut GenericSkillBonusSummary, label: &str, frac: f32) {
    if label.contains("critical hit damage")
        || label.contains("critical damage")
        || label.contains("crit damage")
    {
        out.crit_damage_bonus += frac;
    } else if label.contains("melee damage") {
        out.melee_damage_bonus += frac;
    } else if label.contains("gun damage") || label.contains("weapon damage") {
        out.gun_damage_bonus += frac;
    } else if label.contains("fire rate") {
        out.fire_rate_bonus += frac;
    } else if label.contains("reload speed") {
        out.reload_speed_bonus += frac;
    } else if label.contains("max health") || label.contains("maximum health") {
        out.max_health_bonus += frac;
    } else if label.contains("shield capacity") || label.contains("max shield") {
        out.shield_capacity_bonus += frac;
    } else if label.contains("cooldown rate") {
        out.cooldown_rate_bonus += frac;
    } else if label.contains("cooldown") {
        // Negative cooldown percentage (e.g. "-20% Cooldown") represents faster recharge rate.
        out.cooldown_rate_bonus += -frac;
    }
}

// Compile-time Send guarantee so `ActionBridge` can move modifiers across UI/sim thread boundaries.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<LiveMayaSkillModifiers>();
    is_send::<ActionSkillArchetype>();
    is_send::<VaultHunterCombatProfile>();
    is_send::<GenericSkillBonusSummary>();
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn stat(before: &str, number: &str, after: &str) -> SkillStatLine {
        SkillStatLine {
            before: before.to_string(),
            number: number.to_string(),
            after: after.to_string(),
        }
    }

    fn configure_node(
        tree: &mut MayaSkillTreeState,
        branch_idx: usize,
        node_idx: usize,
        id: &str,
        name: &str,
        rank: u8,
        stats_by_grade: Vec<Vec<SkillStatLine>>,
    ) {
        let node = &mut tree.branches_mut()[branch_idx].nodes[node_idx];
        node.id = id.to_string();
        node.name = name.to_string();
        node.rank = rank;
        node.stats_by_grade = stats_by_grade;
    }

    #[test]
    fn empty_and_fallback_tree_produces_neutral_multipliers() {
        let tree = MayaSkillTreeState::with_points(10);
        let mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert!(!mods.phaselock_unlocked);
        assert_eq!(mods.revision, tree.revision());
        assert_eq!(mods.to_weapon_modifiers(false), WeaponSkillModifiers::default());
        assert_eq!(mods.to_weapon_modifiers(true), WeaponSkillModifiers::default());
        assert!((mods.phaselock_duration(5.0) - 5.0).abs() < 1e-6);
        assert!((mods.phaselock_cooldown(13.0) - 13.0).abs() < 1e-6);
        assert!((mods.shield_capacity_multiplier() - 1.0).abs() < 1e-6);
        assert!((mods.shield_recharge_delay_multiplier() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn synthetic_maya_skills_and_class_mod_bonuses_compute_all_modifiers() {
        // Synthetic invented values only (AGENTS.md rule 9) exercising every stat parser route.
        let mut tree = MayaSkillTreeState::with_points(30);
        assert_eq!(tree.allocate_action_skill(), Ok(1));

        // Motion: Ward, Accelerate, Suspension, Quicken, Fleet, Converge, plus untrained node.
        configure_node(
            &mut tree,
            0,
            0,
            "ward",
            "Ward",
            1,
            vec![
                vec![],
                vec![
                    stat("Shield Capacity: ", "+10%", ""),
                    stat("Shield Recharge Delay: ", "-10%", ""),
                ],
                vec![
                    stat("Shield Capacity: ", "+20%", ""),
                    stat("Shield Recharge Delay: ", "-20%", ""),
                ],
                vec![
                    stat("Shield Capacity: ", "+30%", ""),
                    stat("Shield Recharge Delay: ", "-30%", ""),
                ],
            ],
        );
        configure_node(
            &mut tree,
            0,
            1,
            "accelerate",
            "Accelerate",
            2,
            vec![
                vec![],
                vec![
                    stat("", "+4%", " Gun Damage"),
                    stat("", "+8%", " Bullet Speed"),
                ],
                vec![
                    stat("", "+8%", " Gun Damage"),
                    stat("", "+16%", " Bullet Speed"),
                ],
            ],
        );
        configure_node(
            &mut tree,
            0,
            2,
            "suspension",
            "Suspension",
            2,
            vec![
                vec![],
                vec![stat("Phaselock Duration: ", "+0.6", " seconds")],
                vec![stat("Phaselock Duration: ", "+1.2", " seconds")],
            ],
        );
        configure_node(
            &mut tree,
            0,
            3,
            "quicken",
            "Quicken",
            1,
            vec![vec![], vec![stat("Cooldown Rate: ", "+25%", "")]],
        );
        configure_node(
            &mut tree,
            0,
            4,
            "fleet",
            "Fleet",
            1,
            vec![vec![], vec![stat("Movement Speed: ", "+15%", "")]],
        );
        configure_node(&mut tree, 0, 5, "converge", "Converge", 1, vec![]);
        configure_node(
            &mut tree,
            0,
            6,
            "untrained_skill",
            "Untrained Skill",
            0,
            vec![vec![], vec![stat("Gun Damage: ", "+99%", "")]],
        );

        // Harmony: Sweet Release, Wreck, Elated, Mind's Eye.
        configure_node(
            &mut tree,
            1,
            0,
            "sweet_release",
            "Sweet Release",
            1,
            vec![
                vec![],
                vec![
                    stat("Life Orbs: ", "1", ""),
                    stat("Health Restored: ", "+18%", " per orb"),
                ],
            ],
        );
        configure_node(
            &mut tree,
            1,
            1,
            "wreck",
            "Wreck",
            1,
            vec![
                vec![],
                vec![
                    stat("Fire Rate: ", "+20%", ""),
                    stat("Gun Damage: ", "+15%", ""),
                ],
            ],
        );
        configure_node(
            &mut tree,
            1,
            2,
            "elated",
            "Elated",
            1,
            vec![vec![], vec![stat("Health Regeneration: ", "+3%", " / sec")]],
        );
        configure_node(
            &mut tree,
            1,
            3,
            "minds_eye",
            "Mind's Eye",
            1,
            vec![vec![], vec![stat("Critical Hit Damage: ", "+11%", "")]],
        );

        // Cataclysm: Foresight, Flicker, Helios, Ruin.
        configure_node(
            &mut tree,
            2,
            0,
            "foresight",
            "Foresight",
            1,
            vec![
                vec![],
                vec![
                    stat("Magazine Size: ", "+10%", ""),
                    stat("Reload Speed: ", "+12%", ""),
                ],
            ],
        );
        configure_node(
            &mut tree,
            2,
            1,
            "flicker",
            "Flicker",
            1,
            vec![vec![], vec![stat("Elemental Effect Chance: ", "+14%", "")]],
        );
        configure_node(&mut tree, 2, 2, "helios", "Helios", 2, vec![]);
        configure_node(&mut tree, 2, 3, "ruin", "Ruin", 1, vec![]);

        // Add Class Mod boosting Ward by +2 (effective grade 3)
        // and boosting an UNTRAINED skill ("untrained_skill" at rank 0 -> ignored!).
        let mut bonuses = BTreeMap::new();
        bonuses.insert("ward".to_string(), 2);
        bonuses.insert("untrained_skill".to_string(), 4);
        assert!(tree.set_class_mod_context("Synthetic Siren Mod", bonuses));

        let mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert!(mods.phaselock_unlocked);
        assert!((mods.shield_capacity_multiplier() - 1.30).abs() < 1e-5);
        // Live BL2 reciprocal delay formula: -30% -> 1.0 / (1.0 + 0.30)
        assert!((mods.shield_recharge_delay_multiplier() - (1.0 / 1.30)).abs() < 1e-5);
        assert!((mods.phaselock_duration(5.0) - 6.2).abs() < 1e-5);
        // 13.0 / (1.0 + 0.25) = 10.4
        assert!((mods.phaselock_cooldown(13.0) - 10.4).abs() < 1e-5);
        assert!((mods.phaselock_kill_heal_pct - 0.18).abs() < 1e-5);
        assert!((mods.phaselock_health_regen_pct - 0.03).abs() < 1e-5);
        assert!((mods.move_speed_bonus - 0.15).abs() < 1e-5);
        assert_eq!(mods.helios_rank, 2);
        assert_eq!(mods.ruin_rank, 1);
        assert_eq!(mods.converge_rank, 1);

        // Without Phaselock active: Accelerate + Foresight + Flicker + Mind's Eye apply, NOT Wreck!
        let inactive_w = mods.to_weapon_modifiers(false);
        assert!((inactive_w.gun_damage_mult - 1.08).abs() < 1e-5);
        assert!((inactive_w.fire_rate_mult - 1.0).abs() < 1e-5);
        assert!((inactive_w.projectile_speed_mult - 1.16).abs() < 1e-5);
        assert!((inactive_w.mag_size_mult - 1.10).abs() < 1e-5);
        assert!((inactive_w.reload_speed_mult - 1.12).abs() < 1e-5);
        assert!((inactive_w.crit_damage_mult - 1.11).abs() < 1e-5);
        assert!((inactive_w.elemental_chance_mult - 1.14).abs() < 1e-5);

        // With Phaselock active: Wreck adds +15% gun damage and +20% fire rate!
        let active_w = mods.to_weapon_modifiers(true);
        assert!((active_w.gun_damage_mult - 1.23).abs() < 1e-5);
        assert!((active_w.fire_rate_mult - 1.20).abs() < 1e-5);

        // Class Mod pushing past table end clamps cleanly to last non-empty grade.
        let mut over = BTreeMap::new();
        over.insert("ward".to_string(), 9);
        assert!(tree.set_class_mod_context("Extreme Mod", over));
        let clamped_mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert!((clamped_mods.shield_capacity_multiplier() - 1.30).abs() < 1e-5);

        // Respec clears all ranks back to neutral.
        assert!(tree.refund_all() > 0);
        let after_respec = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert!(!after_respec.phaselock_unlocked);
        assert_eq!(after_respec.to_weapon_modifiers(true), WeaponSkillModifiers::default());
        assert!((after_respec.shield_capacity_multiplier() - 1.0).abs() < 1e-6);
        assert!((after_respec.phaselock_duration(5.0) - 5.0).abs() < 1e-6);
        assert!((after_respec.phaselock_cooldown(13.0) - 13.0).abs() < 1e-6);
        assert_eq!(after_respec.helios_rank, 0);
        assert_eq!(after_respec.ruin_rank, 0);
    }

    #[test]
    fn malformed_nan_and_extreme_stat_strings_are_sanitized_safely() {
        let mut tree = MayaSkillTreeState::with_points(5);
        configure_node(
            &mut tree,
            0,
            0,
            "ward",
            "Ward",
            1,
            vec![
                vec![],
                vec![
                    stat("Shield Capacity: ", "NaN%", ""),
                    stat("Shield Recharge Delay: ", "-99999%", ""),
                    stat("Phaselock Duration: ", "-500", " seconds"),
                    stat("Cooldown Rate: ", "-500%", ""),
                    stat("Gun Damage: ", "inf%", ""),
                    stat("Fire Rate: ", "999999%", ""),
                ],
            ],
        );

        let mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert!(mods.shield_capacity_multiplier().is_finite());
        assert!(mods.shield_recharge_delay_multiplier() >= MIN_SHIELD_DELAY_MULTIPLIER);
        assert!(mods.phaselock_duration(5.0) >= MIN_PHASELOCK_DURATION_SEC);
        assert!(mods.phaselock_cooldown(13.0) >= MIN_PHASELOCK_COOLDOWN_SEC);
        let w = mods.to_weapon_modifiers(true);
        assert!(w.gun_damage_mult.is_finite() && w.gun_damage_mult >= MIN_STAT_MULTIPLIER);
        assert!(w.fire_rate_mult.is_finite() && w.fire_rate_mult <= MAX_STAT_MULTIPLIER);

        // Manually injected NaN/Inf fields are also sanitized safely.
        let poison = LiveMayaSkillModifiers {
            shield_capacity_bonus: f32::NAN,
            shield_recharge_delay_bonus: f32::NEG_INFINITY,
            gun_damage_bonus: f32::INFINITY,
            fire_rate_bonus: f32::NAN,
            phaselock_duration_add_sec: f32::NAN,
            cooldown_rate_bonus: f32::NAN,
            ..LiveMayaSkillModifiers::default()
        };
        assert_eq!(poison.shield_capacity_multiplier(), 1.0);
        assert_eq!(poison.shield_recharge_delay_multiplier(), 1.0);
        assert_eq!(poison.phaselock_duration(f32::NAN), crate::loadout::PHASELOCK_DURATION_SECONDS);
        assert_eq!(poison.phaselock_cooldown(f32::NAN), crate::loadout::PHASELOCK_COOLDOWN_SECONDS);
        let pw = poison.to_weapon_modifiers(true);
        assert_eq!(pw.gun_damage_mult, 1.0);
        assert_eq!(pw.fire_rate_mult, 1.0);
    }

    #[test]
    fn shield_regeneration_stat_line_does_not_classify_as_passive_health_regen() {
        let mut tree = MayaSkillTreeState::with_points(5);
        configure_node(
            &mut tree,
            0,
            2,
            "inertia",
            "Inertia",
            1,
            vec![
                vec![],
                vec![stat("Regenerate ", "4%", " Shield per second")],
            ],
        );
        let mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert_eq!(mods.passive_health_regen_pct, 0.0);
        assert_eq!(mods.phaselock_health_regen_pct, 0.0);
    }

    #[test]
    fn shield_recharge_delay_uses_reciprocal_scaling_for_reductions_and_linear_for_penalties() {
        let mut g2 = LiveMayaSkillModifiers::default();
        g2.shield_recharge_delay_bonus = -0.16;
        assert!((g2.shield_recharge_delay_multiplier() - (1.0 / 1.16)).abs() < 1e-6);

        let mut g5 = LiveMayaSkillModifiers::default();
        g5.shield_recharge_delay_bonus = -0.40;
        assert!((g5.shield_recharge_delay_multiplier() - (1.0 / 1.40)).abs() < 1e-6);

        // Class Mod rank 10 (-80%) stays well above 0 via reciprocal 1 / 1.80.
        let mut g10 = LiveMayaSkillModifiers::default();
        g10.shield_recharge_delay_bonus = -0.80;
        assert!((g10.shield_recharge_delay_multiplier() - (1.0 / 1.80)).abs() < 1e-6);

        // Positive penalty increases delay linearly.
        let mut penalty = LiveMayaSkillModifiers::default();
        penalty.shield_recharge_delay_bonus = 0.25;
        assert!((penalty.shield_recharge_delay_multiplier() - 1.25).abs() < 1e-6);
    }

    #[test]
    fn vault_hunter_combat_profiles_cover_all_six_classes_with_distinct_archetypes_and_maya_parity() {
        let mut archetypes = BTreeSet::new();
        for class in VaultHunterClass::ALL {
            let p = VaultHunterCombatProfile::for_class(class);
            assert_eq!(p.class, class);
            assert!(p.base_max_health_lv1.is_finite() && p.base_max_health_lv1 > 0.0);
            assert!(p.base_action_cooldown_sec.is_finite() && p.base_action_cooldown_sec > 0.0);
            assert!(p.base_action_duration_sec.is_finite() && p.base_action_duration_sec > 0.0);
            assert!(p.move_speed_scale.is_finite() && p.move_speed_scale > 0.0);
            assert!(p.melee_damage_scale.is_finite() && p.melee_damage_scale > 0.0);
            assert!(p.weapon_damage_scale.is_finite() && p.weapon_damage_scale > 0.0);
            assert!(p.shield_capacity_scale.is_finite() && p.shield_capacity_scale > 0.0);
            assert!(p.shield_recharge_rate_scale.is_finite() && p.shield_recharge_rate_scale > 0.0);
            assert!(p.elemental_chance_scale.is_finite() && p.elemental_chance_scale > 0.0);
            assert!(archetypes.insert(p.archetype), "duplicate archetype for {class:?}");
        }
        assert_eq!(archetypes.len(), 6);

        // Siren matches Maya's exact live-play baselines and Default.
        let siren = VaultHunterCombatProfile::for_class(VaultHunterClass::Siren);
        assert_eq!(VaultHunterCombatProfile::default(), siren);
        assert_eq!(siren.archetype, ActionSkillArchetype::Phaselock);
        assert_eq!(siren.base_action_cooldown_sec, crate::loadout::PHASELOCK_COOLDOWN_SECONDS);
        assert_eq!(siren.base_action_duration_sec, crate::loadout::PHASELOCK_DURATION_SECONDS);
        assert!((siren.base_max_health_lv1 - 90.4).abs() < 1e-6);
        assert_eq!(siren.move_speed_scale, 1.0);
        assert_eq!(siren.melee_damage_scale, 1.0);
        assert_eq!(siren.weapon_damage_scale, 1.0);
        assert_eq!(siren.shield_capacity_scale, 1.0);
        assert_eq!(siren.shield_recharge_rate_scale, 1.0);
        assert_eq!(siren.elemental_chance_scale, 1.0);

        // Labelled UNVERIFIED host stand-in timings for the remaining 5 Vault Hunters.
        let commando = VaultHunterCombatProfile::for_class(VaultHunterClass::Commando);
        assert_eq!(commando.archetype, ActionSkillArchetype::DeployTurret);
        assert_eq!((commando.base_action_cooldown_sec, commando.base_action_duration_sec), (42.0, 20.0));

        let gunzerker = VaultHunterCombatProfile::for_class(VaultHunterClass::Gunzerker);
        assert_eq!(gunzerker.archetype, ActionSkillArchetype::DualWield);
        assert_eq!((gunzerker.base_action_cooldown_sec, gunzerker.base_action_duration_sec), (42.0, 20.0));

        let assassin = VaultHunterCombatProfile::for_class(VaultHunterClass::Assassin);
        assert_eq!(assassin.archetype, ActionSkillArchetype::StealthDecoy);
        assert_eq!((assassin.base_action_cooldown_sec, assassin.base_action_duration_sec), (15.0, 5.0));

        let mechromancer = VaultHunterCombatProfile::for_class(VaultHunterClass::Mechromancer);
        assert_eq!(mechromancer.archetype, ActionSkillArchetype::SummonCompanion);
        assert_eq!(
            (mechromancer.base_action_cooldown_sec, mechromancer.base_action_duration_sec),
            (60.0, 60.0)
        );

        let psycho = VaultHunterCombatProfile::for_class(VaultHunterClass::Psycho);
        assert_eq!(psycho.archetype, ActionSkillArchetype::MeleeRampage);
        assert_eq!((psycho.base_action_cooldown_sec, psycho.base_action_duration_sec), (120.0, 15.0));
    }

    #[test]
    fn with_maya_skill_modifiers_folds_live_bonuses_and_clamps_non_finite_extremes() {
        let siren = VaultHunterCombatProfile::for_class(VaultHunterClass::Siren);

        // Neutral modifiers preserve the baseline profile identically.
        assert_eq!(siren.with_maya_skill_modifiers(&LiveMayaSkillModifiers::default()), siren);

        // Synthetic bonuses fold cleanly into unified profile fields (excluding Phaselock-only Wreck).
        let mods = LiveMayaSkillModifiers {
            cooldown_rate_bonus: 0.25,
            phaselock_duration_add_sec: 1.5,
            move_speed_bonus: 0.20,
            gun_damage_bonus: 0.15,
            wreck_gun_damage_bonus: 0.30,
            shield_capacity_bonus: 0.30,
            shield_recharge_rate_bonus: 0.12,
            elemental_chance_bonus: 0.14,
            ..LiveMayaSkillModifiers::default()
        };
        let folded = siren.with_maya_skill_modifiers(&mods);
        assert_eq!(folded.class, VaultHunterClass::Siren);
        assert_eq!(folded.archetype, ActionSkillArchetype::Phaselock);
        assert!((folded.base_action_cooldown_sec - mods.phaselock_cooldown(13.0)).abs() < 1e-5);
        assert!((folded.base_action_duration_sec - mods.phaselock_duration(5.0)).abs() < 1e-5);
        assert!((folded.move_speed_scale - 1.20).abs() < 1e-5);
        assert!((folded.melee_damage_scale - 1.0).abs() < 1e-5);
        assert!((folded.weapon_damage_scale - 1.15).abs() < 1e-5);
        assert!((folded.shield_capacity_scale - 1.30).abs() < 1e-5);
        assert!((folded.shield_recharge_rate_scale - 1.12).abs() < 1e-5);
        assert!((folded.elemental_chance_scale - 1.14).abs() < 1e-5);

        // Non-finite / extreme modifiers and corrupted base profile fields are clamped safely.
        let mut corrupted = siren;
        corrupted.base_max_health_lv1 = f32::NAN;
        corrupted.base_action_cooldown_sec = -5.0;
        corrupted.base_action_duration_sec = f32::INFINITY;
        corrupted.move_speed_scale = f32::NEG_INFINITY;
        corrupted.melee_damage_scale = 0.0;
        corrupted.weapon_damage_scale = 9999.0;
        corrupted.shield_capacity_scale = f32::NAN;
        corrupted.shield_recharge_rate_scale = -10.0;
        corrupted.elemental_chance_scale = f32::INFINITY;

        let extreme_mods = LiveMayaSkillModifiers {
            cooldown_rate_bonus: f32::INFINITY,
            phaselock_duration_add_sec: 99_999.0,
            move_speed_bonus: f32::NAN,
            gun_damage_bonus: 99_999.0,
            shield_capacity_bonus: -99_999.0,
            shield_recharge_rate_bonus: f32::NEG_INFINITY,
            elemental_chance_bonus: 500.0,
            ..LiveMayaSkillModifiers::default()
        };
        let safe = corrupted.with_maya_skill_modifiers(&extreme_mods);
        assert!((safe.base_max_health_lv1 - siren.base_max_health_lv1).abs() < 1e-5);
        assert!(
            safe.base_action_cooldown_sec.is_finite()
                && (MIN_ACTION_COOLDOWN_SEC..=MAX_ACTION_COOLDOWN_SEC)
                    .contains(&safe.base_action_cooldown_sec)
        );
        assert!(
            safe.base_action_duration_sec.is_finite()
                && (MIN_ACTION_DURATION_SEC..=MAX_PHASELOCK_DURATION_SEC)
                    .contains(&safe.base_action_duration_sec)
        );
        for scale in [
            safe.move_speed_scale,
            safe.melee_damage_scale,
            safe.weapon_damage_scale,
            safe.shield_capacity_scale,
            safe.shield_recharge_rate_scale,
            safe.elemental_chance_scale,
        ] {
            assert!(
                scale.is_finite() && (MIN_STAT_MULTIPLIER..=MAX_STAT_MULTIPLIER).contains(&scale),
                "scale out of bounds: {scale}"
            );
        }
    }

    #[test]
    fn compute_generic_skill_bonuses_parses_synthetic_stats_and_ignores_untrained() {
        let allocated = vec![
            ("syn_gun".to_string(), 3),
            ("syn_cd".to_string(), 2),
            ("syn_reload".to_string(), 4),
            ("syn_tank".to_string(), 5),
            ("syn_melee".to_string(), 1),
            ("syn_crit".to_string(), 2),
            ("syn_untrained".to_string(), 0),
        ];
        let stats_lines = [
            ("SYN_GUN", "+15% Gun Damage"),
            ("syn_gun", "+10% Fire Rate"),
            ("syn_cd", "-20% Cooldown"),
            ("syn_cd", "Cooldown Rate: +25%"),
            ("syn_cd", "\u{2212}10% Cooldown"),
            ("syn_reload", "+12.5% Reload Speed"),
            ("syn_tank", "+18% Max Health"),
            ("syn_tank", "+22% Shield Capacity"),
            ("syn_melee", "+30% Melee Damage"),
            ("syn_crit", "+16% Critical Hit Damage"),
            // Untrained (rank 0) and unlisted skills must be ignored.
            ("syn_untrained", "+99% Gun Damage"),
            ("syn_missing", "+75% Max Health"),
        ];

        let summary = compute_generic_skill_bonuses(&allocated, &stats_lines);
        assert!((summary.gun_damage_bonus - 0.15).abs() < 1e-5);
        assert!((summary.fire_rate_bonus - 0.10).abs() < 1e-5);
        assert!((summary.reload_speed_bonus - 0.125).abs() < 1e-5);
        assert!((summary.max_health_bonus - 0.18).abs() < 1e-5);
        assert!((summary.shield_capacity_bonus - 0.22).abs() < 1e-5);
        // -20% Cooldown (+0.20) + +25% Cooldown Rate (+0.25) + −10% Cooldown (+0.10) = +0.55.
        assert!((summary.cooldown_rate_bonus - 0.55).abs() < 1e-5);
        assert!((summary.melee_damage_bonus - 0.30).abs() < 1e-5);
        assert!((summary.crit_damage_bonus - 0.16).abs() < 1e-5);

        assert!((summary.gun_damage_multiplier() - 1.15).abs() < 1e-5);
        assert!((summary.fire_rate_multiplier() - 1.10).abs() < 1e-5);
        assert!((summary.reload_speed_multiplier() - 1.125).abs() < 1e-5);
        assert!((summary.max_health_multiplier() - 1.18).abs() < 1e-5);
        assert!((summary.shield_capacity_multiplier() - 1.22).abs() < 1e-5);
        assert!((summary.melee_damage_multiplier() - 1.30).abs() < 1e-5);
        assert!((summary.crit_damage_multiplier() - 1.16).abs() < 1e-5);

        // Folding generic bonuses into a non-Siren profile scales health, cooldown, melee, weapon, shield.
        let psycho = VaultHunterCombatProfile::for_class(VaultHunterClass::Psycho);
        let folded = psycho.with_generic_skill_bonuses(&summary);
        assert!((folded.base_max_health_lv1 - 90.4 * 1.18).abs() < 1e-3);
        assert!((folded.base_action_cooldown_sec - 120.0 / 1.55).abs() < 1e-4);
        assert!((folded.melee_damage_scale - 1.30).abs() < 1e-5);
        assert!((folded.weapon_damage_scale - 1.15).abs() < 1e-5);
        assert!((folded.shield_capacity_scale - 1.22).abs() < 1e-5);
    }

    #[test]
    fn compute_generic_skill_bonuses_sanitizes_malformed_non_finite_and_overflow_inputs() {
        assert_eq!(compute_generic_skill_bonuses(&[], &[("a", "+15% Gun Damage")]), GenericSkillBonusSummary::default());
        assert_eq!(compute_generic_skill_bonuses(&[("a".to_string(), 1)], &[]), GenericSkillBonusSummary::default());

        let allocated = vec![("syn_bad".to_string(), 3)];
        let stats_lines = [
            ("syn_bad", "NaN% Gun Damage"),
            ("syn_bad", "inf% Fire Rate"),
            ("syn_bad", "-inf% Reload Speed"),
            ("syn_bad", "1e999% Max Health"),
            ("syn_bad", "9999999999999999999999999999999999999999% Shield Capacity"),
            ("syn_bad", "++15% Gun Damage"),
            ("syn_bad", "+50 Max Health"),
            ("syn_bad", "no digits here Fire Rate"),
            ("syn_bad", "+99999% Melee Damage"),
            ("syn_bad", "-99999% Critical Hit Damage"),
            ("syn_bad", "-99999% Cooldown"),
        ];

        let summary = compute_generic_skill_bonuses(&allocated, &stats_lines);
        assert_eq!(summary.gun_damage_bonus, 0.0);
        assert_eq!(summary.fire_rate_bonus, 0.0);
        assert_eq!(summary.reload_speed_bonus, 0.0);
        assert_eq!(summary.max_health_bonus, 0.0);
        assert_eq!(summary.shield_capacity_bonus, 0.0);
        assert!((summary.melee_damage_bonus - 9.0).abs() < 1e-6);
        assert!((summary.crit_damage_bonus - (-0.9)).abs() < 1e-6);
        assert!((summary.cooldown_rate_bonus - 9.0).abs() < 1e-6);
        assert_eq!(summary.melee_damage_multiplier(), MAX_STAT_MULTIPLIER);
        assert!((summary.crit_damage_multiplier() - MIN_STAT_MULTIPLIER).abs() < 1e-6);

        // Manually poisoned GenericSkillBonusSummary stays finite and bounded through all getters.
        let poison = GenericSkillBonusSummary {
            gun_damage_bonus: f32::NAN,
            fire_rate_bonus: f32::INFINITY,
            reload_speed_bonus: f32::NEG_INFINITY,
            max_health_bonus: f32::NAN,
            shield_capacity_bonus: f32::INFINITY,
            cooldown_rate_bonus: f32::NAN,
            melee_damage_bonus: f32::NEG_INFINITY,
            crit_damage_bonus: f32::NAN,
        };
        assert_eq!(poison.gun_damage_multiplier(), 1.0);
        assert_eq!(poison.fire_rate_multiplier(), 1.0);
        assert_eq!(poison.reload_speed_multiplier(), 1.0);
        assert_eq!(poison.max_health_multiplier(), 1.0);
        assert_eq!(poison.shield_capacity_multiplier(), 1.0);
        assert_eq!(poison.melee_damage_multiplier(), 1.0);
        assert_eq!(poison.crit_damage_multiplier(), 1.0);
        assert_eq!(poison.effective_cooldown(f32::NAN), crate::loadout::PHASELOCK_COOLDOWN_SECONDS);
    }
}
