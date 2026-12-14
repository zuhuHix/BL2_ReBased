//! Owner: lane SM2-SKILLS-LIVE-AND-POLISH (`lane/sm2-live-maya-skill-effects-and-card-polish`);
//! extended by lane WC3-VAULT-HUNTER-PROFILES-AND-CLASS-MODIFIERS
//! (`lane/wc3-vault-hunter-profiles-and-class-modifiers`) and lane PHASE-C1
//! (`lane/phase-c1-six-vh-action-skills`).
//! Data-driven live skill effect modifiers, multi-class [`VaultHunterCombatProfile`] baselines, and
//! deterministic 6-Vault-Hunter [`ActionSkillRuntime`] state machines for `ow-host --play`, computed
//! dynamically at runtime from [`MayaSkillTreeState`] / extracted skill tree stat descriptions
//! (`SkillNodeDesc::stats_by_grade` extracted from the player's installed Borderlands 2 packages)
//! and combined via clean-room `ow-skills` / `ow-attr` rules.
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
//!     remains `1.0x` (`440`) at full shield (enforced by [`LiveMayaSkillModifiers::active_fleet_move_bonus`]).
//!   - `Mind's Eye` (`g0 -> g3 -> g5`): linear per-grade critical hit damage scaling (`5:3` delta ratio).
//!   - `Accelerate` (`g5`): increases active weapon `InstantHitDamage`.
//!   - `Foresight` (`g5`): decreases active weapon `ReloadTime` reciprocally via reload speed bonus.
//! - **Remaining `UNVERIFIED`**: cooldown-rate scaling (`Quicken`), `Suspension` runtime Phaselock duration,
//!   `Wreck` Phaselock-active gating, `Elated` / `Sweet Release` healing, `Helios` / `Ruin` / `Converge` /
//!   `Cloud Kill` / `Chain Reaction` host stand-ins, all [`VaultHunterCombatProfile`] class baselines /
//!   [`ActionSkillArchetype`] parameters (non-Siren action skill durations/cooldowns and level-1 base health
//!   across classes), all 6 Vault Hunter [`ActionSkillRuntime`] state-machine timings/ranges/damages/events
//!   (Phaselock whiff refund, Sabre Turret fire cadence & early recall refund, Gunzerking buffs/regen/DR,
//!   Decepti0n cloak ambush scaling & shock blast, Deathtrap chase/attack & Anarchy stack hooks, Buzz Axe
//!   Rampage melee scaling/DR/kill heal), [`GenericSkillBonusSummary`] percentage folding, and `MIN_*`/`MAX_*`
//!   host guardrails remain **UNVERIFIED** in the running game.

use std::collections::BTreeSet;

use ow_assets::skill_tree::SkillStatLine;
use ow_attr::stack::ModifierType;
use ow_core::num::{atan2_f64, cos_f64, pow_f64, sin_f64, sqrt_f64};

use crate::inventory_movie::status_tabs::MayaSkillTreeState;
use crate::pause_movie::VaultHunterClass;
use crate::weapon::WeaponSkillModifiers;

/// Clean-room verification record cited by this module.
pub const RECORD: &str = "crates/ow-skills/src/phaselock.rs; docs/verification/NATIVE_ATTRIBUTES.md; docs/verification/NATIVE_PROGRESSION.md; lane SM2-SKILLS-LIVE-AND-POLISH; lane WC3-VAULT-HUNTER-PROFILES-AND-CLASS-MODIFIERS; lane PHASE-C1";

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

// ---------------------------------------------------------------------------------------------------------------
// Action Skill runtime & Maya combat trigger constants (ALL UNVERIFIED host stand-ins)
// ---------------------------------------------------------------------------------------------------------------

/// Maya Converge pull radius, uu (`UNVERIFIED` host stand-in).
const CONVERGE_PULL_RADIUS_UU: f32 = 650.0;
/// Maya Cloud Kill base corrosive DPS at level 1 (`UNVERIFIED` host stand-in).
const CLOUD_KILL_BASE_DPS: f32 = 18.0;
/// Maya Cloud Kill active acid cloud duration, seconds (`UNVERIFIED` host stand-in).
const CLOUD_KILL_DURATION_SEC: f32 = 5.0;
/// Maya Cloud Kill re-trigger cooldown, seconds (`UNVERIFIED` host stand-in).
const CLOUD_KILL_COOLDOWN_SEC: f32 = 7.0;
/// Maya Cloud Kill acid cloud radius, uu (`UNVERIFIED` host stand-in).
const CLOUD_KILL_RADIUS_UU: f32 = 250.0;
/// Maya Cloud Kill damage tick cadence, seconds (`UNVERIFIED` host stand-in).
const CLOUD_KILL_TICK_INTERVAL_SEC: f32 = 0.5;
/// Maya Chain Reaction ricochet chance per effective rank (`UNVERIFIED` host stand-in).
const CHAIN_REACTION_CHANCE_PER_RANK: f32 = 0.08;
/// Maya Chain Reaction maximum ricochet chance cap (`UNVERIFIED` host stand-in).
const CHAIN_REACTION_MAX_CHANCE: f32 = 0.80;
/// Maya Phaselock whiff partial cooldown when no target is in range, seconds (`UNVERIFIED` host stand-in).
const PHASELOCK_WHIFF_COOLDOWN_SEC: f32 = 3.0;
/// Maya Helios level-1 base fiery burst damage per rank (`UNVERIFIED` host stand-in).
const HELIOS_BASE_BURST_DAMAGE: f32 = 45.0;

/// Axton Sabre Turret forward deploy distance, uu (`UNVERIFIED` host stand-in).
const TURRET_DEPLOY_DISTANCE_UU: f32 = 150.0;
/// Axton Sabre Turret target acquisition range, uu (`UNVERIFIED` host stand-in).
const TURRET_RANGE_UU: f32 = 2200.0;
/// Axton Sabre Turret fire cadence, shots per second (`UNVERIFIED` host stand-in).
const TURRET_FIRE_RATE_HZ: f32 = 6.0;
/// Axton Sabre Turret level-1 base shot damage (`UNVERIFIED` host stand-in).
const TURRET_BASE_SHOT_DAMAGE: f32 = 14.0;
/// Axton Sabre Turret level-1 base health (`UNVERIFIED` host stand-in).
const TURRET_BASE_HEALTH: f32 = 180.0;
/// Maximum cooldown fraction refundable by early Sabre Turret recall (`UNVERIFIED` host stand-in).
const TURRET_MAX_RECALL_REFUND_FRAC: f32 = 0.95;

/// Salvador Gunzerking incoming damage multiplier (`0.50` = 50% damage reduction; `UNVERIFIED` host stand-in).
const GUNZERKING_DAMAGE_TAKEN_MULT: f32 = 0.50;
/// Salvador Gunzerking active fire-rate multiplier (`UNVERIFIED` host stand-in).
const GUNZERKING_FIRE_RATE_MULT: f32 = 1.25;
/// Salvador Gunzerking active gun-damage multiplier (`UNVERIFIED` host stand-in).
const GUNZERKING_GUN_DAMAGE_MULT: f32 = 1.20;
/// Salvador Gunzerking active reload-speed multiplier (`UNVERIFIED` host stand-in).
const GUNZERKING_RELOAD_SPEED_MULT: f32 = 1.25;
/// Salvador Gunzerking instant activation health restore fraction (`UNVERIFIED` host stand-in).
const GUNZERKING_ACTIVATION_HEAL_FRAC: f32 = 0.50;
/// Salvador Gunzerking continuous health regeneration per second (fraction of max health; `UNVERIFIED`).
const GUNZERKING_HEALTH_REGEN_PCT_PER_SEC: f32 = 0.025;
/// Salvador Gunzerking continuous ammo regeneration fraction per second (`UNVERIFIED`).
const GUNZERKING_AMMO_REGEN_FRAC_PER_SEC: f32 = 0.05;

/// Zer0 Decepti0n active cloak movement speed multiplier (`UNVERIFIED` host stand-in).
const DECEPTION_MOVE_SPEED_MULT: f32 = 1.35;
/// Zer0 Decepti0n maximum ambush gun damage multiplier at end of cloak timer (`1.0 -> 3.0x`; `UNVERIFIED`).
const DECEPTION_MAX_GUN_MULT: f32 = 3.0;
/// Zer0 Decepti0n maximum ambush melee damage multiplier at end of cloak timer (`1.0 -> 6.5x`; `UNVERIFIED`).
const DECEPTION_MAX_MELEE_MULT: f32 = 6.5;
/// Zer0 holographic decoy level-1 base health (`UNVERIFIED` host stand-in).
const DECOY_BASE_HEALTH: f32 = 120.0;
/// Zer0 holographic decoy shock blast radius on cloak break / expiry, uu (`UNVERIFIED` host stand-in).
const DECOY_BLAST_RADIUS_UU: f32 = 350.0;
/// Zer0 holographic decoy level-1 base shock blast damage (`UNVERIFIED` host stand-in).
const DECOY_BLAST_BASE_DAMAGE: f32 = 40.0;

/// Gaige Deathtrap enemy acquisition range, uu (`UNVERIFIED` host stand-in).
const DEATHTRAP_RANGE_UU: f32 = 2500.0;
/// Gaige Deathtrap melee engagement reach, uu (`UNVERIFIED` host stand-in).
const DEATHTRAP_MELEE_RANGE_UU: f32 = 180.0;
/// Gaige Deathtrap ranged shock beam reach, uu (`UNVERIFIED` host stand-in).
const DEATHTRAP_BEAM_RANGE_UU: f32 = 1400.0;
/// Gaige Deathtrap pursuit flight speed, uu/s (`UNVERIFIED` host stand-in).
const DEATHTRAP_SPEED_UU_PER_SEC: f32 = 550.0;
/// Gaige Deathtrap idle hover orbit radius around player, uu (`UNVERIFIED` host stand-in).
const DEATHTRAP_HOVER_OFFSET_XY_UU: f32 = 120.0;
/// Gaige Deathtrap hover height offset above player, uu (`UNVERIFIED` host stand-in).
const DEATHTRAP_HOVER_OFFSET_Z_UU: f32 = 80.0;
/// Gaige Deathtrap level-1 base health (`UNVERIFIED` host stand-in).
const DEATHTRAP_BASE_HEALTH: f32 = 220.0;
/// Gaige Deathtrap level-1 base melee slash damage (`UNVERIFIED` host stand-in).
const DEATHTRAP_MELEE_BASE_DAMAGE: f32 = 36.0;
/// Gaige Deathtrap level-1 base ranged beam damage (`UNVERIFIED` host stand-in).
const DEATHTRAP_BEAM_BASE_DAMAGE: f32 = 22.0;
/// Gaige Deathtrap melee attack cadence, seconds (`UNVERIFIED` host stand-in).
const DEATHTRAP_MELEE_COOLDOWN_SEC: f32 = 1.0;
/// Gaige Deathtrap ranged beam cadence, seconds (`UNVERIFIED` host stand-in).
const DEATHTRAP_BEAM_COOLDOWN_SEC: f32 = 1.5;
/// Gaige Anarchy stack cap (`UNVERIFIED` host stand-in).
const MAX_ANARCHY_STACKS: u16 = 400;
/// Gaige Anarchy additive gun damage fraction per stack (`+1.75%`; `UNVERIFIED` host stand-in).
const ANARCHY_DAMAGE_PER_STACK: f32 = 0.0175;

/// Krieg Buzz Axe Rampage melee damage multiplier (`5.0x`; `UNVERIFIED` host stand-in).
const BUZZ_AXE_MELEE_MULT: f32 = 5.0;
/// Krieg Buzz Axe Rampage movement speed multiplier (`UNVERIFIED` host stand-in).
const BUZZ_AXE_MOVE_SPEED_MULT: f32 = 1.33;
/// Krieg Buzz Axe Rampage incoming damage multiplier (`0.50` = 50% damage reduction; `UNVERIFIED`).
const BUZZ_AXE_DAMAGE_TAKEN_MULT: f32 = 0.50;

/// Host safety guardrails for Action Skill level scaling & tick loops (`UNVERIFIED`).
const MAX_ACTION_SKILL_DAMAGE: f32 = 1_000_000.0;
const MAX_TICK_DT_SEC: f32 = 600.0;
const MAX_SUB_TICKS_PER_STEP: usize = 32;
const MAX_PLAYER_LEVEL: u8 = 80;
const LEVEL_SCALING_BASE: f64 = 1.13;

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
    /// Effective rank (`invested + class_mod_bonus`) of Cloud Kill (`0` if untrained; `UNVERIFIED`).
    pub cloud_kill_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Chain Reaction (`0` if untrained; `UNVERIFIED`).
    pub chain_reaction_rank: u8,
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
                if has_keyword(&id_lower, &name_lower, "cloudkill")
                    || has_keyword(&id_lower, &name_lower, "cloud kill")
                    || has_keyword(&id_lower, &name_lower, "cloud_kill")
                {
                    out.cloud_kill_rank = out.cloud_kill_rank.saturating_add(effective_rank_u8);
                }
                if has_keyword(&id_lower, &name_lower, "chainreaction")
                    || has_keyword(&id_lower, &name_lower, "chain reaction")
                    || has_keyword(&id_lower, &name_lower, "chain_reaction")
                {
                    out.chain_reaction_rank = out.chain_reaction_rank.saturating_add(effective_rank_u8);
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

    /// Converge pull radius in Unreal units (`0.0` when `converge_rank == 0`, else bounded finite
    /// radius `650.0` uu; **UNVERIFIED** host stand-in).
    pub fn converge_pull_radius_uu(&self) -> f32 {
        if self.converge_rank == 0 {
            0.0
        } else {
            CONVERGE_PULL_RADIUS_UU
        }
    }

    /// Level-scaled corrosive damage-per-second for Maya's Cloud Kill acid cloud (`0.0` when
    /// `cloud_kill_rank == 0`; **UNVERIFIED** host stand-in using `1.13^(level - 1)` scaling).
    pub fn cloud_kill_dps(&self, player_level: u8) -> f32 {
        if self.cloud_kill_rank == 0 {
            return 0.0;
        }
        let base_scaled = level_scaled_skill_damage(CLOUD_KILL_BASE_DPS, player_level);
        let rank_mult = 1.0 + 0.25 * f32::from(self.cloud_kill_rank.saturating_sub(1));
        let dps = base_scaled * rank_mult;
        if dps.is_finite() {
            dps.clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
        } else {
            0.0
        }
    }

    /// Probability (`0.0..=0.80`) that a bullet ricochets via Chain Reaction while Phaselock is
    /// active (`0.0` when `!phaselock_active` or `chain_reaction_rank == 0`; **UNVERIFIED** host stand-in).
    pub fn chain_reaction_ricochet_chance(&self, phaselock_active: bool) -> f32 {
        if !phaselock_active || self.chain_reaction_rank == 0 {
            return 0.0;
        }
        (f32::from(self.chain_reaction_rank) * CHAIN_REACTION_CHANCE_PER_RANK)
            .clamp(0.0, CHAIN_REACTION_MAX_CHANCE)
    }

    /// Bounded finite burst health restored by Sweet Release when a Phaselocked enemy dies
    /// (**UNVERIFIED** host stand-in; clamped to `0.0..=max_health.min(MAX_BASE_HEALTH)`).
    pub fn sweet_release_heal_amount(&self, max_health: f32) -> f32 {
        if !max_health.is_finite() || max_health <= 0.0 {
            return 0.0;
        }
        let clamped_max = max_health.clamp(0.0, MAX_BASE_HEALTH);
        let pct = sanitize_f32(self.phaselock_kill_heal_pct, 0.0).clamp(0.0, 2.0);
        let heal = clamped_max * pct;
        if heal.is_finite() {
            heal.clamp(0.0, clamped_max)
        } else {
            0.0
        }
    }

    /// Active movement speed bonus from Maya's Fleet skill.
    ///
    /// Matches the live-game verified `Borderlands2.exe` Fleet rule (`bl-sdk`, Maya Level 8,
    /// `Fleet g5`: `GroundSpeed` scales `1.50x` ONLY when shield is depleted at `<= 0.0`, and stays
    /// `1.0x` whenever shield is positive). Non-finite shield readings safely return `0.0`.
    pub fn active_fleet_move_bonus(&self, shield_current: f32) -> f32 {
        if shield_current.is_finite() && shield_current <= 0.0 {
            sanitize_f32(self.move_speed_bonus, 0.0).clamp(-0.5, 2.0)
        } else {
            0.0
        }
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

// ---------------------------------------------------------------------------------------------------------------
// All-6 Vault Hunter Action Skill Runtime State Machine (lane PHASE-C1; UNVERIFIED host stand-ins)
// ---------------------------------------------------------------------------------------------------------------

/// Lifecycle phase of a Vault Hunter's Action Skill (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActionSkillPhase {
    #[default]
    Ready,
    Active,
    Cooldown,
}

/// Deterministic per-tick combat and world output emitted by [`ActionSkillRuntime`] so
/// `play/combat.rs` can apply class action-skill effects cleanly (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum ActionSkillEffectEvent {
    PhaselockHold {
        target_id: Option<u32>,
        converge_pull_radius_uu: f32,
        ruin_slag_corrode_shock: bool,
        helios_burst_damage: f32,
    },
    TurretFire {
        origin: [f32; 3],
        target_pos: [f32; 3],
        damage: f32,
    },
    CompanionAttack {
        companion_pos: [f32; 3],
        target_id: u32,
        damage: f32,
        is_melee: bool,
    },
    StealthDecoyPulse {
        decoy_pos: [f32; 3],
        remaining_sec: f32,
    },
    StealthDecoyShockBlast {
        decoy_pos: [f32; 3],
        radius_uu: f32,
        shock_damage: f32,
    },
    CloudKillTick {
        origin: [f32; 3],
        radius_uu: f32,
        corrosive_damage: f32,
    },
    HealPlayer {
        amount: f32,
    },
    AmmoRegen {
        fraction: f32,
    },
    DamageReduction {
        multiplier: f32,
    },
    ActionSkillStarted {
        class: VaultHunterClass,
        archetype: ActionSkillArchetype,
    },
    ActionSkillEnded {
        class: VaultHunterClass,
        archetype: ActionSkillArchetype,
        refunded_cooldown_frac: f32,
    },
}

/// Deployed world-space actor state for Axton's Sabre Turret, Zer0's Holographic Decoy, and
/// Gaige's Deathtrap companion (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct DeployedActorState {
    pub position: [f32; 3],
    pub yaw_rad: f32,
    pub active: bool,
    pub fire_cooldown_sec: f32,
    pub health: f32,
    pub max_health: f32,
    pub target_id: Option<u32>,
}

/// Active Maya Cloud Kill corrosive zone triggered on gun hit (`UNVERIFIED` host stand-in;
/// `7.0 s` re-trigger cooldown).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveCloudKillZone {
    pub origin: [f32; 3],
    pub remaining_sec: f32,
    pub tick_accum_sec: f32,
    pub dps: f32,
    pub radius_uu: f32,
}

/// Deterministic runtime state machine driving ALL 6 Borderlands 2 Vault Hunter Action Skills from
/// [`VaultHunterCombatProfile`] (`UNVERIFIED` host stand-ins; lane PHASE-C1).
///
/// AI-assisted (Antigravity / Gemini 4 Neon).
///
/// Supports:
/// - **Siren (`Phaselock`)**: enemy lock, `PhaselockHold` with Converge/Helios/Ruin flags, Elated
///   regen ticks, partial whiff cooldown refund (`3.0 s`), `on_target_killed()` Sweet Release heal,
///   Wreck weapon buffs, Fleet shield-depleted move bonus, and `ActiveCloudKillZone` gun-hit trigger.
/// - **Commando (`DeployTurret` — Sabre Turret)**: deploys turret `150.0` uu ahead of player,
///   acquires nearest enemy within `2200.0` uu, fires `6.0` shots/sec `TurretFire` bursts, and
///   supports early `recall_turret()` refunding remaining active duration fraction to cooldown.
/// - **Gunzerker (`DualWield` — Gunzerking)**: activates dual-wield stance (`is_dual_wielding()`),
///   boosts fire rate / gun damage / reload speed, grants `50%` damage reduction, and emits
///   continuous `HealPlayer` and `AmmoRegen` ticks while active.
/// - **Assassin (`StealthDecoy` — Decepti0n)**: spawns holographic decoy at cast position
///   (`is_cloaked()`), grants move speed boost and rising ambush damage (`1.0 -> 3.0x` gun /
///   `1.0 -> 6.5x` melee as timer counts down), breaks cloak on `on_player_attack()`
///   (`break_cloak_bonus()`) and emits decoy shock blast.
/// - **Mechromancer (`SummonCompanion` — Deathtrap)**: summons hovering companion that orbits
///   the player or chases nearest enemy within `2500.0` uu, emits melee/beam `CompanionAttack`
///   cadence, and tracks Anarchy stack hook (`anarchy_stacks`, `on_reload_or_kill()`).
/// - **Psycho (`MeleeRampage` — Buzz Axe Rampage)**: refills health on activation, enters melee
///   rampage (`is_melee_rampage()`), grants `5.0x` melee multiplier + move speed boost + `50%`
///   damage reduction, and refills health on `on_melee_kill()`.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionSkillRuntime {
    profile: VaultHunterCombatProfile,
    phase: ActionSkillPhase,
    active_remaining_sec: f32,
    active_duration_sec: f32,
    cooldown_remaining_sec: f32,
    cooldown_duration_sec: f32,
    player_level: u8,
    player_max_health: f32,
    shield_current: f32,
    deployed_actor: Option<DeployedActorState>,
    phaselock_target_id: Option<u32>,
    phaselock_initial_burst_emitted: bool,
    cloak_broken: bool,
    orbit_angle_rad: f32,
    /// Gaige Anarchy stack count (`0..=400`, incremented on empty-clip reload or kill and cleared
    /// on premature reload via [`Self::on_reload_or_kill`]; `UNVERIFIED` host stand-in).
    pub anarchy_stacks: u16,
    cloud_kill_zone: Option<ActiveCloudKillZone>,
    cloud_kill_cooldown_sec: f32,
    cached_maya_mods: LiveMayaSkillModifiers,
}

impl Default for ActionSkillRuntime {
    fn default() -> Self {
        Self::for_class(VaultHunterClass::Siren)
    }
}

impl ActionSkillRuntime {
    /// Creates a new `Ready` runtime for the given [`VaultHunterCombatProfile`] (`UNVERIFIED`).
    pub fn new(profile: VaultHunterCombatProfile) -> Self {
        let clean = sanitize_profile(profile);
        Self {
            profile: clean,
            phase: ActionSkillPhase::Ready,
            active_remaining_sec: 0.0,
            active_duration_sec: clean.base_action_duration_sec,
            cooldown_remaining_sec: 0.0,
            cooldown_duration_sec: clean.base_action_cooldown_sec,
            player_level: 1,
            player_max_health: clean.base_max_health_lv1,
            shield_current: 1.0,
            deployed_actor: None,
            phaselock_target_id: None,
            phaselock_initial_burst_emitted: false,
            cloak_broken: false,
            orbit_angle_rad: 0.0,
            anarchy_stacks: 0,
            cloud_kill_zone: None,
            cloud_kill_cooldown_sec: 0.0,
            cached_maya_mods: LiveMayaSkillModifiers::default(),
        }
    }

    /// Creates a new `Ready` runtime for the default baseline profile of `class` (`UNVERIFIED`).
    pub fn for_class(class: VaultHunterClass) -> Self {
        Self::new(VaultHunterCombatProfile::for_class(class))
    }

    /// Returns the active [`VaultHunterCombatProfile`].
    pub fn profile(&self) -> VaultHunterCombatProfile {
        self.profile
    }

    /// Returns the active [`VaultHunterClass`].
    pub fn class(&self) -> VaultHunterClass {
        self.profile.class
    }

    /// Returns the active [`ActionSkillArchetype`].
    pub fn archetype(&self) -> ActionSkillArchetype {
        self.profile.archetype
    }

    /// Updates the runtime's [`VaultHunterCombatProfile`]; switching to a different class resets
    /// active/deployed skill state cleanly back to [`ActionSkillPhase::Ready`].
    pub fn set_profile(&mut self, profile: VaultHunterCombatProfile) {
        let clean = sanitize_profile(profile);
        let class_changed = clean.class != self.profile.class;
        self.profile = clean;
        if class_changed {
            self.phase = ActionSkillPhase::Ready;
            self.active_remaining_sec = 0.0;
            self.active_duration_sec = clean.base_action_duration_sec;
            self.cooldown_remaining_sec = 0.0;
            self.cooldown_duration_sec = clean.base_action_cooldown_sec;
            self.deployed_actor = None;
            self.phaselock_target_id = None;
            self.phaselock_initial_burst_emitted = false;
            self.cloak_broken = false;
            self.anarchy_stacks = 0;
            self.cloud_kill_zone = None;
            self.cloud_kill_cooldown_sec = 0.0;
        }
    }

    /// Sets the player level (`1..=80`) used for level-scaled Action Skill damage (`UNVERIFIED`).
    pub fn set_player_level(&mut self, level: u8) {
        self.player_level = level.clamp(1, MAX_PLAYER_LEVEL);
    }

    /// Sets the player's current maximum health used for percentage-based skill heals (`UNVERIFIED`).
    pub fn set_player_max_health(&mut self, max_health: f32) {
        self.player_max_health = sanitize_positive_clamped(
            max_health,
            self.profile.base_max_health_lv1,
            MIN_BASE_HEALTH,
            MAX_BASE_HEALTH,
        );
    }

    /// Updates the player's current shield amount used for Maya's Fleet depletion check
    /// (live-game verified: Fleet triggers ONLY when `shield_current <= 0.0`; NaN defaults to `1.0`).
    pub fn set_shield_current(&mut self, shield_current: f32) {
        self.shield_current = if shield_current.is_finite() {
            shield_current.max(0.0)
        } else {
            1.0
        };
    }

    /// Caches the latest [`LiveMayaSkillModifiers`] snapshot for weapon/movement multiplier queries.
    pub fn set_maya_modifiers(&mut self, mut mods: LiveMayaSkillModifiers) {
        mods.sanitize_fields();
        self.cached_maya_mods = mods;
    }

    /// Current lifecycle phase of the Action Skill.
    pub fn phase(&self) -> ActionSkillPhase {
        self.phase
    }

    /// Remaining cooldown seconds (`0.0` unless [`ActionSkillPhase::Cooldown`]).
    pub fn cooldown_remaining_sec(&self) -> f32 {
        if self.phase == ActionSkillPhase::Cooldown {
            sanitize_f32(self.cooldown_remaining_sec, 0.0).max(0.0)
        } else {
            0.0
        }
    }

    /// Remaining active seconds (`0.0` unless [`ActionSkillPhase::Active`]).
    pub fn active_remaining_sec(&self) -> f32 {
        if self.phase == ActionSkillPhase::Active {
            sanitize_f32(self.active_remaining_sec, 0.0).max(0.0)
        } else {
            0.0
        }
    }

    /// Cooldown progress fraction: `0.0` when ready (or active), `1.0` at full cooldown.
    pub fn cooldown_fraction(&self) -> f32 {
        if self.phase != ActionSkillPhase::Cooldown || self.cooldown_duration_sec <= 0.0 {
            return 0.0;
        }
        let frac = self.cooldown_remaining_sec / self.cooldown_duration_sec;
        sanitize_f32(frac, 0.0).clamp(0.0, 1.0)
    }

    /// Active duration remaining fraction: `1.0` just started, `0.0` ended or inactive.
    pub fn active_fraction(&self) -> f32 {
        if self.phase != ActionSkillPhase::Active || self.active_duration_sec <= 0.0 {
            return 0.0;
        }
        let frac = self.active_remaining_sec / self.active_duration_sec;
        sanitize_f32(frac, 0.0).clamp(0.0, 1.0)
    }

    /// Returns the currently deployed world actor (Sabre Turret, Holographic Decoy, or Deathtrap),
    /// if active.
    pub fn deployed_actor(&self) -> Option<&DeployedActorState> {
        self.deployed_actor.as_ref().filter(|actor| actor.active)
    }

    /// Returns the currently Phaselocked enemy ID, if Siren's Phaselock is active.
    pub fn phaselock_target_id(&self) -> Option<u32> {
        if self.phase == ActionSkillPhase::Active
            && self.profile.archetype == ActionSkillArchetype::Phaselock
        {
            self.phaselock_target_id
        } else {
            None
        }
    }

    /// Returns the active Cloud Kill zone, if any.
    pub fn active_cloud_kill_zone(&self) -> Option<&ActiveCloudKillZone> {
        self.cloud_kill_zone.as_ref()
    }

    /// Remaining cooldown seconds before Maya's Cloud Kill can re-trigger (`0.0` when ready).
    pub fn cloud_kill_cooldown_sec(&self) -> f32 {
        sanitize_f32(self.cloud_kill_cooldown_sec, 0.0).max(0.0)
    }

    /// True while Salvador's Gunzerking dual-wield stance is active (`UNVERIFIED`).
    pub fn is_dual_wielding(&self) -> bool {
        self.phase == ActionSkillPhase::Active
            && self.profile.archetype == ActionSkillArchetype::DualWield
    }

    /// True while Zer0's Decepti0n stealth cloak is active and unbroken (`UNVERIFIED`).
    pub fn is_cloaked(&self) -> bool {
        self.phase == ActionSkillPhase::Active
            && self.profile.archetype == ActionSkillArchetype::StealthDecoy
            && !self.cloak_broken
    }

    /// True while Krieg's Buzz Axe Rampage melee stance is active (`UNVERIFIED`).
    pub fn is_melee_rampage(&self) -> bool {
        self.phase == ActionSkillPhase::Active
            && self.profile.archetype == ActionSkillArchetype::MeleeRampage
    }

    /// Returns the current Decepti0n ambush `(gun_damage_mult, melee_damage_mult)` earned as the
    /// stealth timer counts down (`1.0 -> 3.0x` gun / `1.0 -> 6.5x` melee; `(1.0, 1.0)` when not
    /// cloaked; `UNVERIFIED` host stand-in).
    pub fn break_cloak_bonus(&self) -> (f32, f32) {
        if !self.is_cloaked() {
            return (1.0, 1.0);
        }
        let elapsed_frac = (1.0 - self.active_fraction()).clamp(0.0, 1.0);
        let gun_mult = 1.0 + elapsed_frac * (DECEPTION_MAX_GUN_MULT - 1.0);
        let melee_mult = 1.0 + elapsed_frac * (DECEPTION_MAX_MELEE_MULT - 1.0);
        (
            gun_mult.clamp(1.0, DECEPTION_MAX_GUN_MULT),
            melee_mult.clamp(1.0, DECEPTION_MAX_MELEE_MULT),
        )
    }

    /// Combines class baseline weapon scales, Maya's live skill modifiers (including Phaselock-gated
    /// Wreck), active Action Skill buffs (Gunzerking, Decepti0n), and Gaige Anarchy stacks into
    /// sanitized [`WeaponSkillModifiers`] (`UNVERIFIED` host stand-in).
    pub fn live_weapon_multipliers(&self) -> WeaponSkillModifiers {
        let mut out = if self.profile.class == VaultHunterClass::Siren {
            let phaselock_active = self.phase == ActionSkillPhase::Active
                && self.profile.archetype == ActionSkillArchetype::Phaselock;
            self.cached_maya_mods.to_weapon_modifiers(phaselock_active)
        } else {
            WeaponSkillModifiers {
                gun_damage_mult: sanitize_scale(self.profile.weapon_damage_scale),
                elemental_chance_mult: sanitize_scale(self.profile.elemental_chance_scale),
                ..WeaponSkillModifiers::default()
            }
        };

        if self.is_dual_wielding() {
            out.gun_damage_mult *= GUNZERKING_GUN_DAMAGE_MULT;
            out.fire_rate_mult *= GUNZERKING_FIRE_RATE_MULT;
            out.reload_speed_mult *= GUNZERKING_RELOAD_SPEED_MULT;
        }

        if self.is_cloaked() {
            let (gun_mult, _) = self.break_cloak_bonus();
            out.gun_damage_mult *= gun_mult;
        }

        if self.profile.class == VaultHunterClass::Mechromancer && self.anarchy_stacks > 0 {
            let anarchy_mult = 1.0 + f32::from(self.anarchy_stacks.min(MAX_ANARCHY_STACKS)) * ANARCHY_DAMAGE_PER_STACK;
            out.gun_damage_mult *= anarchy_mult;
        }

        out.sanitized()
    }

    /// Current live melee damage multiplier combining profile baseline with Decepti0n ambush
    /// (`1.0 -> 6.5x`) and Buzz Axe Rampage (`5.0x`) (`UNVERIFIED` host stand-in).
    pub fn live_melee_multiplier(&self) -> f32 {
        let mut mult = sanitize_scale(self.profile.melee_damage_scale);
        if self.is_cloaked() {
            let (_, melee_mult) = self.break_cloak_bonus();
            mult *= melee_mult;
        }
        if self.is_melee_rampage() {
            mult *= BUZZ_AXE_MELEE_MULT;
        }
        sanitize_f32(mult, 1.0).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Current live movement speed multiplier combining profile baseline, Decepti0n cloak boost,
    /// Buzz Axe Rampage boost (`UNVERIFIED`), and Maya's shield-depleted Fleet rule (live-game verified).
    pub fn live_move_speed_multiplier(&self) -> f32 {
        let mut mult = sanitize_scale(self.profile.move_speed_scale);
        if self.profile.class == VaultHunterClass::Siren {
            let fleet_bonus = self.cached_maya_mods.active_fleet_move_bonus(self.shield_current);
            mult *= 1.0 + fleet_bonus;
        }
        if self.is_cloaked() {
            mult *= DECEPTION_MOVE_SPEED_MULT;
        }
        if self.is_melee_rampage() {
            mult *= BUZZ_AXE_MOVE_SPEED_MULT;
        }
        sanitize_f32(mult, 1.0).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Activates the Vault Hunter's Action Skill if [`ActionSkillPhase::Ready`], returning initial
    /// combat/world [`ActionSkillEffectEvent`]s (`UNVERIFIED` host stand-in).
    pub fn activate(
        &mut self,
        player_pos: [f32; 3],
        player_forward: [f32; 3],
        enemies: &[(u32, [f32; 3], bool)],
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> Vec<ActionSkillEffectEvent> {
        if self.phase != ActionSkillPhase::Ready {
            return Vec::new();
        }
        if let Some(m) = maya_mods {
            self.set_maya_modifiers(*m);
        }

        let pos = sanitize_pos(player_pos);
        let (fwd, yaw_rad) = horizontal_forward_and_yaw(player_forward);
        let class = self.profile.class;
        let archetype = self.profile.archetype;

        let (duration, cooldown) = if archetype == ActionSkillArchetype::Phaselock {
            let mods = self.cached_maya_mods;
            (
                mods.phaselock_duration(self.profile.base_action_duration_sec),
                mods.phaselock_cooldown(self.profile.base_action_cooldown_sec),
            )
        } else {
            let baseline = VaultHunterCombatProfile::for_class(class);
            (
                sanitize_positive_clamped(
                    self.profile.base_action_duration_sec,
                    baseline.base_action_duration_sec,
                    MIN_ACTION_DURATION_SEC,
                    MAX_ACTION_DURATION_SEC,
                ),
                sanitize_positive_clamped(
                    self.profile.base_action_cooldown_sec,
                    baseline.base_action_cooldown_sec,
                    MIN_ACTION_COOLDOWN_SEC,
                    MAX_ACTION_COOLDOWN_SEC,
                ),
            )
        };

        let mut events = Vec::new();

        match archetype {
            ActionSkillArchetype::Phaselock => {
                if let Some((target_id, _, _)) =
                    find_nearest_alive_enemy(pos, crate::loadout::PHASELOCK_RANGE_UU, enemies)
                {
                    self.phase = ActionSkillPhase::Active;
                    self.active_duration_sec = duration;
                    self.active_remaining_sec = duration;
                    self.cooldown_duration_sec = cooldown;
                    self.cooldown_remaining_sec = 0.0;
                    self.phaselock_target_id = Some(target_id);
                    self.phaselock_initial_burst_emitted = true;

                    events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
                    let mods = self.cached_maya_mods;
                    let helios_burst = if mods.helios_rank > 0 {
                        (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, self.player_level)
                            * f32::from(mods.helios_rank))
                        .clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
                    } else {
                        0.0
                    };
                    events.push(ActionSkillEffectEvent::PhaselockHold {
                        target_id: Some(target_id),
                        converge_pull_radius_uu: mods.converge_pull_radius_uu(),
                        ruin_slag_corrode_shock: mods.ruin_rank > 0,
                        helios_burst_damage: helios_burst,
                    });
                } else {
                    // Whiff: no alive target in range -> short partial cooldown refund (UNVERIFIED).
                    let whiff_cd = PHASELOCK_WHIFF_COOLDOWN_SEC.min(cooldown);
                    let refunded_frac = ((cooldown - whiff_cd) / cooldown).clamp(0.0, 1.0);
                    self.phase = ActionSkillPhase::Cooldown;
                    self.active_duration_sec = duration;
                    self.active_remaining_sec = 0.0;
                    self.cooldown_duration_sec = cooldown;
                    self.cooldown_remaining_sec = whiff_cd;
                    self.phaselock_target_id = None;
                    self.phaselock_initial_burst_emitted = false;

                    events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
                    events.push(ActionSkillEffectEvent::ActionSkillEnded {
                        class,
                        archetype,
                        refunded_cooldown_frac: refunded_frac,
                    });
                }
            }
            ActionSkillArchetype::DeployTurret => {
                let turret_pos = [
                    pos[0] + fwd[0] * TURRET_DEPLOY_DISTANCE_UU,
                    pos[1] + fwd[1] * TURRET_DEPLOY_DISTANCE_UU,
                    pos[2],
                ];
                let turret_hp = level_scaled_skill_damage(TURRET_BASE_HEALTH, self.player_level);
                self.phase = ActionSkillPhase::Active;
                self.active_duration_sec = duration;
                self.active_remaining_sec = duration;
                self.cooldown_duration_sec = cooldown;
                self.cooldown_remaining_sec = 0.0;
                self.deployed_actor = Some(DeployedActorState {
                    position: turret_pos,
                    yaw_rad,
                    active: true,
                    fire_cooldown_sec: 0.0,
                    health: turret_hp,
                    max_health: turret_hp,
                    target_id: None,
                });
                events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
            }
            ActionSkillArchetype::DualWield => {
                self.phase = ActionSkillPhase::Active;
                self.active_duration_sec = duration;
                self.active_remaining_sec = duration;
                self.cooldown_duration_sec = cooldown;
                self.cooldown_remaining_sec = 0.0;
                events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
                events.push(ActionSkillEffectEvent::DamageReduction {
                    multiplier: GUNZERKING_DAMAGE_TAKEN_MULT,
                });
                let heal = (self.player_max_health * GUNZERKING_ACTIVATION_HEAL_FRAC)
                    .clamp(0.0, MAX_BASE_HEALTH);
                if heal > 0.0 {
                    events.push(ActionSkillEffectEvent::HealPlayer { amount: heal });
                }
            }
            ActionSkillArchetype::StealthDecoy => {
                let decoy_hp = level_scaled_skill_damage(DECOY_BASE_HEALTH, self.player_level);
                self.phase = ActionSkillPhase::Active;
                self.active_duration_sec = duration;
                self.active_remaining_sec = duration;
                self.cooldown_duration_sec = cooldown;
                self.cooldown_remaining_sec = 0.0;
                self.cloak_broken = false;
                self.deployed_actor = Some(DeployedActorState {
                    position: pos,
                    yaw_rad,
                    active: true,
                    fire_cooldown_sec: 0.0,
                    health: decoy_hp,
                    max_health: decoy_hp,
                    target_id: None,
                });
                events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
                events.push(ActionSkillEffectEvent::StealthDecoyPulse {
                    decoy_pos: pos,
                    remaining_sec: duration,
                });
            }
            ActionSkillArchetype::SummonCompanion => {
                let comp_pos = [
                    pos[0] + fwd[0] * DEATHTRAP_HOVER_OFFSET_XY_UU,
                    pos[1] + fwd[1] * DEATHTRAP_HOVER_OFFSET_XY_UU,
                    pos[2] + DEATHTRAP_HOVER_OFFSET_Z_UU,
                ];
                let comp_hp = level_scaled_skill_damage(DEATHTRAP_BASE_HEALTH, self.player_level);
                self.phase = ActionSkillPhase::Active;
                self.active_duration_sec = duration;
                self.active_remaining_sec = duration;
                self.cooldown_duration_sec = cooldown;
                self.cooldown_remaining_sec = 0.0;
                self.orbit_angle_rad = yaw_rad;
                self.deployed_actor = Some(DeployedActorState {
                    position: comp_pos,
                    yaw_rad,
                    active: true,
                    fire_cooldown_sec: 0.0,
                    health: comp_hp,
                    max_health: comp_hp,
                    target_id: None,
                });
                events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
            }
            ActionSkillArchetype::MeleeRampage => {
                self.phase = ActionSkillPhase::Active;
                self.active_duration_sec = duration;
                self.active_remaining_sec = duration;
                self.cooldown_duration_sec = cooldown;
                self.cooldown_remaining_sec = 0.0;
                events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
                events.push(ActionSkillEffectEvent::HealPlayer {
                    amount: self.player_max_health,
                });
                events.push(ActionSkillEffectEvent::DamageReduction {
                    multiplier: BUZZ_AXE_DAMAGE_TAKEN_MULT,
                });
            }
        }

        events
    }

    /// Triggers Maya's Cloud Kill corrosive acid zone on a gun hit when `mods.cloud_kill_rank > 0`
    /// and the `7.0 s` Cloud Kill cooldown is ready (`UNVERIFIED` host stand-in).
    pub fn trigger_cloud_kill(
        &mut self,
        impact_pos: [f32; 3],
        mods: &LiveMayaSkillModifiers,
        player_level: u8,
    ) -> bool {
        if mods.cloud_kill_rank == 0 || self.cloud_kill_cooldown_sec > 0.0 || !is_finite_pos(impact_pos) {
            return false;
        }
        let dps = mods.cloud_kill_dps(player_level);
        if !dps.is_finite() || dps <= 0.0 {
            return false;
        }
        self.cloud_kill_zone = Some(ActiveCloudKillZone {
            origin: impact_pos,
            remaining_sec: CLOUD_KILL_DURATION_SEC,
            tick_accum_sec: 0.0,
            dps,
            radius_uu: CLOUD_KILL_RADIUS_UU,
        });
        self.cloud_kill_cooldown_sec = CLOUD_KILL_COOLDOWN_SEC;
        true
    }

    /// Called when Maya's Phaselocked target is killed: triggers Sweet Release burst healing (if
    /// invested) and transitions Phaselock into cooldown (`UNVERIFIED` host stand-in).
    pub fn on_target_killed(
        &mut self,
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> Vec<ActionSkillEffectEvent> {
        if let Some(m) = maya_mods {
            self.set_maya_modifiers(*m);
        }
        if self.phase != ActionSkillPhase::Active
            || self.profile.archetype != ActionSkillArchetype::Phaselock
        {
            return Vec::new();
        }
        let mut events = Vec::new();
        let heal = self
            .cached_maya_mods
            .sweet_release_heal_amount(self.player_max_health);
        if heal > 0.0 {
            events.push(ActionSkillEffectEvent::HealPlayer { amount: heal });
        }
        self.enter_cooldown(0.0, &mut events);
        events
    }

    /// Early recall for Axton's Sabre Turret (`DeployTurret`): despawns the turret and refunds the
    /// remaining active duration fraction (clamped to `<= 0.95`) to the cooldown (`UNVERIFIED`).
    pub fn recall_turret(&mut self) -> Vec<ActionSkillEffectEvent> {
        if self.phase != ActionSkillPhase::Active
            || self.profile.archetype != ActionSkillArchetype::DeployTurret
        {
            return Vec::new();
        }
        let refunded_frac = self.active_fraction().clamp(0.0, TURRET_MAX_RECALL_REFUND_FRAC);
        let mut events = Vec::new();
        self.enter_cooldown(refunded_frac, &mut events);
        events
    }

    /// Called when Zer0 fires a weapon or performs a melee strike during Decepti0n: breaks cloak,
    /// triggers the holographic decoy's shock blast, and enters cooldown (`UNVERIFIED`).
    ///
    /// Call [`Self::break_cloak_bonus`] immediately before calling this method to read the ambush
    /// `(gun_mult, melee_mult)` earned for the breaking attack.
    pub fn on_player_attack(&mut self) -> Vec<ActionSkillEffectEvent> {
        if !self.is_cloaked() {
            return Vec::new();
        }
        self.cloak_broken = true;
        let decoy_pos = self
            .deployed_actor
            .as_ref()
            .map(|a| a.position)
            .unwrap_or([0.0; 3]);
        let shock_damage = level_scaled_skill_damage(DECOY_BLAST_BASE_DAMAGE, self.player_level);
        let mut events = vec![ActionSkillEffectEvent::StealthDecoyShockBlast {
            decoy_pos,
            radius_uu: DECOY_BLAST_RADIUS_UU,
            shock_damage,
        }];
        self.enter_cooldown(0.0, &mut events);
        events
    }

    /// Gaige Anarchy stack hook: increments `anarchy_stacks` (capped at `400`) on an empty-clip
    /// reload or kill (`premature_reload == false`), or clears stacks on a premature reload
    /// (`premature_reload == true`) (`UNVERIFIED` host stand-in).
    pub fn on_reload_or_kill(&mut self, premature_reload: bool) -> u16 {
        if self.profile.class != VaultHunterClass::Mechromancer {
            return self.anarchy_stacks;
        }
        if premature_reload {
            self.anarchy_stacks = 0;
        } else {
            self.anarchy_stacks = self.anarchy_stacks.saturating_add(1).min(MAX_ANARCHY_STACKS);
        }
        self.anarchy_stacks
    }

    /// Krieg Buzz Axe Rampage kill hook: refills the player's health upon scoring a melee kill
    /// while Buzz Axe Rampage is active (`UNVERIFIED` host stand-in).
    pub fn on_melee_kill(&mut self) -> Vec<ActionSkillEffectEvent> {
        if !self.is_melee_rampage() {
            return Vec::new();
        }
        vec![ActionSkillEffectEvent::HealPlayer {
            amount: self.player_max_health,
        }]
    }

    /// Advances the Action Skill runtime by `dt_sec`, stepping active class mechanics, deployed
    /// actors, Cloud Kill corrosive ticks, and cooldown recovery (`UNVERIFIED` host stand-in).
    ///
    /// Hardened against `NaN`, infinite, zero, and negative `dt_sec` as well as non-finite
    /// positions.
    pub fn tick(
        &mut self,
        dt_sec: f32,
        player_pos: [f32; 3],
        enemies: &[(u32, [f32; 3], bool)],
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> Vec<ActionSkillEffectEvent> {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return Vec::new();
        }
        let dt = dt_sec.clamp(0.0, MAX_TICK_DT_SEC);
        let pos = sanitize_pos(player_pos);
        if let Some(m) = maya_mods {
            self.set_maya_modifiers(*m);
        }

        let mut events = Vec::new();

        // 1. Step Maya's Cloud Kill cooldown and active corrosive zone in any phase.
        self.cloud_kill_cooldown_sec = (self.cloud_kill_cooldown_sec - dt).max(0.0);
        if let Some(zone) = self.cloud_kill_zone.as_mut() {
            let zone_dt = dt.min(zone.remaining_sec.max(0.0));
            zone.remaining_sec = (zone.remaining_sec - dt).max(0.0);
            zone.tick_accum_sec += zone_dt;
            let mut sub_ticks = 0usize;
            while zone.tick_accum_sec >= CLOUD_KILL_TICK_INTERVAL_SEC
                && sub_ticks < MAX_SUB_TICKS_PER_STEP
            {
                zone.tick_accum_sec -= CLOUD_KILL_TICK_INTERVAL_SEC;
                sub_ticks += 1;
                let dmg = (zone.dps * CLOUD_KILL_TICK_INTERVAL_SEC)
                    .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
                if dmg > 0.0 {
                    events.push(ActionSkillEffectEvent::CloudKillTick {
                        origin: zone.origin,
                        radius_uu: zone.radius_uu,
                        corrosive_damage: dmg,
                    });
                }
            }
            if zone.remaining_sec <= 0.0 {
                self.cloud_kill_zone = None;
            }
        }

        // 2. Step main Action Skill lifecycle phase.
        match self.phase {
            ActionSkillPhase::Ready => {}
            ActionSkillPhase::Cooldown => {
                self.cooldown_remaining_sec = (self.cooldown_remaining_sec - dt).max(0.0);
                if self.cooldown_remaining_sec <= 0.0 {
                    self.cooldown_remaining_sec = 0.0;
                    self.phase = ActionSkillPhase::Ready;
                }
            }
            ActionSkillPhase::Active => {
                let active_dt = dt.min(self.active_remaining_sec.max(0.0));
                self.active_remaining_sec = (self.active_remaining_sec - dt).max(0.0);

                match self.profile.archetype {
                    ActionSkillArchetype::Phaselock => {
                        let mods = self.cached_maya_mods;
                        let helios_burst = if !self.phaselock_initial_burst_emitted && mods.helios_rank > 0 {
                            self.phaselock_initial_burst_emitted = true;
                            (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, self.player_level)
                                * f32::from(mods.helios_rank))
                            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
                        } else {
                            0.0
                        };
                        events.push(ActionSkillEffectEvent::PhaselockHold {
                            target_id: self.phaselock_target_id,
                            converge_pull_radius_uu: mods.converge_pull_radius_uu(),
                            ruin_slag_corrode_shock: mods.ruin_rank > 0,
                            helios_burst_damage: helios_burst,
                        });
                        if mods.phaselock_health_regen_pct > 0.0 && active_dt > 0.0 {
                            let heal = (self.player_max_health
                                * mods.phaselock_health_regen_pct
                                * active_dt)
                                .clamp(0.0, MAX_BASE_HEALTH);
                            if heal > 0.0 {
                                events.push(ActionSkillEffectEvent::HealPlayer { amount: heal });
                            }
                        }
                    }
                    ActionSkillArchetype::DeployTurret => {
                        let shot_damage =
                            level_scaled_skill_damage(TURRET_BASE_SHOT_DAMAGE, self.player_level);
                        let fire_interval = 1.0 / TURRET_FIRE_RATE_HZ;
                        if let Some(turret) = self.deployed_actor.as_mut()
                            && turret.active
                        {
                            if let Some((tid, tpos, _)) =
                                find_nearest_alive_enemy(turret.position, TURRET_RANGE_UU, enemies)
                            {
                                turret.target_id = Some(tid);
                                let dx = f64::from(tpos[0] - turret.position[0]);
                                let dy = f64::from(tpos[1] - turret.position[1]);
                                if dx * dx + dy * dy > 1e-9 {
                                    turret.yaw_rad = atan2_f64(dy, dx) as f32;
                                }
                                turret.fire_cooldown_sec -= active_dt;
                                let mut shots = 0usize;
                                while turret.fire_cooldown_sec <= 0.0
                                    && shots < MAX_SUB_TICKS_PER_STEP
                                {
                                    turret.fire_cooldown_sec += fire_interval;
                                    shots += 1;
                                    events.push(ActionSkillEffectEvent::TurretFire {
                                        origin: turret.position,
                                        target_pos: tpos,
                                        damage: shot_damage,
                                    });
                                }
                            } else {
                                turret.target_id = None;
                                turret.fire_cooldown_sec = (turret.fire_cooldown_sec - active_dt).max(0.0);
                            }
                        }
                    }
                    ActionSkillArchetype::DualWield => {
                        events.push(ActionSkillEffectEvent::DamageReduction {
                            multiplier: GUNZERKING_DAMAGE_TAKEN_MULT,
                        });
                        if active_dt > 0.0 {
                            let heal = (self.player_max_health
                                * GUNZERKING_HEALTH_REGEN_PCT_PER_SEC
                                * active_dt)
                                .clamp(0.0, MAX_BASE_HEALTH);
                            if heal > 0.0 {
                                events.push(ActionSkillEffectEvent::HealPlayer { amount: heal });
                            }
                            let ammo_frac =
                                (GUNZERKING_AMMO_REGEN_FRAC_PER_SEC * active_dt).clamp(0.0, 1.0);
                            if ammo_frac > 0.0 {
                                events.push(ActionSkillEffectEvent::AmmoRegen {
                                    fraction: ammo_frac,
                                });
                            }
                        }
                    }
                    ActionSkillArchetype::StealthDecoy => {
                        if let Some(decoy) = self.deployed_actor.as_ref()
                            && decoy.active
                        {
                            events.push(ActionSkillEffectEvent::StealthDecoyPulse {
                                decoy_pos: decoy.position,
                                remaining_sec: self.active_remaining_sec,
                            });
                        }
                    }
                    ActionSkillArchetype::SummonCompanion => {
                        let melee_dmg =
                            level_scaled_skill_damage(DEATHTRAP_MELEE_BASE_DAMAGE, self.player_level);
                        let beam_dmg =
                            level_scaled_skill_damage(DEATHTRAP_BEAM_BASE_DAMAGE, self.player_level);
                        if let Some(comp) = self.deployed_actor.as_mut()
                            && comp.active
                        {
                            let target = find_nearest_alive_enemy(
                                comp.position,
                                DEATHTRAP_RANGE_UU,
                                enemies,
                            )
                            .or_else(|| find_nearest_alive_enemy(pos, DEATHTRAP_RANGE_UU, enemies));

                            if let Some((tid, tpos, _)) = target {
                                comp.target_id = Some(tid);
                                let dx = f64::from(tpos[0] - comp.position[0]);
                                let dy = f64::from(tpos[1] - comp.position[1]);
                                let dz = f64::from(tpos[2] - comp.position[2]);
                                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz) as f32;
                                if dx * dx + dy * dy > 1e-9 {
                                    comp.yaw_rad = atan2_f64(dy, dx) as f32;
                                }
                                if dist > DEATHTRAP_MELEE_RANGE_UU && dist.is_finite() && dist > 1e-4 {
                                    let step = (DEATHTRAP_SPEED_UU_PER_SEC * active_dt)
                                        .min(dist - DEATHTRAP_MELEE_RANGE_UU * 0.85)
                                        .max(0.0);
                                    let inv = step / dist;
                                    comp.position[0] += (tpos[0] - comp.position[0]) * inv;
                                    comp.position[1] += (tpos[1] - comp.position[1]) * inv;
                                    comp.position[2] += (tpos[2] - comp.position[2]) * inv;
                                }
                                let post_dist = distance_3d(comp.position, tpos);
                                comp.fire_cooldown_sec -= active_dt;
                                if comp.fire_cooldown_sec <= 0.0 {
                                    if post_dist <= DEATHTRAP_MELEE_RANGE_UU {
                                        comp.fire_cooldown_sec = DEATHTRAP_MELEE_COOLDOWN_SEC;
                                        events.push(ActionSkillEffectEvent::CompanionAttack {
                                            companion_pos: comp.position,
                                            target_id: tid,
                                            damage: melee_dmg,
                                            is_melee: true,
                                        });
                                    } else if post_dist <= DEATHTRAP_BEAM_RANGE_UU {
                                        comp.fire_cooldown_sec = DEATHTRAP_BEAM_COOLDOWN_SEC;
                                        events.push(ActionSkillEffectEvent::CompanionAttack {
                                            companion_pos: comp.position,
                                            target_id: tid,
                                            damage: beam_dmg,
                                            is_melee: false,
                                        });
                                    } else {
                                        comp.fire_cooldown_sec = 0.0;
                                    }
                                }
                            } else {
                                comp.target_id = None;
                                comp.fire_cooldown_sec = (comp.fire_cooldown_sec - active_dt).max(0.0);
                                self.orbit_angle_rad += active_dt * 1.25;
                                let desired = [
                                    pos[0]
                                        + DEATHTRAP_HOVER_OFFSET_XY_UU
                                            * (cos_f64(f64::from(self.orbit_angle_rad)) as f32),
                                    pos[1]
                                        + DEATHTRAP_HOVER_OFFSET_XY_UU
                                            * (sin_f64(f64::from(self.orbit_angle_rad)) as f32),
                                    pos[2] + DEATHTRAP_HOVER_OFFSET_Z_UU,
                                ];
                                let dist = distance_3d(comp.position, desired);
                                if dist > 1e-4 && dist.is_finite() {
                                    let step = (DEATHTRAP_SPEED_UU_PER_SEC * active_dt).min(dist);
                                    let inv = step / dist;
                                    comp.position[0] += (desired[0] - comp.position[0]) * inv;
                                    comp.position[1] += (desired[1] - comp.position[1]) * inv;
                                    comp.position[2] += (desired[2] - comp.position[2]) * inv;
                                }
                                comp.yaw_rad = self.orbit_angle_rad;
                            }
                        }
                    }
                    ActionSkillArchetype::MeleeRampage => {
                        events.push(ActionSkillEffectEvent::DamageReduction {
                            multiplier: BUZZ_AXE_DAMAGE_TAKEN_MULT,
                        });
                    }
                }

                // Natural active-timer expiration.
                if self.active_remaining_sec <= 0.0 {
                    if self.profile.archetype == ActionSkillArchetype::StealthDecoy
                        && let Some(decoy) = self.deployed_actor.as_ref()
                        && decoy.active
                    {
                        events.push(ActionSkillEffectEvent::StealthDecoyShockBlast {
                            decoy_pos: decoy.position,
                            radius_uu: DECOY_BLAST_RADIUS_UU,
                            shock_damage: level_scaled_skill_damage(
                                DECOY_BLAST_BASE_DAMAGE,
                                self.player_level,
                            ),
                        });
                    }
                    self.enter_cooldown(0.0, &mut events);
                }
            }
        }

        events
    }

    fn enter_cooldown(
        &mut self,
        refunded_cooldown_frac: f32,
        events: &mut Vec<ActionSkillEffectEvent>,
    ) {
        let refunded = sanitize_f32(refunded_cooldown_frac, 0.0).clamp(0.0, 1.0);
        let cd_total = sanitize_positive_clamped(
            self.cooldown_duration_sec,
            self.profile.base_action_cooldown_sec,
            MIN_ACTION_COOLDOWN_SEC,
            MAX_ACTION_COOLDOWN_SEC,
        );
        self.cooldown_duration_sec = cd_total;
        self.cooldown_remaining_sec = (cd_total * (1.0 - refunded)).max(0.0);
        self.active_remaining_sec = 0.0;
        self.deployed_actor = None;
        self.phaselock_target_id = None;
        self.phaselock_initial_burst_emitted = false;
        self.cloak_broken = false;
        self.phase = if self.cooldown_remaining_sec > 0.0 {
            ActionSkillPhase::Cooldown
        } else {
            ActionSkillPhase::Ready
        };
        events.push(ActionSkillEffectEvent::ActionSkillEnded {
            class: self.profile.class,
            archetype: self.profile.archetype,
            refunded_cooldown_frac: refunded,
        });
    }
}

fn sanitize_profile(profile: VaultHunterCombatProfile) -> VaultHunterCombatProfile {
    let baseline = VaultHunterCombatProfile::for_class(profile.class);
    let max_dur = if profile.archetype == ActionSkillArchetype::Phaselock {
        MAX_PHASELOCK_DURATION_SEC
    } else {
        MAX_ACTION_DURATION_SEC
    };
    VaultHunterCombatProfile {
        class: profile.class,
        archetype: profile.archetype,
        base_max_health_lv1: sanitize_positive_clamped(
            profile.base_max_health_lv1,
            baseline.base_max_health_lv1,
            MIN_BASE_HEALTH,
            MAX_BASE_HEALTH,
        ),
        base_action_cooldown_sec: sanitize_positive_clamped(
            profile.base_action_cooldown_sec,
            baseline.base_action_cooldown_sec,
            MIN_ACTION_COOLDOWN_SEC,
            MAX_ACTION_COOLDOWN_SEC,
        ),
        base_action_duration_sec: sanitize_positive_clamped(
            profile.base_action_duration_sec,
            baseline.base_action_duration_sec,
            MIN_ACTION_DURATION_SEC,
            max_dur,
        ),
        move_speed_scale: sanitize_scale(profile.move_speed_scale),
        melee_damage_scale: sanitize_scale(profile.melee_damage_scale),
        weapon_damage_scale: sanitize_scale(profile.weapon_damage_scale),
        shield_capacity_scale: sanitize_scale(profile.shield_capacity_scale),
        shield_recharge_rate_scale: sanitize_scale(profile.shield_recharge_rate_scale),
        elemental_chance_scale: sanitize_scale(profile.elemental_chance_scale),
    }
}

fn level_scaled_skill_damage(base_damage: f32, player_level: u8) -> f32 {
    if !base_damage.is_finite() || base_damage <= 0.0 {
        return 0.0;
    }
    let exp = f64::from(player_level.clamp(1, MAX_PLAYER_LEVEL) - 1);
    let scaled = f64::from(base_damage) * pow_f64(LEVEL_SCALING_BASE, exp);
    if scaled.is_finite() {
        (scaled as f32).clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
    } else {
        MAX_ACTION_SKILL_DAMAGE
    }
}

fn is_finite_pos(pos: [f32; 3]) -> bool {
    pos[0].is_finite() && pos[1].is_finite() && pos[2].is_finite()
}

fn sanitize_pos(pos: [f32; 3]) -> [f32; 3] {
    [
        sanitize_f32(pos[0], 0.0),
        sanitize_f32(pos[1], 0.0),
        sanitize_f32(pos[2], 0.0),
    ]
}

fn distance_3d(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = f64::from(b[0] - a[0]);
    let dy = f64::from(b[1] - a[1]);
    let dz = f64::from(b[2] - a[2]);
    let d = sqrt_f64(dx * dx + dy * dy + dz * dz) as f32;
    if d.is_finite() { d } else { f32::MAX }
}

fn horizontal_forward_and_yaw(forward: [f32; 3]) -> ([f32; 3], f32) {
    let fx = f64::from(sanitize_f32(forward[0], 0.0));
    let fy = f64::from(sanitize_f32(forward[1], 0.0));
    let len = sqrt_f64(fx * fx + fy * fy);
    if !len.is_finite() || len < 1e-6 {
        ([1.0, 0.0, 0.0], 0.0)
    } else {
        let nx = fx / len;
        let ny = fy / len;
        ([nx as f32, ny as f32, 0.0], atan2_f64(ny, nx) as f32)
    }
}

fn find_nearest_alive_enemy(
    origin: [f32; 3],
    max_range_uu: f32,
    enemies: &[(u32, [f32; 3], bool)],
) -> Option<(u32, [f32; 3], f32)> {
    let mut best: Option<(u32, [f32; 3], f32)> = None;
    for &(id, pos, alive) in enemies {
        if !alive || !is_finite_pos(pos) {
            continue;
        }
        let dist = distance_3d(origin, pos);
        if !dist.is_finite() || dist > max_range_uu {
            continue;
        }
        let replace = match best {
            None => true,
            Some((best_id, _, best_dist)) => dist < best_dist || (dist == best_dist && id < best_id),
        };
        if replace {
            best = Some((id, pos, dist));
        }
    }
    best
}

// Compile-time Send guarantee so `ActionBridge` can move modifiers across UI/sim thread boundaries.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<LiveMayaSkillModifiers>();
    is_send::<ActionSkillArchetype>();
    is_send::<VaultHunterCombatProfile>();
    is_send::<GenericSkillBonusSummary>();
    is_send::<ActionSkillPhase>();
    is_send::<ActionSkillEffectEvent>();
    is_send::<DeployedActorState>();
    is_send::<ActiveCloudKillZone>();
    is_send::<ActionSkillRuntime>();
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

    #[test]
    fn maya_live_combat_triggers_parse_ranks_and_enforce_bounds_and_fleet_rule() {
        let mut tree = MayaSkillTreeState::with_points(20);
        // Synthetic nodes testing camelCase, space, and underscore keyword matching + Class Mod bonuses.
        configure_node(&mut tree, 0, 5, "converge", "Converge", 1, vec![]);
        configure_node(
            &mut tree,
            0,
            4,
            "fleet",
            "Fleet",
            2,
            vec![vec![], vec![], vec![stat("Movement Speed: ", "+20%", "")]],
        );
        configure_node(
            &mut tree,
            1,
            0,
            "sweet_release",
            "Sweet Release",
            1,
            vec![vec![], vec![stat("Health Restored: ", "+18%", " per orb")]],
        );
        configure_node(&mut tree, 2, 4, "cloud_kill", "Cloud Kill", 1, vec![]);
        configure_node(&mut tree, 2, 5, "chain_reaction", "Chain Reaction", 4, vec![]);
        // Untrained Cloud Kill variant must not register even with Class Mod bonus.
        configure_node(&mut tree, 2, 6, "untrained_cloudkill", "CloudKill Untrained", 0, vec![]);

        let mut com = BTreeMap::new();
        com.insert("chain_reaction".to_string(), 3);
        com.insert("untrained_cloudkill".to_string(), 5);
        assert!(tree.set_class_mod_context("Synthetic Trigger Mod", com));

        let mods = LiveMayaSkillModifiers::from_skill_tree(&tree);
        assert_eq!(mods.converge_rank, 1);
        assert_eq!(mods.cloud_kill_rank, 1);
        assert_eq!(mods.chain_reaction_rank, 7);

        // Converge pull radius: 0 when rank 0, 650 uu when invested.
        assert!((mods.converge_pull_radius_uu() - CONVERGE_PULL_RADIUS_UU).abs() < 1e-5);
        assert_eq!(LiveMayaSkillModifiers::default().converge_pull_radius_uu(), 0.0);

        // Cloud Kill DPS scales monotonically with player level and handles rank 0 / level 0 safely.
        assert_eq!(LiveMayaSkillModifiers::default().cloud_kill_dps(10), 0.0);
        let dps_lv1 = mods.cloud_kill_dps(1);
        let dps_lv0 = mods.cloud_kill_dps(0);
        let dps_lv20 = mods.cloud_kill_dps(20);
        assert!((dps_lv1 - dps_lv0).abs() < 1e-5);
        assert!(dps_lv1 > 0.0 && dps_lv20 > dps_lv1 && dps_lv20.is_finite());

        // Chain Reaction ricochet chance gated on Phaselock active and capped at 0.80.
        assert_eq!(mods.chain_reaction_ricochet_chance(false), 0.0);
        assert!((mods.chain_reaction_ricochet_chance(true) - 0.56).abs() < 1e-5);
        let capped_cr = LiveMayaSkillModifiers {
            chain_reaction_rank: 20,
            ..LiveMayaSkillModifiers::default()
        };
        assert!((capped_cr.chain_reaction_ricochet_chance(true) - 0.80).abs() < 1e-5);

        // Sweet Release heal amount bounded and finite.
        assert!((mods.sweet_release_heal_amount(200.0) - 36.0).abs() < 1e-5);
        assert_eq!(mods.sweet_release_heal_amount(0.0), 0.0);
        assert_eq!(mods.sweet_release_heal_amount(-50.0), 0.0);
        assert_eq!(mods.sweet_release_heal_amount(f32::NAN), 0.0);
        let high_sr = LiveMayaSkillModifiers {
            phaselock_kill_heal_pct: 1.8,
            ..LiveMayaSkillModifiers::default()
        };
        assert!((high_sr.sweet_release_heal_amount(100.0) - 100.0).abs() < 1e-5);

        // Fleet move bonus: live-game verified depletion rule (active ONLY when shield <= 0.0).
        assert_eq!(mods.active_fleet_move_bonus(100.0), 0.0);
        assert_eq!(mods.active_fleet_move_bonus(0.01), 0.0);
        assert_eq!(mods.active_fleet_move_bonus(f32::NAN), 0.0);
        assert!((mods.active_fleet_move_bonus(0.0) - 0.20).abs() < 1e-5);
        assert!((mods.active_fleet_move_bonus(-1.0) - 0.20).abs() < 1e-5);
    }

    #[test]
    fn siren_phaselock_runtime_covers_lock_whiff_sweet_release_wreck_fleet_and_cloud_kill() {
        let mods = LiveMayaSkillModifiers {
            wreck_gun_damage_bonus: 0.30,
            wreck_fire_rate_bonus: 0.25,
            phaselock_health_regen_pct: 0.05,
            phaselock_kill_heal_pct: 0.20,
            move_speed_bonus: 0.50,
            helios_rank: 2,
            ruin_rank: 1,
            converge_rank: 1,
            cloud_kill_rank: 1,
            chain_reaction_rank: 5,
            ..LiveMayaSkillModifiers::default()
        };

        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
        rt.set_player_level(10);
        rt.set_player_max_health(200.0);
        rt.set_maya_modifiers(mods);

        // Fleet inactive with shield > 0, active with shield == 0.
        rt.set_shield_current(50.0);
        assert!((rt.live_move_speed_multiplier() - 1.0).abs() < 1e-5);
        rt.set_shield_current(0.0);
        assert!((rt.live_move_speed_multiplier() - 1.50).abs() < 1e-5);

        // Wreck inactive before Phaselock.
        let pre_w = rt.live_weapon_multipliers();
        assert!((pre_w.gun_damage_mult - 1.0).abs() < 1e-5);
        assert!((pre_w.fire_rate_mult - 1.0).abs() < 1e-5);

        // 1. Whiff with no enemy in range -> partial 3.0s whiff cooldown refund.
        let whiff_ev = rt.activate([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &[], Some(&mods));
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!((rt.cooldown_remaining_sec() - PHASELOCK_WHIFF_COOLDOWN_SEC).abs() < 1e-5);
        assert!(whiff_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillEnded {
                class: VaultHunterClass::Siren,
                archetype: ActionSkillArchetype::Phaselock,
                refunded_cooldown_frac,
            } if *refunded_cooldown_frac > 0.70
        )));

        // Advance past whiff cooldown -> Ready.
        let _ = rt.tick(3.5, [0.0, 0.0, 0.0], &[], Some(&mods));
        assert_eq!(rt.phase(), ActionSkillPhase::Ready);
        assert_eq!(rt.cooldown_fraction(), 0.0);

        // 2. Successful Phaselock on nearest alive enemy within 2500 uu.
        let enemies = [
            (10, [100.0, 0.0, 0.0], false),  // dead -> ignored
            (20, [900.0, 0.0, 0.0], true),   // alive farther
            (30, [400.0, 0.0, 0.0], true),   // alive nearest -> selected
        ];
        let act_ev = rt.activate([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &enemies, Some(&mods));
        assert_eq!(rt.phase(), ActionSkillPhase::Active);
        assert_eq!(rt.phaselock_target_id(), Some(30));
        assert!((rt.active_fraction() - 1.0).abs() < 1e-5);
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::PhaselockHold {
                target_id: Some(30),
                converge_pull_radius_uu,
                ruin_slag_corrode_shock: true,
                helios_burst_damage,
            } if (*converge_pull_radius_uu - CONVERGE_PULL_RADIUS_UU).abs() < 1e-5 && *helios_burst_damage > 0.0
        )));

        // Wreck active during Phaselock.
        let active_w = rt.live_weapon_multipliers();
        assert!((active_w.gun_damage_mult - 1.30).abs() < 1e-5);
        assert!((active_w.fire_rate_mult - 1.25).abs() < 1e-5);

        // Tick emits PhaselockHold and Elated heal (200 * 0.05 * 1.0 = 10.0).
        let tick_ev = rt.tick(1.0, [0.0, 0.0, 0.0], &enemies, Some(&mods));
        assert!(tick_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::PhaselockHold { target_id: Some(30), .. }
        )));
        assert!(tick_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::HealPlayer { amount } if (*amount - 10.0).abs() < 1e-4
        )));

        // Cloud Kill triggers on gun hit, enters 7.0s cooldown, ticks corrosive damage, then expires.
        assert!(rt.trigger_cloud_kill([400.0, 0.0, 0.0], &mods, 10));
        assert!(!rt.trigger_cloud_kill([400.0, 0.0, 0.0], &mods, 10)); // on 7.0s cooldown
        assert!((rt.cloud_kill_cooldown_sec() - CLOUD_KILL_COOLDOWN_SEC).abs() < 1e-5);
        let ck_ev = rt.tick(1.0, [0.0, 0.0, 0.0], &enemies, Some(&mods));
        let ck_ticks = ck_ev
            .iter()
            .filter(|e| matches!(e, ActionSkillEffectEvent::CloudKillTick { corrosive_damage, .. } if *corrosive_damage > 0.0))
            .count();
        assert_eq!(ck_ticks, 2);

        // Target killed triggers Sweet Release heal (200 * 0.20 = 40.0) and enters cooldown.
        let kill_ev = rt.on_target_killed(Some(&mods));
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!(kill_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::HealPlayer { amount } if (*amount - 40.0).abs() < 1e-4
        )));
        assert!(kill_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillEnded { class: VaultHunterClass::Siren, .. }
        )));

        // After 6.0 more seconds Cloud Kill cooldown finishes (total 7.0s) and can re-trigger.
        let _ = rt.tick(6.0, [0.0, 0.0, 0.0], &enemies, Some(&mods));
        assert!(rt.active_cloud_kill_zone().is_none());
        assert_eq!(rt.cloud_kill_cooldown_sec(), 0.0);
        assert!(rt.trigger_cloud_kill([420.0, 0.0, 0.0], &mods, 10));
    }

    #[test]
    fn commando_sabre_turret_deploys_fires_bursts_and_refunds_on_early_recall() {
        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Commando);
        rt.set_player_level(5);

        let act_ev = rt.activate([100.0, 200.0, 10.0], [0.0, 1.0, 0.0], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Active);
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillStarted {
                class: VaultHunterClass::Commando,
                archetype: ActionSkillArchetype::DeployTurret,
            }
        )));

        // Deployed at player_pos + forward * 150.0 uu -> [100.0, 350.0, 10.0].
        let turret = rt.deployed_actor().expect("turret deployed");
        assert!((turret.position[0] - 100.0).abs() < 1e-4);
        assert!((turret.position[1] - 350.0).abs() < 1e-4);
        assert!((turret.position[2] - 10.0).abs() < 1e-4);

        // Enemies: one dead, one beyond 2200 uu, one in range -> turret acquires ID 2 and fires bursts.
        let enemies = [
            (1, [100.0, 500.0, 10.0], false),
            (2, [100.0, 1200.0, 10.0], true),
            (3, [100.0, 4000.0, 10.0], true),
        ];
        let fire_ev = rt.tick(0.5, [100.0, 200.0, 10.0], &enemies, None);
        let turret_shots: Vec<_> = fire_ev
            .iter()
            .filter(|e| matches!(e, ActionSkillEffectEvent::TurretFire { target_pos, damage, .. } if *target_pos == [100.0, 1200.0, 10.0] && *damage > 0.0))
            .collect();
        assert!(turret_shots.len() >= 3, "expected 6 Hz burst over 0.5s, got {}", turret_shots.len());
        assert_eq!(rt.deployed_actor().expect("turret active").target_id, Some(2));

        // Tick to halfway (10.0s elapsed of 20.0s duration) then recall early -> 50% cooldown refund.
        let _ = rt.tick(9.5, [100.0, 200.0, 10.0], &enemies, None);
        assert!((rt.active_fraction() - 0.5).abs() < 1e-4);

        let recall_ev = rt.recall_turret();
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!(rt.deployed_actor().is_none());
        assert!((rt.cooldown_remaining_sec() - 21.0).abs() < 1e-3);
        assert!((rt.cooldown_fraction() - 0.5).abs() < 1e-4);
        assert!(recall_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillEnded {
                class: VaultHunterClass::Commando,
                archetype: ActionSkillArchetype::DeployTurret,
                refunded_cooldown_frac,
            } if (*refunded_cooldown_frac - 0.5).abs() < 1e-4
        )));
    }

    #[test]
    fn gunzerker_dual_wield_boosts_weapons_emits_dr_heal_and_ammo_regen() {
        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Gunzerker);
        rt.set_player_max_health(200.0);
        assert!(!rt.is_dual_wielding());

        let act_ev = rt.activate([0.0; 3], [1.0, 0.0, 0.0], &[], None);
        assert!(rt.is_dual_wielding());
        assert_eq!(rt.phase(), ActionSkillPhase::Active);
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::DamageReduction { multiplier } if (*multiplier - 0.5).abs() < 1e-5
        )));
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::HealPlayer { amount } if (*amount - 100.0).abs() < 1e-4
        )));

        let wm = rt.live_weapon_multipliers();
        assert!(wm.gun_damage_mult > 1.0);
        assert!(wm.fire_rate_mult > 1.0);
        assert!(wm.reload_speed_mult > 1.0);

        let tick_ev = rt.tick(2.0, [0.0; 3], &[], None);
        assert!(tick_ev.iter().any(|e| matches!(e, ActionSkillEffectEvent::DamageReduction { multiplier } if (*multiplier - 0.5).abs() < 1e-5)));
        assert!(tick_ev.iter().any(|e| matches!(e, ActionSkillEffectEvent::HealPlayer { amount } if *amount > 0.0)));
        assert!(tick_ev.iter().any(|e| matches!(e, ActionSkillEffectEvent::AmmoRegen { fraction } if *fraction > 0.0)));

        // Expire remaining 18s -> enters 42s cooldown and ends dual wielding.
        let end_ev = rt.tick(18.0, [0.0; 3], &[], None);
        assert!(!rt.is_dual_wielding());
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!((rt.cooldown_fraction() - 1.0).abs() < 1e-5);
        assert!(end_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillEnded { class: VaultHunterClass::Gunzerker, .. }
        )));

        // Recover full cooldown -> Ready.
        let _ = rt.tick(42.0, [0.0; 3], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Ready);
    }

    #[test]
    fn assassin_deception_ramps_ambush_bonus_breaks_cloak_and_blasts_decoy() {
        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Assassin);
        rt.set_player_level(8);

        let act_ev = rt.activate([10.0, 20.0, 0.0], [1.0, 0.0, 0.0], &[], None);
        assert!(rt.is_cloaked());
        assert!(rt.live_move_speed_multiplier() > 1.2);
        let decoy = rt.deployed_actor().expect("decoy spawned");
        assert_eq!(decoy.position, [10.0, 20.0, 0.0]);
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::StealthDecoyPulse { decoy_pos, .. } if *decoy_pos == [10.0, 20.0, 0.0]
        )));

        // At start (elapsed 0%), ambush bonus is 1.0x / 1.0x.
        let (gun0, melee0) = rt.break_cloak_bonus();
        assert!((gun0 - 1.0).abs() < 1e-5);
        assert!((melee0 - 1.0).abs() < 1e-5);

        // After 2.5s of 5.0s duration (50% elapsed), gun = 2.0x, melee = 3.75x.
        let pulse_ev = rt.tick(2.5, [100.0, 20.0, 0.0], &[], None);
        assert!(pulse_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::StealthDecoyPulse { remaining_sec, .. } if (*remaining_sec - 2.5).abs() < 1e-4
        )));
        let (gun_mid, melee_mid) = rt.break_cloak_bonus();
        assert!((gun_mid - 2.0).abs() < 1e-4);
        assert!((melee_mid - 3.75).abs() < 1e-4);
        assert!((rt.live_weapon_multipliers().gun_damage_mult - 2.0).abs() < 1e-4);
        assert!((rt.live_melee_multiplier() - 3.75).abs() < 1e-4);

        // Near end (4.5s elapsed -> 90%), ambush approaches 3.0x gun / 6.5x melee.
        let _ = rt.tick(2.0, [150.0, 20.0, 0.0], &[], None);
        let (gun_late, melee_late) = rt.break_cloak_bonus();
        assert!(gun_late > gun_mid && gun_late <= DECEPTION_MAX_GUN_MULT);
        assert!(melee_late > melee_mid && melee_late <= DECEPTION_MAX_MELEE_MULT);

        // Player attacks -> cloak breaks, emits decoy shock blast, enters cooldown.
        let break_ev = rt.on_player_attack();
        assert!(!rt.is_cloaked());
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!(rt.deployed_actor().is_none());
        assert_eq!(rt.break_cloak_bonus(), (1.0, 1.0));
        assert!(break_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::StealthDecoyShockBlast { decoy_pos, shock_damage, .. }
            if *decoy_pos == [10.0, 20.0, 0.0] && *shock_damage > 0.0
        )));
        assert!(break_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillEnded { class: VaultHunterClass::Assassin, .. }
        )));

        // Natural expiration without attacking also blasts decoy.
        let _ = rt.tick(15.0, [0.0; 3], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Ready);
        let _ = rt.activate([5.0, 5.0, 0.0], [1.0, 0.0, 0.0], &[], None);
        let expire_ev = rt.tick(5.0, [5.0, 5.0, 0.0], &[], None);
        assert!(expire_ev.iter().any(|e| matches!(e, ActionSkillEffectEvent::StealthDecoyShockBlast { .. })));
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
    }

    #[test]
    fn mechromancer_deathtrap_chases_attacks_orbits_and_tracks_anarchy_stacks() {
        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Mechromancer);
        rt.set_player_level(6);

        // Anarchy stacks grow on empty-clip reload/kill, boost gun damage, and clear on premature reload.
        assert_eq!(rt.anarchy_stacks, 0);
        for _ in 0..10 {
            rt.on_reload_or_kill(false);
        }
        assert_eq!(rt.anarchy_stacks, 10);
        assert!((rt.live_weapon_multipliers().gun_damage_mult - 1.175).abs() < 1e-4);
        assert_eq!(rt.on_reload_or_kill(true), 0);
        assert!((rt.live_weapon_multipliers().gun_damage_mult - 1.0).abs() < 1e-5);

        // Activate Deathtrap.
        let _ = rt.activate([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Active);
        let start_pos = rt.deployed_actor().expect("deathtrap active").position;

        // With an enemy 900 uu away -> Deathtrap chases and fires a ranged beam (is_melee: false).
        let far_enemy = [(42, [900.0, 0.0, 0.0], true)];
        let beam_ev = rt.tick(0.5, [0.0; 3], &far_enemy, None);
        let mid_pos = rt.deployed_actor().expect("deathtrap active").position;
        assert!(mid_pos[0] > start_pos[0], "Deathtrap should chase toward enemy");
        assert!(beam_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::CompanionAttack { target_id: 42, is_melee: false, damage, .. } if *damage > 0.0
        )));

        // Advance so Deathtrap closes into melee range and executes melee slash (is_melee: true).
        let mut saw_melee = false;
        for _ in 0..6 {
            let ev = rt.tick(0.5, [0.0; 3], &far_enemy, None);
            if ev.iter().any(|e| matches!(
                e,
                ActionSkillEffectEvent::CompanionAttack { target_id: 42, is_melee: true, damage, .. } if *damage > 0.0
            )) {
                saw_melee = true;
                break;
            }
        }
        assert!(saw_melee, "Deathtrap should close in and emit melee CompanionAttack");

        // With no enemies alive -> Deathtrap clears target and hovers near player.
        let _ = rt.tick(1.0, [0.0; 3], &[], None);
        assert_eq!(rt.deployed_actor().expect("deathtrap hovering").target_id, None);
    }

    #[test]
    fn psycho_buzz_axe_rampage_heals_on_activation_and_melee_kill_with_5x_melee_and_dr() {
        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Psycho);
        rt.set_player_max_health(250.0);
        assert!(!rt.is_melee_rampage());
        assert!((rt.live_melee_multiplier() - 1.0).abs() < 1e-5);

        let act_ev = rt.activate([0.0; 3], [1.0, 0.0, 0.0], &[], None);
        assert!(rt.is_melee_rampage());
        assert!((rt.live_melee_multiplier() - 5.0).abs() < 1e-5);
        assert!(rt.live_move_speed_multiplier() > 1.2);
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::HealPlayer { amount } if (*amount - 250.0).abs() < 1e-4
        )));
        assert!(act_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::DamageReduction { multiplier } if (*multiplier - 0.5).abs() < 1e-5
        )));

        // Tick maintains 50% damage reduction.
        let tick_ev = rt.tick(1.0, [0.0; 3], &[], None);
        assert!(tick_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::DamageReduction { multiplier } if (*multiplier - 0.5).abs() < 1e-5
        )));

        // Melee kill during Buzz Axe Rampage refills full health.
        let kill_ev = rt.on_melee_kill();
        assert_eq!(
            kill_ev,
            vec![ActionSkillEffectEvent::HealPlayer { amount: 250.0 }]
        );

        // Expire Rampage -> cooldown, melee multiplier returns to 1.0, melee kill no longer heals.
        let end_ev = rt.tick(14.0, [0.0; 3], &[], None);
        assert!(!rt.is_melee_rampage());
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!((rt.live_melee_multiplier() - 1.0).abs() < 1e-5);
        assert!(rt.on_melee_kill().is_empty());
        assert!(end_ev.iter().any(|e| matches!(
            e,
            ActionSkillEffectEvent::ActionSkillEnded { class: VaultHunterClass::Psycho, .. }
        )));
    }

    #[test]
    fn action_skill_runtime_hardens_against_nan_negative_dt_and_non_finite_positions() {
        for class in VaultHunterClass::ALL {
            let mut rt = ActionSkillRuntime::for_class(class);
            let bad_enemies = [
                (1, [f32::NAN, 0.0, 0.0], true),
                (2, [f32::INFINITY, 10.0, 0.0], true),
                (3, [300.0, 0.0, 0.0], true),
            ];
            let _ = rt.activate(
                [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
                [f32::NAN, 0.0, 0.0],
                &bad_enemies,
                None,
            );

            // Second activation while active/cooldown is ignored.
            assert!(rt.activate([0.0; 3], [1.0, 0.0, 0.0], &bad_enemies, None).is_empty());

            // Non-finite, zero, and negative dt produce no events and corrupt no timers.
            for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0, -999.0] {
                assert!(rt.tick(bad_dt, [f32::NAN; 3], &bad_enemies, None).is_empty());
                assert!(rt.active_remaining_sec().is_finite());
                assert!(rt.cooldown_remaining_sec().is_finite());
                assert!((0.0..=1.0).contains(&rt.active_fraction()));
                assert!((0.0..=1.0).contains(&rt.cooldown_fraction()));
                assert!(rt.live_melee_multiplier().is_finite());
                assert!(rt.live_move_speed_multiplier().is_finite());
                let wm = rt.live_weapon_multipliers();
                assert!(wm.gun_damage_mult.is_finite() && wm.fire_rate_mult.is_finite());
            }

            // Cloud Kill rejects non-finite impact coordinates.
            let ck_mods = LiveMayaSkillModifiers {
                cloud_kill_rank: 1,
                ..LiveMayaSkillModifiers::default()
            };
            assert!(!rt.trigger_cloud_kill([f32::NAN, 0.0, 0.0], &ck_mods, 5));
        }
    }
}
