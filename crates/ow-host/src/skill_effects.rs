//! Owner: lane SM2-SKILLS-LIVE-AND-POLISH (`lane/sm2-live-maya-skill-effects-and-card-polish`).
//! Data-driven live Maya skill effect modifiers for `ow-host --play`, computed dynamically at runtime from
//! [`MayaSkillTreeState`] (`SkillNodeDesc::stats_by_grade` extracted from the player's installed Borderlands 2
//! packages) and combined via clean-room `ow-skills` / `ow-attr` rules.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & verification status (`AGENTS.md` rules 1 & 7):**
//! - Zero game-derived skill stat tables or descriptions are hardcoded here: [`LiveMayaSkillModifiers::from_skill_tree`]
//!   parses every trained skill's active `stats_by_grade` entry dynamically at runtime (`grade + class_mod_bonus`),
//!   yielding neutral (`0.0` bonus / `1.0` multiplier) modifiers whenever no skills are invested or `stats_by_grade`
//!   is empty.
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
//!   stand-ins, and `MIN_*`/`MAX_*` host guardrails remain **UNVERIFIED** in the running game.

use ow_assets::skill_tree::SkillStatLine;
use ow_attr::stack::ModifierType;

use crate::inventory_movie::status_tabs::MayaSkillTreeState;
use crate::weapon::WeaponSkillModifiers;

/// Clean-room verification record cited by this module.
pub const RECORD: &str = "crates/ow-skills/src/phaselock.rs; docs/verification/NATIVE_ATTRIBUTES.md; lane SM2-SKILLS-LIVE-AND-POLISH";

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

// Compile-time Send guarantee so `ActionBridge` can move modifiers across UI/sim thread boundaries.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<LiveMayaSkillModifiers>();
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
}
