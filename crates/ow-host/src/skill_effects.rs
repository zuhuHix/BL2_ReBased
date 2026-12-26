//! Owner: lane SM2-SKILLS-LIVE-AND-POLISH (`lane/sm2-live-maya-skill-effects-and-card-polish`);
//! extended by lane WC3-VAULT-HUNTER-PROFILES-AND-CLASS-MODIFIERS
//! (`lane/wc3-vault-hunter-profiles-and-class-modifiers`), lane PHASE-C1
//! (`lane/phase-c1-six-vh-action-skills`), lane W1-MAYA-SKILLS
//! (`lane/w1-maya-skills-3-tree-parity`), and lane WB-2
//! (`lane/wb-2-phaselock-skills-crit-multipliers`).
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
//!   Rampage melee scaling/DR/kill heal), [`GenericSkillBonusSummary`] percentage folding, `MIN_*`/`MAX_*`
//!   host guardrails, unliftable-boss Phaselock direct-damage & shorter-cooldown fallback, unified
//!   `Converge`/`Helios`/`Ruin`/`Cloud Kill`/`Sweet Release` event evaluators, BL2 Normal/TVHM/UVHM
//!   elemental × surface × Slag × Type A/B critical-hit multiplier tables & shield-overflow splitter
//!   (except NVHM Flesh Fire `1.5x` & Corrosive `0.9x` noted in `WEAPON_PROJECTILES.md:102`, base `2.0x`
//!   crit multiplier in `NATIVE_COMBAT_GROUNDWORK.md` section 3.4, and `Mind's Eye` linear grade scaling),
//!   and deterministic melee lunge / knockback helpers remain **UNVERIFIED** in the running game.

use std::collections::BTreeSet;

use ow_assets::skill_tree::SkillStatLine;
use ow_attr::stack::ModifierType;
use ow_core::num::{atan2_f64, cos_f64, pow_f64, sin_f64, sqrt_f64};

use crate::inventory_movie::status_tabs::MayaSkillTreeState;
use crate::pause_movie::VaultHunterClass;
use crate::projectiles::TargetSurface;
use crate::weapon::WeaponSkillModifiers;
use crate::weapon_firing_data::DamageElement;

/// Clean-room verification record cited by this module.
pub const RECORD: &str = "crates/ow-skills/src/phaselock.rs; docs/verification/NATIVE_ATTRIBUTES.md; docs/verification/NATIVE_COMBAT_GROUNDWORK.md; docs/verification/NATIVE_DAMAGE_DEATH.md; docs/verification/NATIVE_PROGRESSION.md; docs/verification/NATIVE_SKILL_BEHAVIOURS.md; docs/verification/NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md; docs/verification/PHASELOCK_STOCK_DATA.md; docs/verification/WEAPON_PROJECTILES.md; lane SM2-SKILLS-LIVE-AND-POLISH; lane WC3-VAULT-HUNTER-PROFILES-AND-CLASS-MODIFIERS; lane PHASE-C1; lane W1-MAYA-SKILLS; lane WB-2";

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
pub const PHASELOCK_WHIFF_COOLDOWN_SEC: f32 = 3.0;
/// Player level at which Vault Hunters unlock their first skill point and Action Skill (`Level 5`).
pub const MAYA_ACTION_SKILL_UNLOCK_LEVEL: u8 = 5;
/// Smooth rise time for Maya's Phaselock orb lift from ground to hover height, seconds (`UNVERIFIED`).
pub const PHASELOCK_RISE_DURATION_SEC: f32 = 0.45;
/// Vertical hover oscillation amplitude while Phaselock suspends an enemy, uu
/// (live-confirmed `30.0 uu` in `REALGAME_GROUND_TRUTH.md`).
pub const PHASELOCK_HOVER_AMPLITUDE_UU: f32 = 30.0;
/// Vertical hover oscillation angular frequency (`PI / 2` rad/s -> `4.0 s` period; live-confirmed).
pub const PHASELOCK_HOVER_FREQ_RAD_S: f32 = std::f32::consts::FRAC_PI_2;
/// Subtle horizontal sway amplitude of the suspended Phaselock orb, uu (`UNVERIFIED`).
pub const PHASELOCK_HOVER_SWAY_XY_UU: f32 = 4.0;

/// Returns `true` when Maya has reached Level 5 (`MAYA_ACTION_SKILL_UNLOCK_LEVEL`) and unlocked
/// Phaselock with at least 1 skill point (`UNVERIFIED` host unlock helper).
pub const fn is_maya_phaselock_unlocked_at_level(player_level: u8, phaselock_rank: u8) -> bool {
    player_level >= MAYA_ACTION_SKILL_UNLOCK_LEVEL && phaselock_rank >= 1
}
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

// ---------------------------------------------------------------------------------------------------------------
// Maya 3-Tree (Motion / Harmony / Cataclysm) Clean-Room Skill Catalog & Behavior Constants
// (docs/verification/NATIVE_SKILL_BEHAVIOURS.md, PHASELOCK_STOCK_DATA.md; UNVERIFIED unless noted)
// ---------------------------------------------------------------------------------------------------------------

/// Cumulative branch points required per tier unlock in Maya's 3 trees (`0, 5, 10, 15, 20, 25`).
pub const MAYA_TIER_UNLOCK_STEP: u32 = 5;
/// Solo kill-skill duration in seconds (`GD_Globals.General.Globals.KillSkillDurationsPerPlayers[0]`;
/// `UNVERIFIED` in the running game per `NATIVE_SKILL_BEHAVIOURS.md` section 3.1).
pub const MAYA_KILL_SKILL_DURATION_SEC: f32 = 7.0;
/// `Reaper` minimum target health fraction threshold (`> 0.50`; `NATIVE_SKILL_BEHAVIOURS.md` section 4.7; `UNVERIFIED`).
pub const REAPER_MIN_TARGET_HEALTH_FRAC: f32 = 0.50;
/// `Converge` behavior-graph singularity radius in Unreal units (`NATIVE_SKILL_BEHAVIOURS.md` section 1.1; `UNVERIFIED`).
pub const CONVERGE_DATA_PULL_RADIUS_UU: f32 = 2000.0;
/// `Converge` behavior-graph detonation delay after target selection, seconds (observed live L8, `NATIVE_SKILL_BEHAVIOURS.md` section 1.1).
pub const CONVERGE_DELAY_SEC: f32 = 1.25;
/// `Converge` inward pull momentum (`NATIVE_SKILL_BEHAVIOURS.md` section 1.1; `UNVERIFIED`).
pub const CONVERGE_PULL_MOMENTUM: f32 = -110_000.0;
/// `Converge` live-corrected L8 damage multiplier on `PlayerSkillDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 1.1; `UNVERIFIED` beyond L8).
pub const CONVERGE_DAMAGE_SCALE: f32 = 1.16;
/// `Helios` detonation delay after target selection, seconds (observed live L8, `NATIVE_SKILL_BEHAVIOURS.md` section 1.7).
pub const HELIOS_DELAY_SEC: f32 = 0.75;
/// `Helios` blast radius in Unreal units (`NATIVE_SKILL_BEHAVIOURS.md` section 1.7; `UNVERIFIED`).
pub const HELIOS_RADIUS_UU: f32 = 650.0;
/// `Helios` live-corrected L8 damage per rank on `PlayerSkillDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 1.7; `UNVERIFIED` beyond L8).
pub const HELIOS_DAMAGE_SCALE_PER_RANK: f32 = 0.29;
/// `Helios` burn status damage per rank on `PlayerSkillDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 1.7; `UNVERIFIED`).
pub const HELIOS_STATUS_SCALE_PER_RANK: f32 = 0.11;
/// `Ruin` blast radius in Unreal units (`NATIVE_SKILL_BEHAVIOURS.md` section 1.2; `UNVERIFIED`).
pub const RUIN_RADIUS_UU: f32 = 650.0;
/// `Ruin` timed elemental pulse offsets after lock (`+1 s` Slag, `+2 s` Shock, `+3 s` Corrosive; observed live L8, `NATIVE_SKILL_BEHAVIOURS.md` section 1.2).
pub const RUIN_PULSE_DELAYS_SEC: [f32; 3] = [1.0, 2.0, 3.0];
/// `Ruin` live-corrected L8 damage multiplier on `PlayerSkillDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 1.2; `UNVERIFIED` beyond L8).
pub const RUIN_DAMAGE_SCALE: f32 = 1.0;
/// `Cloud Kill` behavior-graph cloud radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` section 4.2; `UNVERIFIED`).
pub const CLOUD_KILL_DATA_RADIUS_UU: f32 = 220.0;
/// `Cloud Kill` behavior-graph damage tick interval, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 4.2; `UNVERIFIED`).
pub const CLOUD_KILL_DATA_TICK_INTERVAL_SEC: f32 = 0.25;
/// `Cloud Kill` behavior-graph internal cooldown (`CloudKill_Feedback`), seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 4.2; `UNVERIFIED`).
pub const CLOUD_KILL_DATA_COOLDOWN_SEC: f32 = 5.5;
/// `Cloud Kill` per-tick damage scale on `PlayerSkillDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 4.2; `UNVERIFIED`).
pub const CLOUD_KILL_DAMAGE_SCALE_PER_TICK: f32 = 0.25;
/// `Sub-Sequence` re-lock probability per rank (`0.20 * g`; `NATIVE_SKILL_BEHAVIOURS.md` section 1.5; `UNVERIFIED`).
pub const SUB_SEQUENCE_CHANCE_PER_RANK: f32 = 0.20;
/// `Sub-Sequence` homing orb speed, uu/s (`NATIVE_SKILL_BEHAVIOURS.md` section 1.5; `UNVERIFIED`).
pub const SUB_SEQUENCE_ORB_SPEED_UU_S: f32 = 1200.0;
/// `Sub-Sequence` homing target search radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` section 1.5; `UNVERIFIED`).
pub const SUB_SEQUENCE_HOMING_RADIUS_UU: f32 = 4000.0;
/// `Thoughtlock` Phaselock duration additive bonus, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 1.3; `UNVERIFIED`).
pub const THOUGHTLOCK_DURATION_ADD_SEC: f32 = 4.0;
/// `Thoughtlock` Phaselock cooldown additive penalty, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 1.3; `UNVERIFIED`).
pub const THOUGHTLOCK_COOLDOWN_ADD_SEC: f32 = 3.0;
/// `Thoughtlock` threat priority bonus on charmed enemy (`NATIVE_SKILL_BEHAVIOURS.md` section 1.3; `UNVERIFIED`).
pub const THOUGHTLOCK_THREAT_PRIORITY_ADD: f32 = 0.5;
/// `Sweet Release` missing-health heal fraction per orb (`NATIVE_SKILL_BEHAVIOURS.md` section 2.1; `UNVERIFIED`).
pub const SWEET_RELEASE_HEAL_MISSING_PCT: f32 = 0.15;
/// `Sweet Release` life orb speed, uu/s (`NATIVE_SKILL_BEHAVIOURS.md` section 2.1; `UNVERIFIED`).
pub const SWEET_RELEASE_ORB_SPEED_UU_S: f32 = 800.0;
/// `Sweet Release` life orb lifespan, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 2.1; `UNVERIFIED`).
pub const SWEET_RELEASE_ORB_LIFESPAN_SEC: f32 = 12.0;
/// `Sweet Release` friendly search radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` section 2.1; `UNVERIFIED`).
pub const SWEET_RELEASE_SEARCH_RADIUS_UU: f32 = 6000.0;
/// `Scorn` melee-override cooldown, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
pub const SCORN_COOLDOWN_SEC: f32 = 18.0;
/// `Scorn` cast delay before orb launch, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
pub const SCORN_CAST_DELAY_SEC: f32 = 0.7;
/// `Scorn` orb flight speed, uu/s (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
pub const SCORN_ORB_SPEED_UU_S: f32 = 900.0;
/// `Scorn` orb maximum flight lifespan, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
pub const SCORN_ORB_LIFESPAN_SEC: f32 = 5.0;
/// `Scorn` detonation blast radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
pub const SCORN_EXPLOSION_RADIUS_UU: f32 = 512.0;
/// `Scorn` detonation damage multiplier on `PlayerSkillDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
pub const SCORN_EXPLOSION_DAMAGE_SCALE: f32 = 10.0;
/// `Backdraft` melee incendiary damage scale per rank (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
pub const BACKDRAFT_MELEE_DAMAGE_SCALE_PER_RANK: f32 = 0.05;
/// `Backdraft` shield-depleted incendiary nova radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
pub const BACKDRAFT_NOVA_RADIUS_UU: f32 = 800.0;
/// `Backdraft` shield-depleted incendiary nova damage scale per rank (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
pub const BACKDRAFT_NOVA_DAMAGE_SCALE_PER_RANK: f32 = 0.856;
/// `Blight Phoenix` corrosive + incendiary AoE radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` section 3.5; `UNVERIFIED`).
pub const BLIGHT_PHOENIX_RADIUS_UU: f32 = 512.0;
/// `Blight Phoenix` AoE tick cadence, seconds (`NATIVE_SKILL_BEHAVIOURS.md` section 3.5; `UNVERIFIED`).
pub const BLIGHT_PHOENIX_TICK_INTERVAL_SEC: f32 = 0.5;
/// `Blight Phoenix` per-element damage scale per rank on `PlayerMeleeDamage` (`NATIVE_SKILL_BEHAVIOURS.md` section 3.5; `UNVERIFIED`).
pub const BLIGHT_PHOENIX_MELEE_SCALE_PER_RANK: f32 = 0.02;
/// `Blight Phoenix` status effect chance (`NATIVE_SKILL_BEHAVIOURS.md` section 3.5; `UNVERIFIED`).
pub const BLIGHT_PHOENIX_STATUS_CHANCE: f32 = 0.40;
/// `Kinetic Reflection` & `Chain Reaction` bullet reflection radius, uu (`NATIVE_SKILL_BEHAVIOURS.md` sections 1.6 & 3.2; `UNVERIFIED`).
pub const BULLET_REFLECTION_RADIUS_UU: f32 = 1800.0;
/// `Kinetic Reflection` & `Chain Reaction` reflected bullet speed factor (`NATIVE_SKILL_BEHAVIOURS.md` sections 1.6 & 3.2; `UNVERIFIED`).
pub const BULLET_REFLECTION_SPEED_SCALE: f32 = 0.70;
/// `Ruin` / `Helios` guaranteed status-chance sentinel (`NATIVE_SKILL_BEHAVIOURS.md` sections 1.2 & 1.7; `UNVERIFIED`).
pub const GUARANTEED_STATUS_CHANCE: f32 = 9001.0;

/// One of Maya's three skill trees (`Motion`, `Harmony`, `Cataclysm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MayaSkillBranch {
    Motion = 0,
    Harmony = 1,
    Cataclysm = 2,
}

impl MayaSkillBranch {
    pub const ALL: [Self; 3] = [Self::Motion, Self::Harmony, Self::Cataclysm];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Motion),
            1 => Some(Self::Harmony),
            2 => Some(Self::Cataclysm),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Motion => "Motion",
            Self::Harmony => "Harmony",
            Self::Cataclysm => "Cataclysm",
        }
    }
}

/// Functional category of a Maya tree skill (`NATIVE_SKILL_EFFECTS_AND_CONSTRAINTS.md` section 5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MayaSkillKind {
    Passive,
    Kill,
    ActionAugment,
    GameChanger,
    Capstone,
}

/// Elemental damage channel emitted by Maya's Cataclysm & Harmony payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MayaElement {
    Slag,
    Shock,
    Corrosive,
    Fire,
}

impl MayaElement {
    /// Converts this Maya skill element channel to the host-wide [`DamageElement`].
    pub const fn to_damage_element(self) -> DamageElement {
        match self {
            Self::Slag => DamageElement::Slag,
            Self::Shock => DamageElement::Shock,
            Self::Corrosive => DamageElement::Corrosive,
            Self::Fire => DamageElement::Fire,
        }
    }
}

/// Canonical identifier for all 30 skills across Maya's Motion (10), Harmony (10), and Cataclysm (10) trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MayaSkillId {
    // Motion (10)
    Ward = 0,
    Accelerate = 1,
    Suspension = 2,
    KineticReflection = 3,
    Fleet = 4,
    Converge = 5,
    Inertia = 6,
    Quicken = 7,
    SubSequence = 8,
    Thoughtlock = 9,
    // Harmony (10)
    MindsEye = 10,
    SweetRelease = 11,
    Restoration = 12,
    Wreck = 13,
    Elated = 14,
    Res = 15,
    Recompense = 16,
    Sustenance = 17,
    LifeTap = 18,
    Scorn = 19,
    // Cataclysm (10)
    Flicker = 20,
    Foresight = 21,
    Immolate = 22,
    Helios = 23,
    ChainReaction = 24,
    CloudKill = 25,
    Backdraft = 26,
    BlightPhoenix = 27,
    Reaper = 28,
    Ruin = 29,
}

/// Structural descriptor for one Maya tree skill (branch, tier, column, max rank, and kind).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MayaSkillSpec {
    pub id: MayaSkillId,
    pub branch: MayaSkillBranch,
    pub tier: u8,
    pub column: u8,
    pub max_rank: u8,
    pub kind: MayaSkillKind,
}

impl MayaSkillSpec {
    /// Cumulative points required in lower tiers of `self.branch` to unlock this skill's tier (`0, 5, 10, 15, 20, 25`).
    pub const fn required_branch_points(self) -> u32 {
        (self.tier as u32) * MAYA_TIER_UNLOCK_STEP
    }

    pub const fn is_kill_skill(self) -> bool {
        matches!(self.kind, MayaSkillKind::Kill)
    }

    pub const fn is_action_augment(self) -> bool {
        matches!(self.kind, MayaSkillKind::ActionAugment)
    }

    pub const fn is_one_point_skill(self) -> bool {
        self.max_rank == 1
    }
}

impl MayaSkillId {
    pub const COUNT: usize = 30;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Ward,
        Self::Accelerate,
        Self::Suspension,
        Self::KineticReflection,
        Self::Fleet,
        Self::Converge,
        Self::Inertia,
        Self::Quicken,
        Self::SubSequence,
        Self::Thoughtlock,
        Self::MindsEye,
        Self::SweetRelease,
        Self::Restoration,
        Self::Wreck,
        Self::Elated,
        Self::Res,
        Self::Recompense,
        Self::Sustenance,
        Self::LifeTap,
        Self::Scorn,
        Self::Flicker,
        Self::Foresight,
        Self::Immolate,
        Self::Helios,
        Self::ChainReaction,
        Self::CloudKill,
        Self::Backdraft,
        Self::BlightPhoenix,
        Self::Reaper,
        Self::Ruin,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn spec(self) -> MayaSkillSpec {
        use MayaSkillBranch::{Cataclysm, Harmony, Motion};
        use MayaSkillKind::{ActionAugment, Capstone, GameChanger, Kill, Passive};
        match self {
            // Motion
            Self::Ward => MayaSkillSpec { id: self, branch: Motion, tier: 0, column: 0, max_rank: 5, kind: Passive },
            Self::Accelerate => MayaSkillSpec { id: self, branch: Motion, tier: 0, column: 2, max_rank: 5, kind: Passive },
            Self::Suspension => MayaSkillSpec { id: self, branch: Motion, tier: 1, column: 0, max_rank: 5, kind: Passive },
            Self::KineticReflection => MayaSkillSpec { id: self, branch: Motion, tier: 1, column: 2, max_rank: 5, kind: Kill },
            Self::Fleet => MayaSkillSpec { id: self, branch: Motion, tier: 2, column: 0, max_rank: 5, kind: Passive },
            Self::Converge => MayaSkillSpec { id: self, branch: Motion, tier: 2, column: 1, max_rank: 1, kind: GameChanger },
            Self::Inertia => MayaSkillSpec { id: self, branch: Motion, tier: 2, column: 2, max_rank: 5, kind: Kill },
            Self::Quicken => MayaSkillSpec { id: self, branch: Motion, tier: 3, column: 1, max_rank: 5, kind: Passive },
            Self::SubSequence => MayaSkillSpec { id: self, branch: Motion, tier: 4, column: 1, max_rank: 5, kind: ActionAugment },
            Self::Thoughtlock => MayaSkillSpec { id: self, branch: Motion, tier: 5, column: 1, max_rank: 1, kind: Capstone },
            // Harmony
            Self::MindsEye => MayaSkillSpec { id: self, branch: Harmony, tier: 0, column: 0, max_rank: 5, kind: Passive },
            Self::SweetRelease => MayaSkillSpec { id: self, branch: Harmony, tier: 0, column: 2, max_rank: 5, kind: Passive },
            Self::Restoration => MayaSkillSpec { id: self, branch: Harmony, tier: 1, column: 0, max_rank: 5, kind: Passive },
            Self::Wreck => MayaSkillSpec { id: self, branch: Harmony, tier: 1, column: 2, max_rank: 5, kind: Passive },
            Self::Elated => MayaSkillSpec { id: self, branch: Harmony, tier: 2, column: 0, max_rank: 5, kind: Passive },
            Self::Res => MayaSkillSpec { id: self, branch: Harmony, tier: 2, column: 1, max_rank: 1, kind: GameChanger },
            Self::Recompense => MayaSkillSpec { id: self, branch: Harmony, tier: 2, column: 2, max_rank: 5, kind: Passive },
            Self::Sustenance => MayaSkillSpec { id: self, branch: Harmony, tier: 3, column: 1, max_rank: 5, kind: Passive },
            Self::LifeTap => MayaSkillSpec { id: self, branch: Harmony, tier: 4, column: 1, max_rank: 5, kind: Kill },
            Self::Scorn => MayaSkillSpec { id: self, branch: Harmony, tier: 5, column: 1, max_rank: 1, kind: Capstone },
            // Cataclysm
            Self::Flicker => MayaSkillSpec { id: self, branch: Cataclysm, tier: 0, column: 0, max_rank: 5, kind: Passive },
            Self::Foresight => MayaSkillSpec { id: self, branch: Cataclysm, tier: 0, column: 2, max_rank: 5, kind: Passive },
            Self::Immolate => MayaSkillSpec { id: self, branch: Cataclysm, tier: 1, column: 0, max_rank: 5, kind: Passive },
            Self::Helios => MayaSkillSpec { id: self, branch: Cataclysm, tier: 1, column: 2, max_rank: 5, kind: Passive },
            Self::ChainReaction => MayaSkillSpec { id: self, branch: Cataclysm, tier: 2, column: 0, max_rank: 5, kind: ActionAugment },
            Self::CloudKill => MayaSkillSpec { id: self, branch: Cataclysm, tier: 2, column: 1, max_rank: 1, kind: GameChanger },
            Self::Backdraft => MayaSkillSpec { id: self, branch: Cataclysm, tier: 2, column: 2, max_rank: 5, kind: Passive },
            Self::BlightPhoenix => MayaSkillSpec { id: self, branch: Cataclysm, tier: 3, column: 1, max_rank: 5, kind: Kill },
            Self::Reaper => MayaSkillSpec { id: self, branch: Cataclysm, tier: 4, column: 1, max_rank: 5, kind: Passive },
            Self::Ruin => MayaSkillSpec { id: self, branch: Cataclysm, tier: 5, column: 1, max_rank: 1, kind: Capstone },
        }
    }

    /// Resolves a runtime package object ID or localized display name to one of Maya's 30 tree skills.
    ///
    /// Careful token matching prevents short names like `Res` from matching `Restoration` or `Foresight`.
    pub fn from_node_id_or_name(id: &str, name: &str) -> Option<Self> {
        let id_l = id.trim().to_ascii_lowercase();
        let name_l = name.trim().to_ascii_lowercase();
        let compact_id = strip_separators(&id_l);
        let compact_name = strip_separators(&name_l);

        let matches_compact = |needle: &str| compact_id.contains(needle) || compact_name.contains(needle);

        if matches_compact("kineticreflection") {
            return Some(Self::KineticReflection);
        }
        if matches_compact("subsequence") {
            return Some(Self::SubSequence);
        }
        if matches_compact("thoughtlock") {
            return Some(Self::Thoughtlock);
        }
        if matches_compact("mindseye") {
            return Some(Self::MindsEye);
        }
        if matches_compact("sweetrelease") {
            return Some(Self::SweetRelease);
        }
        if matches_compact("restoration") {
            return Some(Self::Restoration);
        }
        if matches_compact("recompense") {
            return Some(Self::Recompense);
        }
        if matches_compact("sustenance") {
            return Some(Self::Sustenance);
        }
        if matches_compact("lifetap") {
            return Some(Self::LifeTap);
        }
        if matches_compact("chainreaction") {
            return Some(Self::ChainReaction);
        }
        if matches_compact("cloudkill") {
            return Some(Self::CloudKill);
        }
        if matches_compact("blightphoenix") {
            return Some(Self::BlightPhoenix);
        }
        if matches_compact("accelerate") {
            return Some(Self::Accelerate);
        }
        if matches_compact("suspension") {
            return Some(Self::Suspension);
        }
        if matches_compact("converge") {
            return Some(Self::Converge);
        }
        if matches_compact("inertia") {
            return Some(Self::Inertia);
        }
        if matches_compact("quicken") {
            return Some(Self::Quicken);
        }
        if matches_compact("flicker") {
            return Some(Self::Flicker);
        }
        if matches_compact("foresight") {
            return Some(Self::Foresight);
        }
        if matches_compact("immolate") {
            return Some(Self::Immolate);
        }
        if matches_compact("backdraft") {
            return Some(Self::Backdraft);
        }
        if matches_compact("helios") {
            return Some(Self::Helios);
        }
        if matches_compact("reaper") {
            return Some(Self::Reaper);
        }
        if matches_compact("elated") {
            return Some(Self::Elated);
        }
        if matches_compact("wreck") {
            return Some(Self::Wreck);
        }
        if matches_compact("fleet") {
            return Some(Self::Fleet);
        }
        if matches_compact("scorn") {
            return Some(Self::Scorn);
        }
        if matches_compact("ward") {
            return Some(Self::Ward);
        }
        if matches_compact("ruin") {
            return Some(Self::Ruin);
        }
        if is_exact_res_token(&id_l) || is_exact_res_token(&name_l) {
            return Some(Self::Res);
        }
        None
    }

    /// Resolves Maya's canonical `(branch, tier, column)` grid slot to its [`MayaSkillId`].
    pub const fn from_branch_tier_col(
        branch: MayaSkillBranch,
        tier: u8,
        column: u8,
    ) -> Option<Self> {
        let mut i = 0;
        while i < Self::ALL.len() {
            let skill = Self::ALL[i];
            let spec = skill.spec();
            if spec.branch as u8 == branch as u8 && spec.tier == tier && spec.column == column {
                return Some(skill);
            }
            i += 1;
        }
        None
    }

    /// Returns a clean canonical `(id, display_name)` pair for this Maya tree skill (short own-words
    /// identifiers only; zero game-derived descriptions or stat tables; `AGENTS.md` rule 1).
    pub const fn canonical_id_and_name(self) -> (&'static str, &'static str) {
        match self {
            // Motion
            Self::Ward => ("ward", "Ward"),
            Self::Accelerate => ("accelerate", "Accelerate"),
            Self::Suspension => ("suspension", "Suspension"),
            Self::KineticReflection => ("kinetic_reflection", "Kinetic Reflection"),
            Self::Fleet => ("fleet", "Fleet"),
            Self::Converge => ("converge", "Converge"),
            Self::Inertia => ("inertia", "Inertia"),
            Self::Quicken => ("quicken", "Quicken"),
            Self::SubSequence => ("sub_sequence", "Sub-Sequence"),
            Self::Thoughtlock => ("thoughtlock", "Thoughtlock"),
            // Harmony
            Self::MindsEye => ("minds_eye", "Mind's Eye"),
            Self::SweetRelease => ("sweet_release", "Sweet Release"),
            Self::Restoration => ("restoration", "Restoration"),
            Self::Wreck => ("wreck", "Wreck"),
            Self::Elated => ("elated", "Elated"),
            Self::Res => ("res", "Res"),
            Self::Recompense => ("recompense", "Recompense"),
            Self::Sustenance => ("sustenance", "Sustenance"),
            Self::LifeTap => ("life_tap", "Life Tap"),
            Self::Scorn => ("scorn", "Scorn"),
            // Cataclysm
            Self::Flicker => ("flicker", "Flicker"),
            Self::Foresight => ("foresight", "Foresight"),
            Self::Immolate => ("immolate", "Immolate"),
            Self::Helios => ("helios", "Helios"),
            Self::ChainReaction => ("chain_reaction", "Chain Reaction"),
            Self::CloudKill => ("cloud_kill", "Cloud Kill"),
            Self::Backdraft => ("backdraft", "Backdraft"),
            Self::BlightPhoenix => ("blight_phoenix", "Blight Phoenix"),
            Self::Reaper => ("reaper", "Reaper"),
            Self::Ruin => ("ruin", "Ruin"),
        }
    }
}

fn strip_separators(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn is_exact_res_token(lower: &str) -> bool {
    if lower == "res" {
        return true;
    }
    let tail = lower.rsplit(['.', ':']).next().unwrap_or(lower);
    tail == "res" || tail == "skill_res" || tail.ends_with("_res")
}

/// Validation failure returned by [`validate_maya_build`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MayaBuildValidationError {
    ActionSkillLocked,
    ExceedsMaxRank {
        skill: MayaSkillId,
        rank: u8,
        max_rank: u8,
    },
    TierLocked {
        skill: MayaSkillId,
        branch: MayaSkillBranch,
        tier: u8,
        required_points: u32,
        lower_tier_points: u32,
    },
}

/// Returns `true` when `tier` (`0..=5`) of a Maya branch is unlocked (`phaselock_unlocked` AND at
/// least `tier * 5` points invested in lower tiers of that branch).
pub const fn is_maya_tier_unlocked(
    phaselock_unlocked: bool,
    branch_points_in_lower_tiers: u32,
    tier: u8,
) -> bool {
    phaselock_unlocked && branch_points_in_lower_tiers >= (tier as u32) * MAYA_TIER_UNLOCK_STEP
}

/// Validates a Maya skill-point investment against `Phaselock` unlock, per-skill max rank (`5` or
/// `1` for game-changers/capstones), and the 5-point cumulative per-tier gate per branch.
pub fn validate_maya_build(
    phaselock_unlocked: bool,
    ranks: &[(MayaSkillId, u8)],
) -> Result<(), MayaBuildValidationError> {
    let mut tier_points = [[0u32; 6]; 3];
    let mut per_skill = [0u8; MayaSkillId::COUNT];

    for &(skill, rank) in ranks {
        if rank == 0 {
            continue;
        }
        if !phaselock_unlocked {
            return Err(MayaBuildValidationError::ActionSkillLocked);
        }
        let spec = skill.spec();
        let total = per_skill[skill.index()].saturating_add(rank);
        if total > spec.max_rank {
            return Err(MayaBuildValidationError::ExceedsMaxRank {
                skill,
                rank: total,
                max_rank: spec.max_rank,
            });
        }
        per_skill[skill.index()] = total;
        tier_points[spec.branch.index()][usize::from(spec.tier)] += u32::from(rank);
    }

    for skill in MayaSkillId::ALL {
        let rank = per_skill[skill.index()];
        if rank == 0 {
            continue;
        }
        let spec = skill.spec();
        if spec.tier == 0 {
            continue;
        }
        let lower_pts: u32 = tier_points[spec.branch.index()][..usize::from(spec.tier)]
            .iter()
            .copied()
            .sum();
        let req = spec.required_branch_points();
        if lower_pts < req {
            return Err(MayaBuildValidationError::TierLocked {
                skill,
                branch: spec.branch,
                tier: spec.tier,
                required_points: req,
                lower_tier_points: lower_pts,
            });
        }
    }

    Ok(())
}

/// Returns BL2's kill-skill duration (`7 / 8 / 9 / 10 s` for 1..=4 players;
/// `GD_Globals.General.Globals.KillSkillDurationsPerPlayers`, `NATIVE_SKILL_BEHAVIOURS.md` section 3.1; `UNVERIFIED`).
pub const fn kill_skill_duration_for_players(num_players: u8) -> f32 {
    match num_players {
        0 | 1 => 7.0,
        2 => 8.0,
        3 => 9.0,
        _ => 10.0,
    }
}

/// `Init_PlayerSkillDamage = 8 * 1.13^L` (`NATIVE_SKILL_BEHAVIOURS.md` section 0.1; `UNVERIFIED` beyond L8).
pub fn player_skill_damage(player_level: u8) -> f32 {
    let lvl = f64::from(player_level.clamp(1, MAX_PLAYER_LEVEL));
    let raw = 8.0 * pow_f64(LEVEL_SCALING_BASE, lvl);
    if raw.is_finite() {
        (raw as f32).clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
    } else {
        MAX_ACTION_SKILL_DAMAGE
    }
}

/// `Init_PlayerSkillStatusEffectDamage = 1 * 1.13^L` (`NATIVE_SKILL_BEHAVIOURS.md` section 0.1; `UNVERIFIED`).
pub fn player_skill_status_damage(player_level: u8) -> f32 {
    let lvl = f64::from(player_level.clamp(1, MAX_PLAYER_LEVEL));
    let raw = pow_f64(LEVEL_SCALING_BASE, lvl);
    if raw.is_finite() {
        (raw as f32).clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
    } else {
        MAX_ACTION_SKILL_DAMAGE
    }
}

/// `Init_PlayerMeleeDamage = 2.5 * (8 * 1.13^L + InstigatedMeleeDamageAddedBuff)`
/// (`NATIVE_SKILL_BEHAVIOURS.md` section 0.1; `UNVERIFIED`).
pub fn player_melee_damage(player_level: u8, melee_added_buff: f32) -> f32 {
    let buff = f64::from(sanitize_f32(melee_added_buff, 0.0).max(0.0));
    let lvl = f64::from(player_level.clamp(1, MAX_PLAYER_LEVEL));
    let raw = 2.5 * (8.0 * pow_f64(LEVEL_SCALING_BASE, lvl) + buff);
    if raw.is_finite() {
        (raw as f32).clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
    } else {
        MAX_ACTION_SKILL_DAMAGE
    }
}

/// `Init_ProjectileDamage = max(6, 8 * 1.13^L)` (`NATIVE_SKILL_BEHAVIOURS.md` section 0.1; `UNVERIFIED`).
pub fn projectile_damage(level: u8) -> f32 {
    player_skill_damage(level).max(6.0)
}

/// Live combat condition snapshot passed to context-aware Maya skill queries (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MayaCombatContext {
    pub phaselock_active: bool,
    pub kill_skill_active: bool,
    pub shield_current: f32,
    pub shield_max: f32,
    pub health_current: f32,
    pub health_max: f32,
    pub in_ffyl: bool,
    /// Target's current health fraction in `0.0..=1.0` (used by `Reaper`'s `> 0.50` gate).
    pub target_health_fraction: f32,
    pub on_foot: bool,
}

impl Default for MayaCombatContext {
    fn default() -> Self {
        Self {
            phaselock_active: false,
            kill_skill_active: false,
            shield_current: 1.0,
            shield_max: 1.0,
            health_current: 1.0,
            health_max: 1.0,
            in_ffyl: false,
            target_health_fraction: 1.0,
            on_foot: true,
        }
    }
}

/// Typed `Kinetic Reflection` active state during Maya's kill-skill window (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KineticReflectionPayload {
    pub active: bool,
    pub reflect_chance: f32,
    pub incoming_damage_scale: f32,
    pub reflected_damage_scale: f32,
    pub reflect_radius_uu: f32,
    pub speed_scale: f32,
}

/// Typed `Converge` Phaselock singularity pull payload (`NATIVE_SKILL_BEHAVIOURS.md` section 1.1; `UNVERIFIED` pull physics).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConvergePayload {
    pub delay_sec: f32,
    pub radius_uu: f32,
    pub pull_momentum: f32,
    pub damage: f32,
    pub with_thoughtlock: bool,
}

/// Typed `Helios` Phaselock fire nova payload (`NATIVE_SKILL_BEHAVIOURS.md` section 1.7; L8 live-corrected damage, `UNVERIFIED` beyond L8).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeliosPayload {
    pub delay_sec: f32,
    pub radius_uu: f32,
    pub fire_damage: f32,
    pub status_damage: f32,
    pub status_chance: f32,
}

/// Typed `Ruin` multi-elemental Phaselock payload (`NATIVE_SKILL_BEHAVIOURS.md` section 1.2).
///
/// Ruin's behavior graph pulses Slag (`+1 s`), Shock (`+2 s`), and Corrosive (`+3 s`) at `1.0 * PlayerSkillDamage`
/// (live-confirmed at L8). When `Helios` is also trained on the same Cataclysm build, `fire_damage` carries the
/// companion `+0.75 s` Incendiary burst so callers receive the full Slag+Shock+Corrosive+Fire combo cleanly (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RuinPayload {
    pub radius_uu: f32,
    pub pulse_delays_sec: [f32; 3],
    pub slag_damage: f32,
    pub shock_damage: f32,
    pub corrosive_damage: f32,
    pub fire_damage: f32,
    pub status_damage: f32,
    pub status_chance: f32,
}

impl RuinPayload {
    /// True when the companion `Helios` fire nova is also active alongside Ruin's Slag/Shock/Corrosive pulses.
    pub fn includes_fire(&self) -> bool {
        self.fire_damage > 0.0
    }

    /// Returns the active elemental channels applied by this payload in deterministic order.
    pub fn elements(&self) -> Vec<MayaElement> {
        let mut out = vec![
            MayaElement::Slag,
            MayaElement::Shock,
            MayaElement::Corrosive,
        ];
        if self.includes_fire() {
            out.push(MayaElement::Fire);
        }
        out
    }
}

/// Typed `Cloud Kill` corrosive cloud specification (`NATIVE_SKILL_BEHAVIOURS.md` section 4.2; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CloudKillPayload {
    pub radius_uu: f32,
    pub duration_sec: f32,
    pub tick_interval_sec: f32,
    pub cooldown_sec: f32,
    pub damage_per_tick: f32,
}

/// Typed `Sub-Sequence` Phaselock re-lock specification (`NATIVE_SKILL_BEHAVIOURS.md` section 1.5; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubSequencePayload {
    pub trigger_chance: f32,
    pub orb_speed_uu_s: f32,
    pub homing_radius_uu: f32,
}

/// Typed `Sweet Release` life-orb burst payload (`NATIVE_SKILL_BEHAVIOURS.md` section 2.1; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweetReleasePayload {
    pub orb_count: u8,
    pub heal_per_orb: f32,
    pub total_potential_heal: f32,
    pub orb_speed_uu_s: f32,
    pub lifespan_sec: f32,
    pub search_radius_uu: f32,
}

/// Typed `Recompense` health-damage reflection payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.5; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecompensePayload {
    pub reflect_chance: f32,
    pub reflect_damage: f32,
}

/// Typed `Immolate` FFYL bonus fire-damage payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.4; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImmolatePayload {
    pub bonus_fire_damage: f32,
    pub status_damage: f32,
}

/// Typed `Backdraft` melee incendiary strike payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdraftMeleePayload {
    pub fire_damage: f32,
    pub status_damage: f32,
    pub status_chance: f32,
}

/// Typed `Backdraft` shield-depleted incendiary nova payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdraftNovaPayload {
    pub radius_uu: f32,
    pub fire_damage: f32,
    pub status_damage: f32,
    pub status_chance: f32,
}

/// Typed `Blight Phoenix` corrosive + incendiary aura pulse (`NATIVE_SKILL_BEHAVIOURS.md` section 3.5; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlightPhoenixPulse {
    pub radius_uu: f32,
    pub tick_interval_sec: f32,
    pub corrosive_damage: f32,
    pub incendiary_damage: f32,
    pub status_damage: f32,
    pub status_chance: f32,
}

/// Typed `Scorn` melee-override slag orb payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScornPayload {
    pub cooldown_sec: f32,
    pub cast_delay_sec: f32,
    pub speed_uu_s: f32,
    pub lifespan_sec: f32,
    pub aura_dps: f32,
    pub explosion_radius_uu: f32,
    pub explosion_damage: f32,
    pub status_damage: f32,
    pub status_chance: f32,
}

/// Dedicated Wave 2 combat event channel emitted by Maya's 3-tree skill triggers without altering
/// [`ActionSkillEffectEvent`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum MayaCombatEvent {
    KillSkillsTriggered {
        duration_sec: f32,
    },
    KillSkillsExpired,
    SubSequenceRelock {
        previous_target_id: Option<u32>,
        new_target_id: u32,
        remaining_duration_sec: f32,
    },
    ThoughtlockCharmStarted {
        target_id: u32,
        threat_priority_bonus: f32,
    },
    ThoughtlockCharmEnded {
        target_id: u32,
    },
    ConvergeSingularity {
        target_id: u32,
        payload: ConvergePayload,
    },
    HeliosFireNova {
        target_id: u32,
        payload: HeliosPayload,
    },
    RuinElementalCombo {
        target_id: u32,
        payload: RuinPayload,
    },
    SweetReleaseOrbs {
        payload: SweetReleasePayload,
    },
    ResReviveAlly {
        ally_id: u32,
    },
    ScornOrbLaunched {
        origin: [f32; 3],
        forward: [f32; 3],
        payload: ScornPayload,
    },
    BackdraftMeleeFire {
        target_id: u32,
        payload: BackdraftMeleePayload,
    },
    BackdraftShieldNova {
        origin: [f32; 3],
        payload: BackdraftNovaPayload,
    },
    BlightPhoenixAoE {
        origin: [f32; 3],
        payload: BlightPhoenixPulse,
    },
    RecompenseReflected {
        attacker_id: u32,
        damage: f32,
    },
    LifeTapHeal {
        amount: f32,
    },
    ImmolateBonusFire {
        target_id: u32,
        payload: ImmolatePayload,
    },
    InertiaShieldRegen {
        amount: f32,
    },
}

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
    /// Always-active fractional melee damage bonus (e.g. Mind's Eye `+6%/rank`; `UNVERIFIED`).
    pub melee_damage_bonus: f32,
    /// Always-active fractional maximum health bonus (e.g. Restoration `+3%/rank`; `UNVERIFIED`).
    pub max_health_bonus: f32,
    /// Fraction of attack damage converted to ally healing (Restoration `6%/rank`; `UNVERIFIED`).
    pub restoration_ally_heal_pct: f32,
    /// Additive Phaselock cooldown adjustment in seconds (Thoughtlock `+3.0 s` before Quicken; `UNVERIFIED`).
    pub phaselock_cooldown_add_sec: f32,
    /// Fraction of **missing** health regenerated per second (Sustenance `0.4%/rank`; `UNVERIFIED`).
    pub sustenance_missing_hp_regen_pct: f32,
    /// Kill-skill fractional max-shield regeneration per second (Inertia `0.8%/rank`; `UNVERIFIED`).
    pub kill_skill_shield_regen_pct: f32,
    /// Kill-skill fractional reload speed bonus (Inertia `+10%/rank`; `UNVERIFIED`).
    pub kill_skill_reload_speed_bonus: f32,
    /// Kill-skill incoming bullet damage reduction fraction (Kinetic Reflection `10%/rank`; `UNVERIFIED`).
    pub kinetic_reflection_damage_reduction_pct: f32,
    /// Kill-skill reflected bullet damage scale (Kinetic Reflection `20%/rank`; `UNVERIFIED`).
    pub kinetic_reflection_reflect_damage_scale: f32,
    /// Kill-skill damage-to-health conversion fraction (Life Tap `1.2%/rank`; `UNVERIFIED`).
    pub life_tap_lifesteal_pct: f32,
    /// FFYL-gated bonus Incendiary damage fraction on bullet/rocket hits (Immolate `10%/rank`; `UNVERIFIED`).
    pub immolate_ffyl_fire_bonus_pct: f32,
    /// >50%-target-HP-gated gun damage bonus (Reaper `+8%/rank`; `UNVERIFIED`).
    pub reaper_over_half_hp_gun_damage_bonus: f32,
    /// Effective rank (`invested + class_mod_bonus`) of Thoughtlock (`0` if untrained; `UNVERIFIED`).
    pub thoughtlock_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Sub-Sequence (`0` if untrained; `UNVERIFIED`).
    pub sub_sequence_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Sweet Release (`0` if untrained; `UNVERIFIED`).
    pub sweet_release_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Recompense (`0` if untrained; `UNVERIFIED`).
    pub recompense_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Res (`0` if untrained; `UNVERIFIED`).
    pub res_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Scorn (`0` if untrained; `UNVERIFIED`).
    pub scorn_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Backdraft (`0` if untrained; `UNVERIFIED`).
    pub backdraft_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Blight Phoenix (`0` if untrained; `UNVERIFIED`).
    pub blight_phoenix_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Kinetic Reflection (`0` if untrained; `UNVERIFIED`).
    pub kinetic_reflection_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Inertia (`0` if untrained; `UNVERIFIED`).
    pub inertia_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Life Tap (`0` if untrained; `UNVERIFIED`).
    pub life_tap_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Immolate (`0` if untrained; `UNVERIFIED`).
    pub immolate_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Reaper (`0` if untrained; `UNVERIFIED`).
    pub reaper_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Sustenance (`0` if untrained; `UNVERIFIED`).
    pub sustenance_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) of Restoration (`0` if untrained; `UNVERIFIED`).
    pub restoration_rank: u8,
    /// Effective rank (`invested + class_mod_bonus`) indexed by [`MayaSkillId::index`] across all 30 skills.
    pub skill_ranks: [u8; MayaSkillId::COUNT],
    /// Source [`MayaSkillTreeState::revision`] snapshot that produced these modifiers.
    pub revision: u64,
}

/// Maximum base invested skill rank before Class Mod bonuses (`0..=5`; **UNVERIFIED** host cap).
pub const MAX_BASE_SKILL_RANK: u8 = 5;

/// Maximum Class Mod (`COM`) skill-rank bonus (`+0..=+6`; **UNVERIFIED** host cap).
pub const MAX_COM_SKILL_BONUS: u8 = 6;

/// Maximum effective skill rank after Class Mod `+Skill` bonuses (standard `5/5` invested +
/// `+6` Blue Class Mod = `11/5`; **UNVERIFIED** host cap).
pub const MAX_BOOSTED_SKILL_RANK: u8 = 11;

/// Maximum buffered [`MayaCombatEvent`] items retained by [`ActionSkillRuntime`] when callers do not
/// drain events every frame (prevents unbounded queue growth; **UNVERIFIED** host guardrail).
const MAX_PENDING_MAYA_EVENTS: usize = 64;

/// Maximum effective rank permitted for `skill` (`1` for one-point game-changers/capstones,
/// [`MAX_BOOSTED_SKILL_RANK`] = `11` for 5-rank skills; **UNVERIFIED** host cap).
pub const fn max_effective_rank_for_skill(skill: MayaSkillId) -> u8 {
    if skill.spec().is_one_point_skill() {
        1
    } else {
        MAX_BOOSTED_SKILL_RANK
    }
}

/// Computes an effective skill rank in `0..=11` from `base_rank` (`0..=5`) and `com_bonus` (`0..=6`).
///
/// Enforces the Borderlands 2 Class Mod gating rule (**UNVERIFIED** in live repo records): a Class Mod bonus
/// applies **only** when `base_rank >= 1`. When `base_rank == 0`, returns `0` regardless of `com_bonus`.
pub const fn effective_skill_rank_with_com(base_rank: u8, com_bonus: u8) -> u8 {
    if base_rank == 0 {
        return 0;
    }
    let clamped_base = if base_rank > MAX_BASE_SKILL_RANK {
        MAX_BASE_SKILL_RANK
    } else {
        base_rank
    };
    let clamped_bonus = if com_bonus > MAX_COM_SKILL_BONUS {
        MAX_COM_SKILL_BONUS
    } else {
        com_bonus
    };
    let sum = clamped_base.saturating_add(clamped_bonus);
    if sum > MAX_BOOSTED_SKILL_RANK {
        MAX_BOOSTED_SKILL_RANK
    } else {
        sum
    }
}

/// Computes a clamped effective rank in `0..=11` for a specific [`MayaSkillId`], capping `base_rank` at
/// `skill.spec().max_rank` (`1` for one-point game-changers/capstones, `5` for standard skills) and applying
/// `com_bonus` (`0..=6`) **only** when `base_rank >= 1` (**UNVERIFIED** host cap).
pub fn clamp_maya_skill_rank_with_com(skill: MayaSkillId, base_rank: u8, com_bonus: u8) -> u8 {
    if base_rank == 0 {
        return 0;
    }
    let capped_base = base_rank.min(skill.spec().max_rank).min(MAX_BASE_SKILL_RANK);
    let capped_bonus = com_bonus.min(MAX_COM_SKILL_BONUS);
    capped_base
        .saturating_add(capped_bonus)
        .min(MAX_BOOSTED_SKILL_RANK)
}

/// Canonical alias for [`LiveMayaSkillModifiers`] used by host gameplay & Skills UI sync callers.
pub type SkillEffectModifiers = LiveMayaSkillModifiers;

impl LiveMayaSkillModifiers {
    /// Computes live Maya skill modifiers strictly from `tree`'s trained nodes (`node.rank >= 1`),
    /// Class Mod rank bonuses (`tree.skill_bonus(&node.id)`), and per-grade `stats_by_grade` lines.
    ///
    /// Untrained skills (`rank == 0`) contribute nothing even when boosted by a Class Mod, matching
    /// Borderlands 2's Class Mod rule (`skills_movie.rs`). Effective rank is capped at
    /// [`MAX_BOOSTED_SKILL_RANK`] (`11/5`; **UNVERIFIED** host cap).
    pub fn from_skill_tree(tree: &MayaSkillTreeState) -> Self {
        let mut out = Self {
            phaselock_unlocked: tree.action_skill_unlocked(),
            revision: tree.revision(),
            ..Self::default()
        };

        for (branch_idx, branch) in tree.branches().iter().enumerate() {
            for node in &branch.nodes {
                if node.rank == 0 {
                    continue;
                }
                let bonus = tree.skill_bonus(&node.id);
                let id_lower = node.id.to_ascii_lowercase();
                let name_lower = node.name.to_ascii_lowercase();
                let recognized = MayaSkillId::from_node_id_or_name(&node.id, &node.name).or_else(|| {
                    if node.stats_by_grade.is_empty()
                        && is_maya_fallback_slot(branch_idx, &branch.name, &id_lower)
                    {
                        let maya_branch = MayaSkillBranch::from_index(branch_idx)?;
                        let tier = u8::try_from(node.tier).ok()?;
                        let col = u8::try_from(node.column).ok()?;
                        MayaSkillId::from_branch_tier_col(maya_branch, tier, col)
                    } else {
                        None
                    }
                });
                let effective_rank_u8 = match recognized {
                    Some(skill_id) => clamp_maya_skill_rank_with_com(skill_id, node.rank, bonus)
                        .min(max_effective_rank_for_skill(skill_id)),
                    None => effective_skill_rank_with_com(node.rank, bonus),
                };
                let effective_grade = usize::from(effective_rank_u8);
                if let Some(skill_id) = recognized {
                    out.record_skill_rank(skill_id, effective_rank_u8);
                }

                let is_wreck = recognized == Some(MayaSkillId::Wreck)
                    || has_keyword(&id_lower, &name_lower, "wreck");
                let is_elated = recognized == Some(MayaSkillId::Elated)
                    || has_keyword(&id_lower, &name_lower, "elated");
                let is_sweet_release = recognized == Some(MayaSkillId::SweetRelease)
                    || has_keyword(&id_lower, &name_lower, "sweetrelease")
                    || has_keyword(&id_lower, &name_lower, "sweet release")
                    || has_keyword(&id_lower, &name_lower, "sweet_release");
                let is_kill_skill = node.is_kill_skill
                    || recognized.is_some_and(|s| s.spec().is_kill_skill());
                let is_sustenance = recognized == Some(MayaSkillId::Sustenance);
                let is_reaper = recognized == Some(MayaSkillId::Reaper);
                let is_immolate = recognized == Some(MayaSkillId::Immolate);
                let is_thoughtlock = recognized == Some(MayaSkillId::Thoughtlock);

                let lines = lines_for_effective_grade(&node.stats_by_grade, effective_grade);
                if lines.is_empty() {
                    if let Some(skill_id) = recognized {
                        apply_clean_room_skill_curve(&mut out, skill_id, effective_rank_u8);
                    }
                } else {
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
                            is_kill_skill,
                            is_sustenance,
                            is_reaper,
                            is_immolate,
                            is_thoughtlock,
                        );
                    }
                }
            }
        }

        out.sanitize_fields();
        out
    }

    /// Synchronizes `self` from `tree` via [`Self::from_skill_tree`], returning `true` when any
    /// modifier, rank, unlock state, or tree revision changed (`UNVERIFIED` host sync helper).
    pub fn sync_from_tree(&mut self, tree: &MayaSkillTreeState) -> bool {
        let next = Self::from_skill_tree(tree);
        if *self != next {
            *self = next;
            true
        } else {
            false
        }
    }

    /// Returns `true` when all skill bonuses are `0.0`, `Phaselock` is locked, and every effective
    /// skill rank is `0` (clean initial / post-respec state).
    pub fn is_neutral(&self) -> bool {
        !self.phaselock_unlocked
            && self.skill_ranks == [0u8; MayaSkillId::COUNT]
            && self.shield_capacity_bonus == 0.0
            && self.shield_recharge_delay_bonus == 0.0
            && self.shield_recharge_rate_bonus == 0.0
            && self.gun_damage_bonus == 0.0
            && self.wreck_gun_damage_bonus == 0.0
            && self.fire_rate_bonus == 0.0
            && self.wreck_fire_rate_bonus == 0.0
            && self.projectile_speed_bonus == 0.0
            && self.reload_speed_bonus == 0.0
            && self.mag_size_bonus == 0.0
            && self.crit_damage_bonus == 0.0
            && self.elemental_chance_bonus == 0.0
            && self.phaselock_duration_add_sec == 0.0
            && self.phaselock_cooldown_add_sec == 0.0
            && self.cooldown_rate_bonus == 0.0
            && self.phaselock_health_regen_pct == 0.0
            && self.passive_health_regen_pct == 0.0
            && self.phaselock_kill_heal_pct == 0.0
            && self.move_speed_bonus == 0.0
            && self.melee_damage_bonus == 0.0
            && self.max_health_bonus == 0.0
            && self.restoration_ally_heal_pct == 0.0
            && self.sustenance_missing_hp_regen_pct == 0.0
            && self.kill_skill_shield_regen_pct == 0.0
            && self.kill_skill_reload_speed_bonus == 0.0
            && self.kinetic_reflection_damage_reduction_pct == 0.0
            && self.kinetic_reflection_reflect_damage_scale == 0.0
            && self.life_tap_lifesteal_pct == 0.0
            && self.immolate_ffyl_fire_bonus_pct == 0.0
            && self.reaper_over_half_hp_gun_damage_bonus == 0.0
            && self.helios_rank == 0
            && self.ruin_rank == 0
            && self.converge_rank == 0
            && self.cloud_kill_rank == 0
            && self.chain_reaction_rank == 0
            && self.thoughtlock_rank == 0
            && self.sub_sequence_rank == 0
            && self.sweet_release_rank == 0
            && self.recompense_rank == 0
            && self.res_rank == 0
            && self.scorn_rank == 0
            && self.backdraft_rank == 0
            && self.blight_phoenix_rank == 0
            && self.kinetic_reflection_rank == 0
            && self.inertia_rank == 0
            && self.life_tap_rank == 0
            && self.immolate_rank == 0
            && self.reaper_rank == 0
            && self.sustenance_rank == 0
            && self.restoration_rank == 0
    }

    /// Builds [`LiveMayaSkillModifiers`] directly from explicit `(MayaSkillId, effective_rank)` pairs
    /// using the documented clean-room BL2 per-rank curves across all 30 Motion/Harmony/Cataclysm
    /// skills (`UNVERIFIED` except live-confirmed Ward/Fleet/Mind's Eye/Accelerate/Foresight rules).
    ///
    /// Untrained entries (`rank == 0`) are ignored cleanly.
    pub fn from_maya_ranks(phaselock_unlocked: bool, ranks: &[(MayaSkillId, u8)]) -> Self {
        let mut out = Self {
            phaselock_unlocked,
            ..Self::default()
        };
        for &(skill, rank) in ranks {
            if rank == 0 {
                continue;
            }
            let cap = max_effective_rank_for_skill(skill);
            let prev = out.effective_rank(skill).min(cap);
            let next = prev.saturating_add(rank.min(cap)).min(cap);
            let delta = next.saturating_sub(prev);
            if delta == 0 {
                continue;
            }
            out.record_skill_rank(skill, next);
            apply_clean_room_skill_curve(&mut out, skill, delta);
        }
        out.sanitize_fields();
        out
    }

    /// Builds [`LiveMayaSkillModifiers`] from invested `(MayaSkillId, base_rank)` pairs and
    /// equipped Class Mod `(skill_name_or_id, +bonus)` entries (`UNVERIFIED` host cap).
    ///
    /// Enforces Borderlands 2's Class Mod rule: a Class Mod's `+N` bonus applies **only** when
    /// `base_rank >= 1` skill points are invested in that skill, boosting effective rank cleanly
    /// up to [`MAX_BOOSTED_SKILL_RANK`] (`11/5`).
    pub fn from_maya_ranks_with_bonuses(
        phaselock_unlocked: bool,
        ranks: &[(MayaSkillId, u8)],
        class_mod_bonuses: &[(String, u8)],
    ) -> Self {
        if class_mod_bonuses.is_empty() {
            return Self::from_maya_ranks(phaselock_unlocked, ranks);
        }
        let mut out = Self {
            phaselock_unlocked,
            ..Self::default()
        };
        for &(skill, base_rank) in ranks {
            if base_rank == 0 {
                continue;
            }
            let bonus: u8 = class_mod_bonuses
                .iter()
                .filter(|(label, b)| {
                    *b > 0 && MayaSkillId::from_node_id_or_name(label, label) == Some(skill)
                })
                .map(|(_, b)| *b)
                .fold(0u8, u8::saturating_add);
            // Backward-compatible with existing `#1368` / `wave15b` Class Mod contract:
            // base_rank >= 1 enables COM bonus and clamps combined effective rank to `0..=11`.
            let effective_rank = effective_skill_rank_with_com(base_rank, bonus);
            let prev = out.effective_rank(skill).min(MAX_BOOSTED_SKILL_RANK);
            let next = prev.saturating_add(effective_rank).min(MAX_BOOSTED_SKILL_RANK);
            let delta = next.saturating_sub(prev);
            if delta == 0 {
                continue;
            }
            out.record_skill_rank_capped(skill, next, MAX_BOOSTED_SKILL_RANK);
            apply_clean_room_skill_curve(&mut out, skill, delta);
        }
        out.sanitize_fields();
        out
    }

    fn record_skill_rank(&mut self, skill: MayaSkillId, effective_rank: u8) {
        self.record_skill_rank_capped(skill, effective_rank, max_effective_rank_for_skill(skill));
    }

    fn record_skill_rank_capped(&mut self, skill: MayaSkillId, effective_rank: u8, cap: u8) {
        let clamped = effective_rank.min(cap);
        let slot = &mut self.skill_ranks[skill.index()];
        *slot = (*slot).max(clamped).min(cap);
        match skill {
            MayaSkillId::Helios => {
                self.helios_rank = self.helios_rank.max(clamped).min(cap);
            }
            MayaSkillId::Ruin => {
                self.ruin_rank = self.ruin_rank.max(clamped).min(cap);
            }
            MayaSkillId::Converge => {
                self.converge_rank = self.converge_rank.max(clamped).min(cap);
            }
            MayaSkillId::CloudKill => {
                self.cloud_kill_rank = self.cloud_kill_rank.max(clamped).min(cap);
            }
            MayaSkillId::ChainReaction => {
                self.chain_reaction_rank = self.chain_reaction_rank.max(clamped).min(cap);
            }
            MayaSkillId::Thoughtlock => {
                self.thoughtlock_rank = self.thoughtlock_rank.max(clamped).min(cap);
            }
            MayaSkillId::SubSequence => {
                self.sub_sequence_rank = self.sub_sequence_rank.max(clamped).min(cap);
            }
            MayaSkillId::SweetRelease => {
                self.sweet_release_rank = self.sweet_release_rank.max(clamped).min(cap);
            }
            MayaSkillId::Recompense => {
                self.recompense_rank = self.recompense_rank.max(clamped).min(cap);
            }
            MayaSkillId::Res => {
                self.res_rank = self.res_rank.max(clamped).min(cap);
            }
            MayaSkillId::Scorn => {
                self.scorn_rank = self.scorn_rank.max(clamped).min(cap);
            }
            MayaSkillId::Backdraft => {
                self.backdraft_rank = self.backdraft_rank.max(clamped).min(cap);
            }
            MayaSkillId::BlightPhoenix => {
                self.blight_phoenix_rank = self.blight_phoenix_rank.max(clamped).min(cap);
            }
            MayaSkillId::KineticReflection => {
                self.kinetic_reflection_rank = self.kinetic_reflection_rank.max(clamped).min(cap);
            }
            MayaSkillId::Inertia => {
                self.inertia_rank = self.inertia_rank.max(clamped).min(cap);
            }
            MayaSkillId::LifeTap => {
                self.life_tap_rank = self.life_tap_rank.max(clamped).min(cap);
            }
            MayaSkillId::Immolate => {
                self.immolate_rank = self.immolate_rank.max(clamped).min(cap);
            }
            MayaSkillId::Reaper => {
                self.reaper_rank = self.reaper_rank.max(clamped).min(cap);
            }
            MayaSkillId::Sustenance => {
                self.sustenance_rank = self.sustenance_rank.max(clamped).min(cap);
            }
            MayaSkillId::Restoration => {
                self.restoration_rank = self.restoration_rank.max(clamped).min(cap);
            }
            _ => {}
        }
    }

    /// Returns the effective rank (`invested + class_mod_bonus`) recorded for `skill` (`0` if untrained,
    /// clamped to [`MAX_BOOSTED_SKILL_RANK`] = `11`).
    pub fn effective_rank(&self, skill: MayaSkillId) -> u8 {
        let from_table = self.skill_ranks[skill.index()];
        let from_named = match skill {
            MayaSkillId::Helios => self.helios_rank,
            MayaSkillId::Ruin => self.ruin_rank,
            MayaSkillId::Converge => self.converge_rank,
            MayaSkillId::CloudKill => self.cloud_kill_rank,
            MayaSkillId::ChainReaction => self.chain_reaction_rank,
            MayaSkillId::Thoughtlock => self.thoughtlock_rank,
            MayaSkillId::SubSequence => self.sub_sequence_rank,
            MayaSkillId::SweetRelease => self.sweet_release_rank,
            MayaSkillId::Recompense => self.recompense_rank,
            MayaSkillId::Res => self.res_rank,
            MayaSkillId::Scorn => self.scorn_rank,
            MayaSkillId::Backdraft => self.backdraft_rank,
            MayaSkillId::BlightPhoenix => self.blight_phoenix_rank,
            MayaSkillId::KineticReflection => self.kinetic_reflection_rank,
            MayaSkillId::Inertia => self.inertia_rank,
            MayaSkillId::LifeTap => self.life_tap_rank,
            MayaSkillId::Immolate => self.immolate_rank,
            MayaSkillId::Reaper => self.reaper_rank,
            MayaSkillId::Sustenance => self.sustenance_rank,
            MayaSkillId::Restoration => self.restoration_rank,
            _ => 0,
        };
        from_table.max(from_named).min(MAX_BOOSTED_SKILL_RANK)
    }

    /// True if Maya has invested in at least one kill skill (`Kinetic Reflection`, `Inertia`,
    /// `Life Tap`, or `Blight Phoenix`).
    pub fn has_any_kill_skill(&self) -> bool {
        self.effective_rank(MayaSkillId::KineticReflection) > 0
            || self.effective_rank(MayaSkillId::Inertia) > 0
            || self.effective_rank(MayaSkillId::LifeTap) > 0
            || self.effective_rank(MayaSkillId::BlightPhoenix) > 0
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

    /// Context-aware weapon modifiers combining always-active skills (`Accelerate`, `Foresight`,
    /// `Flicker`, `Mind's Eye`), Phaselock-gated `Wreck`, `>50%` target-HP-gated `Reaper`, and
    /// kill-skill-gated `Inertia` reload speed (`UNVERIFIED` host projection).
    pub fn to_weapon_modifiers_with_context(&self, ctx: MayaCombatContext) -> WeaponSkillModifiers {
        let mut out = self.to_weapon_modifiers(ctx.phaselock_active);
        let reaper_bonus = self.active_reaper_gun_damage_bonus(ctx.target_health_fraction);
        if reaper_bonus > 0.0 {
            out.gun_damage_mult = (out.gun_damage_mult + reaper_bonus)
                .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER);
        }
        if ctx.kill_skill_active {
            let inertia_reload = sanitize_f32(self.kill_skill_reload_speed_bonus, 0.0).clamp(0.0, 9.0);
            if inertia_reload > 0.0 {
                out.reload_speed_mult = (out.reload_speed_mult + inertia_reload)
                    .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER);
            }
        }
        out.sanitized()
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

    /// Computes effective Phaselock cooldown using `(base_cooldown + phaselock_cooldown_add_sec) / (1.0 + cooldown_rate_bonus.max(0.0))`
    /// (Thoughtlock `+3 s` `PostAdd` + Quicken cooldown-rate divisor; **UNVERIFIED**).
    pub fn phaselock_cooldown(&self, base_cooldown: f32) -> f32 {
        let base = if base_cooldown.is_finite() && base_cooldown > 0.0 {
            base_cooldown
        } else {
            crate::loadout::PHASELOCK_COOLDOWN_SECONDS
        };
        let add = sanitize_f32(self.phaselock_cooldown_add_sec, 0.0).clamp(-base * 0.5, 60.0);
        let adjusted_base = (base + add).clamp(MIN_PHASELOCK_COOLDOWN_SEC, MAX_PHASELOCK_COOLDOWN_SEC);
        let rate = sanitize_f32(self.cooldown_rate_bonus, 0.0).clamp(0.0, MAX_STAT_MULTIPLIER);
        let raw = adjusted_base / (1.0 + rate);
        if raw.is_finite() {
            raw.clamp(MIN_PHASELOCK_COOLDOWN_SEC, MAX_PHASELOCK_COOLDOWN_SEC)
        } else {
            adjusted_base.clamp(MIN_PHASELOCK_COOLDOWN_SEC, MAX_PHASELOCK_COOLDOWN_SEC)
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
        if self.effective_rank(MayaSkillId::Converge) == 0 {
            0.0
        } else {
            CONVERGE_PULL_RADIUS_UU
        }
    }

    /// Level-scaled corrosive damage-per-second for Maya's Cloud Kill acid cloud (`0.0` when
    /// `cloud_kill_rank == 0`; **UNVERIFIED** host stand-in using `1.13^(level - 1)` scaling).
    pub fn cloud_kill_dps(&self, player_level: u8) -> f32 {
        let rank = self.effective_rank(MayaSkillId::CloudKill);
        if rank == 0 {
            return 0.0;
        }
        let base_scaled = level_scaled_skill_damage(CLOUD_KILL_BASE_DPS, player_level);
        let rank_mult = 1.0 + 0.25 * f32::from(rank.saturating_sub(1));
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
        let rank = self.effective_rank(MayaSkillId::ChainReaction);
        if !phaselock_active || rank == 0 {
            return 0.0;
        }
        (f32::from(rank) * CHAIN_REACTION_CHANCE_PER_RANK)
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

    /// Multiplier applied to Maya's maximum health from `Restoration` (`>= 0.1`; `UNVERIFIED`).
    pub fn max_health_multiplier(&self) -> f32 {
        let bonus = sanitize_f32(self.max_health_bonus, 0.0);
        (1.0 + bonus).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Multiplier applied to Maya's melee damage from `Mind's Eye` (`>= 0.1`; `UNVERIFIED`).
    pub fn melee_damage_multiplier(&self) -> f32 {
        let bonus = sanitize_f32(self.melee_damage_bonus, 0.0);
        (1.0 + bonus).clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
    }

    /// Health restored to an allied player shot by Maya via `Restoration` (`0.06 * g * damage`; `UNVERIFIED`).
    pub fn restoration_ally_heal(&self, attack_damage: f32) -> f32 {
        if !attack_damage.is_finite() || attack_damage <= 0.0 {
            return 0.0;
        }
        let pct = sanitize_f32(self.restoration_ally_heal_pct, 0.0).clamp(0.0, 2.0);
        (attack_damage * pct).clamp(0.0, MAX_BASE_HEALTH)
    }

    /// Active `(gun_damage_bonus, fire_rate_bonus)` granted by `Wreck` ONLY while Phaselock is active (`UNVERIFIED`).
    pub fn active_wreck_bonuses(&self, phaselock_active: bool) -> (f32, f32) {
        if !phaselock_active {
            return (0.0, 0.0);
        }
        (
            sanitize_f32(self.wreck_gun_damage_bonus, 0.0).clamp(-0.9, 9.0),
            sanitize_f32(self.wreck_fire_rate_bonus, 0.0).clamp(-0.9, 9.0),
        )
    }

    /// Active health regeneration per second from `Elated` ONLY while Phaselock holds a target
    /// (`0.01 * g * max_health`; `NATIVE_SKILL_BEHAVIOURS.md` section 4.6; `UNVERIFIED`).
    pub fn active_elated_regen_per_sec(&self, phaselock_active: bool, max_health: f32) -> f32 {
        if !phaselock_active || !max_health.is_finite() || max_health <= 0.0 {
            return 0.0;
        }
        let pct = sanitize_f32(self.phaselock_health_regen_pct, 0.0).clamp(0.0, 1.0);
        (max_health.clamp(0.0, MAX_BASE_HEALTH) * pct).clamp(0.0, MAX_BASE_HEALTH)
    }

    /// Missing-health passive regeneration per second from `Sustenance`
    /// (`0.004 * g * (max_health - current_health).max(0.0)`; `NATIVE_SKILL_BEHAVIOURS.md` section 4.8; `UNVERIFIED`).
    pub fn active_sustenance_regen_per_sec(&self, current_health: f32, max_health: f32) -> f32 {
        if !current_health.is_finite() || !max_health.is_finite() || max_health <= 0.0 {
            return 0.0;
        }
        let missing = (max_health - current_health.max(0.0)).max(0.0).min(MAX_BASE_HEALTH);
        let pct = sanitize_f32(self.sustenance_missing_hp_regen_pct, 0.0).clamp(0.0, 1.0);
        (missing * pct).clamp(0.0, MAX_BASE_HEALTH)
    }

    /// Active `(shield_regen_per_sec, reload_speed_bonus)` from `Inertia` ONLY during the kill-skill window
    /// (`0.008 * g * max_shield`, `+0.10 * g`; `NATIVE_SKILL_BEHAVIOURS.md` section 3.3; `UNVERIFIED`).
    pub fn active_inertia_bonuses(&self, kill_skill_active: bool, max_shield: f32) -> (f32, f32) {
        if !kill_skill_active {
            return (0.0, 0.0);
        }
        let shield_regen = if max_shield.is_finite() && max_shield > 0.0 {
            let pct = sanitize_f32(self.kill_skill_shield_regen_pct, 0.0).clamp(0.0, 1.0);
            (max_shield.clamp(0.0, MAX_BASE_HEALTH) * pct).clamp(0.0, MAX_BASE_HEALTH)
        } else {
            0.0
        };
        let reload = sanitize_f32(self.kill_skill_reload_speed_bonus, 0.0).clamp(0.0, 9.0);
        (shield_regen, reload)
    }

    /// Active `Kinetic Reflection` deflection parameters during Maya's kill-skill window while on foot
    /// (`NATIVE_SKILL_BEHAVIOURS.md` section 3.2; `UNVERIFIED`).
    pub fn active_kinetic_reflection(
        &self,
        kill_skill_active: bool,
        on_foot: bool,
    ) -> KineticReflectionPayload {
        let rank = self.effective_rank(MayaSkillId::KineticReflection);
        if !kill_skill_active || !on_foot || rank == 0 {
            return KineticReflectionPayload {
                active: false,
                reflect_chance: 0.0,
                incoming_damage_scale: 1.0,
                reflected_damage_scale: 0.0,
                reflect_radius_uu: 0.0,
                speed_scale: 0.0,
            };
        }
        let dr = sanitize_f32(self.kinetic_reflection_damage_reduction_pct, 0.0).clamp(0.0, 1.0);
        let refl_scale = sanitize_f32(self.kinetic_reflection_reflect_damage_scale, 0.0).clamp(0.0, 4.0);
        KineticReflectionPayload {
            active: true,
            reflect_chance: 1.0,
            incoming_damage_scale: (1.0 - dr).clamp(0.0, 1.0),
            reflected_damage_scale: refl_scale,
            reflect_radius_uu: BULLET_REFLECTION_RADIUS_UU,
            speed_scale: BULLET_REFLECTION_SPEED_SCALE,
        }
    }

    /// Health restored by `Life Tap` from `damage_dealt` ONLY while Maya's kill-skill window is active
    /// (`0.012 * g * damage_dealt`; `NATIVE_SKILL_BEHAVIOURS.md` section 3.4; `UNVERIFIED`).
    pub fn active_life_tap_heal(&self, kill_skill_active: bool, damage_dealt: f32) -> f32 {
        if !kill_skill_active || !damage_dealt.is_finite() || damage_dealt <= 0.0 {
            return 0.0;
        }
        let pct = sanitize_f32(self.life_tap_lifesteal_pct, 0.0).clamp(0.0, 1.0);
        (damage_dealt * pct).clamp(0.0, MAX_BASE_HEALTH)
    }

    /// `Blight Phoenix` dual Corrosive + Incendiary AoE pulse active ONLY during the kill-skill window
    /// (`NATIVE_SKILL_BEHAVIOURS.md` section 3.5; `UNVERIFIED`).
    pub fn active_blight_phoenix_pulse(
        &self,
        kill_skill_active: bool,
        player_level: u8,
    ) -> Option<BlightPhoenixPulse> {
        let rank = self.effective_rank(MayaSkillId::BlightPhoenix);
        if !kill_skill_active || rank == 0 {
            return None;
        }
        let g = f32::from(rank);
        let melee = player_melee_damage(player_level, 0.0);
        let per_elem = (BLIGHT_PHOENIX_MELEE_SCALE_PER_RANK * g * melee).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        let status = (0.5 * g * player_skill_status_damage(player_level)).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(BlightPhoenixPulse {
            radius_uu: BLIGHT_PHOENIX_RADIUS_UU,
            tick_interval_sec: BLIGHT_PHOENIX_TICK_INTERVAL_SEC,
            corrosive_damage: per_elem,
            incendiary_damage: per_elem,
            status_damage: status,
            status_chance: BLIGHT_PHOENIX_STATUS_CHANCE,
        })
    }

    /// Bonus Incendiary damage from `Immolate` on a bullet/rocket hit ONLY while Maya is in Fight For
    /// Your Life (`in_ffyl == true`; `0.10 * g * hit_damage`; `NATIVE_SKILL_BEHAVIOURS.md` section 4.4; `UNVERIFIED`).
    pub fn active_immolate_bonus_damage(
        &self,
        in_ffyl: bool,
        hit_damage: f32,
        player_level: u8,
    ) -> Option<ImmolatePayload> {
        if !in_ffyl || !hit_damage.is_finite() || hit_damage <= 0.0 {
            return None;
        }
        let pct = sanitize_f32(self.immolate_ffyl_fire_bonus_pct, 0.0).clamp(0.0, 5.0);
        if pct <= 0.0 {
            return None;
        }
        let rank = self.effective_rank(MayaSkillId::Immolate).max(1);
        let bonus = (hit_damage * pct).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        let status = (f32::from(rank) * player_skill_status_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(ImmolatePayload {
            bonus_fire_damage: bonus,
            status_damage: status,
        })
    }

    /// Active gun damage bonus from `Reaper` ONLY against targets strictly above `50%` health
    /// (`target_health_fraction > 0.50`; `NATIVE_SKILL_BEHAVIOURS.md` section 4.7; `UNVERIFIED`).
    pub fn active_reaper_gun_damage_bonus(&self, target_health_fraction: f32) -> f32 {
        if target_health_fraction.is_finite() && target_health_fraction > REAPER_MIN_TARGET_HEALTH_FRAC {
            sanitize_f32(self.reaper_over_half_hp_gun_damage_bonus, 0.0).clamp(0.0, 9.0)
        } else {
            0.0
        }
    }

    /// `Sweet Release` life-orb payload spawned when a Phaselocked enemy dies
    /// (`g` orbs, each healing `15%` of missing health; `NATIVE_SKILL_BEHAVIOURS.md` section 2.1; `UNVERIFIED`).
    pub fn sweet_release_orb_payload(
        &self,
        current_health: f32,
        max_health: f32,
    ) -> Option<SweetReleasePayload> {
        let orbs = self.effective_rank(MayaSkillId::SweetRelease);
        if orbs == 0 || !current_health.is_finite() || !max_health.is_finite() || max_health <= 0.0 {
            return None;
        }
        let missing = (max_health - current_health.max(0.0)).max(0.0).min(MAX_BASE_HEALTH);
        let heal_per_orb = (missing * SWEET_RELEASE_HEAL_MISSING_PCT).clamp(0.0, MAX_BASE_HEALTH);
        let total = (heal_per_orb * f32::from(orbs)).clamp(0.0, missing);
        Some(SweetReleasePayload {
            orb_count: orbs,
            heal_per_orb,
            total_potential_heal: total,
            orb_speed_uu_s: SWEET_RELEASE_ORB_SPEED_UU_S,
            lifespan_sec: SWEET_RELEASE_ORB_LIFESPAN_SEC,
            search_radius_uu: SWEET_RELEASE_SEARCH_RADIUS_UU,
        })
    }

    /// `Recompense` health-damage reflection payload (`10% * g` chance to return equal health damage
    /// to attacker; shield-only hits, FFYL, and off-foot states return `None`; `NATIVE_SKILL_BEHAVIOURS.md`
    /// section 4.5; `UNVERIFIED`).
    pub fn recompense_reflect_payload(
        &self,
        health_damage_taken: f32,
        in_ffyl: bool,
        on_foot: bool,
    ) -> Option<RecompensePayload> {
        let rank = self.effective_rank(MayaSkillId::Recompense);
        if rank == 0
            || in_ffyl
            || !on_foot
            || !health_damage_taken.is_finite()
            || health_damage_taken <= 0.0
        {
            return None;
        }
        let chance = (0.10 * f32::from(rank)).clamp(0.0, 1.0);
        Some(RecompensePayload {
            reflect_chance: chance,
            reflect_damage: health_damage_taken.clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
        })
    }

    /// `Sub-Sequence` re-lock probability (`0.20 * g`, clamped `0.0..=1.0`; `NATIVE_SKILL_BEHAVIOURS.md` section 1.5; `UNVERIFIED`).
    pub fn sub_sequence_relock_chance(&self) -> f32 {
        (f32::from(self.effective_rank(MayaSkillId::SubSequence)) * SUB_SEQUENCE_CHANCE_PER_RANK)
            .clamp(0.0, 1.0)
    }

    /// Full `Sub-Sequence` homing orb specification (`None` when untrained; `UNVERIFIED`).
    pub fn sub_sequence_payload(&self) -> Option<SubSequencePayload> {
        let chance = self.sub_sequence_relock_chance();
        if chance <= 0.0 {
            return None;
        }
        Some(SubSequencePayload {
            trigger_chance: chance,
            orb_speed_uu_s: SUB_SEQUENCE_ORB_SPEED_UU_S,
            homing_radius_uu: SUB_SEQUENCE_HOMING_RADIUS_UU,
        })
    }

    /// True when `Thoughtlock` is trained (Phaselock charms liftable targets instead of lifting them; `UNVERIFIED`).
    pub fn thoughtlock_active(&self) -> bool {
        self.effective_rank(MayaSkillId::Thoughtlock) > 0
    }

    /// True when `Res` is trained (Phaselock can instantly revive downed allies in FFYL; `UNVERIFIED`).
    pub fn res_available(&self) -> bool {
        self.effective_rank(MayaSkillId::Res) > 0
    }

    /// `Converge` singularity pull payload (`NATIVE_SKILL_BEHAVIOURS.md` section 1.1; L8 live-corrected damage,
    /// `UNVERIFIED` pull physics and beyond L8).
    pub fn converge_singularity_payload(&self, player_level: u8) -> Option<ConvergePayload> {
        if self.effective_rank(MayaSkillId::Converge) == 0 {
            return None;
        }
        let dmg = (CONVERGE_DAMAGE_SCALE * player_skill_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(ConvergePayload {
            delay_sec: CONVERGE_DELAY_SEC,
            radius_uu: CONVERGE_DATA_PULL_RADIUS_UU,
            pull_momentum: CONVERGE_PULL_MOMENTUM,
            damage: dmg,
            with_thoughtlock: self.thoughtlock_active(),
        })
    }

    /// `Helios` fiery burst payload (`NATIVE_SKILL_BEHAVIOURS.md` section 1.7; L8 live-corrected `0.29 * g`
    /// damage scaling and `0.75 s` delay, `UNVERIFIED` beyond L8).
    pub fn helios_nova_payload(&self, player_level: u8) -> Option<HeliosPayload> {
        let rank = self.effective_rank(MayaSkillId::Helios);
        if rank == 0 {
            return None;
        }
        let g = f32::from(rank);
        let base = player_skill_damage(player_level);
        Some(HeliosPayload {
            delay_sec: HELIOS_DELAY_SEC,
            radius_uu: HELIOS_RADIUS_UU,
            fire_damage: (HELIOS_DAMAGE_SCALE_PER_RANK * g * base).clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
            status_damage: (HELIOS_STATUS_SCALE_PER_RANK * g * base).clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
            status_chance: GUARANTEED_STATUS_CHANCE,
        })
    }

    /// `Ruin` multi-elemental Phaselock payload (`NATIVE_SKILL_BEHAVIOURS.md` section 1.2: Slag `+1 s`,
    /// Shock `+2 s`, Corrosive `+3 s` at `1.0 * PlayerSkillDamage`; includes companion `Helios` fire burst
    /// when `Helios` is also trained).
    pub fn ruin_payload(&self, player_level: u8) -> Option<RuinPayload> {
        if self.effective_rank(MayaSkillId::Ruin) == 0 {
            return None;
        }
        let pulse_dmg = (RUIN_DAMAGE_SCALE * player_skill_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        let status_dmg = player_skill_status_damage(player_level);
        let fire_dmg = self
            .helios_nova_payload(player_level)
            .map_or(0.0, |h| h.fire_damage);
        Some(RuinPayload {
            radius_uu: RUIN_RADIUS_UU,
            pulse_delays_sec: RUIN_PULSE_DELAYS_SEC,
            slag_damage: pulse_dmg,
            shock_damage: pulse_dmg,
            corrosive_damage: pulse_dmg,
            fire_damage: fire_dmg,
            status_damage: status_dmg,
            status_chance: GUARANTEED_STATUS_CHANCE,
        })
    }

    /// `Cloud Kill` behavior-graph corrosive cloud payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.2; `UNVERIFIED`).
    pub fn cloud_kill_cloud_payload(&self, player_level: u8) -> Option<CloudKillPayload> {
        if self.effective_rank(MayaSkillId::CloudKill) == 0 {
            return None;
        }
        let per_tick = (CLOUD_KILL_DAMAGE_SCALE_PER_TICK * player_skill_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(CloudKillPayload {
            radius_uu: CLOUD_KILL_DATA_RADIUS_UU,
            duration_sec: CLOUD_KILL_DURATION_SEC,
            tick_interval_sec: CLOUD_KILL_DATA_TICK_INTERVAL_SEC,
            cooldown_sec: CLOUD_KILL_DATA_COOLDOWN_SEC,
            damage_per_tick: per_tick,
        })
    }

    /// `Backdraft` melee incendiary hit payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
    pub fn backdraft_melee_payload(&self, player_level: u8) -> Option<BackdraftMeleePayload> {
        let rank = self.effective_rank(MayaSkillId::Backdraft);
        if rank == 0 {
            return None;
        }
        let g = f32::from(rank);
        let fire_damage = (BACKDRAFT_MELEE_DAMAGE_SCALE_PER_RANK * g * player_skill_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(BackdraftMeleePayload {
            fire_damage,
            status_damage: (0.40 * fire_damage).clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
            status_chance: 1.0 + 0.45 * g,
        })
    }

    /// `Backdraft` shield-depleted incendiary nova payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
    pub fn backdraft_shield_nova_payload(&self, player_level: u8) -> Option<BackdraftNovaPayload> {
        let rank = self.effective_rank(MayaSkillId::Backdraft);
        if rank == 0 {
            return None;
        }
        let g = f32::from(rank);
        let fire_damage = (BACKDRAFT_NOVA_DAMAGE_SCALE_PER_RANK * g * player_skill_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(BackdraftNovaPayload {
            radius_uu: BACKDRAFT_NOVA_RADIUS_UU,
            fire_damage,
            status_damage: (0.23 * fire_damage).clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
            status_chance: 2.0 + 0.40 * g,
        })
    }

    /// `Scorn` melee-override slag orb payload (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
    pub fn scorn_orb_payload(&self, player_level: u8) -> Option<ScornPayload> {
        if self.effective_rank(MayaSkillId::Scorn) == 0 {
            return None;
        }
        let explosion_damage = (SCORN_EXPLOSION_DAMAGE_SCALE * player_skill_damage(player_level))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
        Some(ScornPayload {
            cooldown_sec: SCORN_COOLDOWN_SEC,
            cast_delay_sec: SCORN_CAST_DELAY_SEC,
            speed_uu_s: SCORN_ORB_SPEED_UU_S,
            lifespan_sec: SCORN_ORB_LIFESPAN_SEC,
            aura_dps: projectile_damage(player_level),
            explosion_radius_uu: SCORN_EXPLOSION_RADIUS_UU,
            explosion_damage,
            status_damage: player_skill_status_damage(player_level),
            status_chance: 2.0,
        })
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
        self.phaselock_cooldown_add_sec = sanitize_f32(self.phaselock_cooldown_add_sec, 0.0).clamp(-10.0, 60.0);
        self.cooldown_rate_bonus = sanitize_f32(self.cooldown_rate_bonus, 0.0).clamp(0.0, 9.0);
        self.phaselock_health_regen_pct = sanitize_f32(self.phaselock_health_regen_pct, 0.0).clamp(0.0, 1.0);
        self.passive_health_regen_pct = sanitize_f32(self.passive_health_regen_pct, 0.0).clamp(0.0, 1.0);
        self.phaselock_kill_heal_pct = sanitize_f32(self.phaselock_kill_heal_pct, 0.0).clamp(0.0, 2.0);
        self.move_speed_bonus = sanitize_f32(self.move_speed_bonus, 0.0).clamp(-0.5, 2.0);
        self.melee_damage_bonus = sanitize_f32(self.melee_damage_bonus, 0.0).clamp(-0.9, 9.0);
        self.max_health_bonus = sanitize_f32(self.max_health_bonus, 0.0).clamp(-0.9, 9.0);
        self.restoration_ally_heal_pct = sanitize_f32(self.restoration_ally_heal_pct, 0.0).clamp(0.0, 2.0);
        self.sustenance_missing_hp_regen_pct = sanitize_f32(self.sustenance_missing_hp_regen_pct, 0.0).clamp(0.0, 1.0);
        self.kill_skill_shield_regen_pct = sanitize_f32(self.kill_skill_shield_regen_pct, 0.0).clamp(0.0, 1.0);
        self.kill_skill_reload_speed_bonus = sanitize_f32(self.kill_skill_reload_speed_bonus, 0.0).clamp(0.0, 9.0);
        self.kinetic_reflection_damage_reduction_pct =
            sanitize_f32(self.kinetic_reflection_damage_reduction_pct, 0.0).clamp(0.0, 1.0);
        self.kinetic_reflection_reflect_damage_scale =
            sanitize_f32(self.kinetic_reflection_reflect_damage_scale, 0.0).clamp(0.0, 4.0);
        self.life_tap_lifesteal_pct = sanitize_f32(self.life_tap_lifesteal_pct, 0.0).clamp(0.0, 1.0);
        self.immolate_ffyl_fire_bonus_pct = sanitize_f32(self.immolate_ffyl_fire_bonus_pct, 0.0).clamp(0.0, 5.0);
        self.reaper_over_half_hp_gun_damage_bonus =
            sanitize_f32(self.reaper_over_half_hp_gun_damage_bonus, 0.0).clamp(0.0, 9.0);
    }
}

fn sanitize_f32(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

fn has_keyword(id_lower: &str, name_lower: &str, needle: &str) -> bool {
    id_lower.contains(needle) || name_lower.contains(needle)
}

fn is_maya_fallback_slot(branch_idx: usize, branch_name: &str, id_lower: &str) -> bool {
    match branch_idx {
        0 => branch_name.eq_ignore_ascii_case("motion") && id_lower.starts_with("motion_t"),
        1 => branch_name.eq_ignore_ascii_case("harmony") && id_lower.starts_with("harmony_t"),
        2 => branch_name.eq_ignore_ascii_case("cataclysm") && id_lower.starts_with("cataclysm_t"),
        _ => false,
    }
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

/// Applies clean-room per-rank stat curves for one of Maya's 30 tree skills when constructed from
/// explicit ranks ([`LiveMayaSkillModifiers::from_maya_ranks`]) or when a trained node carries no
/// extracted `stats_by_grade` lines (`UNVERIFIED` except live-verified Ward/Fleet/Mind's Eye/Accelerate/Foresight).
fn apply_clean_room_skill_curve(
    out: &mut LiveMayaSkillModifiers,
    skill: MayaSkillId,
    effective_rank: u8,
) {
    if effective_rank == 0 {
        return;
    }
    let g = f32::from(effective_rank);
    match skill {
        // Motion (10)
        MayaSkillId::Ward => {
            out.shield_capacity_bonus += 0.05 * g;
            out.shield_recharge_delay_bonus += -0.08 * g;
        }
        MayaSkillId::Accelerate => {
            out.gun_damage_bonus += 0.03 * g;
            out.projectile_speed_bonus += 0.04 * g;
        }
        MayaSkillId::Suspension => {
            out.phaselock_duration_add_sec += 0.5 * g;
        }
        MayaSkillId::KineticReflection => {
            out.kinetic_reflection_damage_reduction_pct += 0.10 * g;
            out.kinetic_reflection_reflect_damage_scale += 0.20 * g;
        }
        MayaSkillId::Fleet => {
            out.move_speed_bonus += 0.10 * g;
        }
        MayaSkillId::Converge => {}
        MayaSkillId::Inertia => {
            out.kill_skill_shield_regen_pct += 0.008 * g;
            out.kill_skill_reload_speed_bonus += 0.10 * g;
        }
        MayaSkillId::Quicken => {
            out.cooldown_rate_bonus += 0.06 * g;
        }
        MayaSkillId::SubSequence => {}
        MayaSkillId::Thoughtlock => {
            out.phaselock_duration_add_sec += THOUGHTLOCK_DURATION_ADD_SEC;
            out.phaselock_cooldown_add_sec += THOUGHTLOCK_COOLDOWN_ADD_SEC;
        }
        // Harmony (10)
        MayaSkillId::MindsEye => {
            out.crit_damage_bonus += 0.05 * g;
            out.melee_damage_bonus += 0.06 * g;
        }
        MayaSkillId::SweetRelease => {
            out.phaselock_kill_heal_pct += SWEET_RELEASE_HEAL_MISSING_PCT * g;
        }
        MayaSkillId::Restoration => {
            out.max_health_bonus += 0.03 * g;
            out.restoration_ally_heal_pct += 0.06 * g;
        }
        MayaSkillId::Wreck => {
            out.wreck_fire_rate_bonus += 0.10 * g;
            out.wreck_gun_damage_bonus += 0.06 * g;
        }
        MayaSkillId::Elated => {
            out.phaselock_health_regen_pct += 0.01 * g;
        }
        MayaSkillId::Res => {}
        MayaSkillId::Recompense => {}
        MayaSkillId::Sustenance => {
            out.sustenance_missing_hp_regen_pct += 0.004 * g;
        }
        MayaSkillId::LifeTap => {
            out.life_tap_lifesteal_pct += 0.012 * g;
        }
        MayaSkillId::Scorn => {}
        // Cataclysm (10)
        MayaSkillId::Flicker => {
            out.elemental_chance_bonus += 0.06 * g;
        }
        MayaSkillId::Foresight => {
            out.mag_size_bonus += 0.04 * g;
            out.reload_speed_bonus += 0.05 * g;
        }
        MayaSkillId::Immolate => {
            out.immolate_ffyl_fire_bonus_pct += 0.10 * g;
        }
        MayaSkillId::Helios => {}
        MayaSkillId::ChainReaction => {}
        MayaSkillId::CloudKill => {}
        MayaSkillId::Backdraft => {}
        MayaSkillId::BlightPhoenix => {}
        MayaSkillId::Reaper => {
            out.reaper_over_half_hp_gun_damage_bonus += 0.08 * g;
        }
        MayaSkillId::Ruin => {}
    }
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
    is_kill_skill: bool,
    is_sustenance: bool,
    is_reaper: bool,
    is_immolate: bool,
    is_thoughtlock: bool,
) {
    if label.contains("shield capacity") {
        out.shield_capacity_bonus += frac;
    } else if label.contains("shield recharge delay") {
        out.shield_recharge_delay_bonus += frac;
    } else if label.contains("shield recharge rate") {
        out.shield_recharge_rate_bonus += frac;
    } else if is_kill_skill && label.contains("regenerate") && label.contains("shield") {
        out.kill_skill_shield_regen_pct += frac.abs();
    } else if is_kill_skill && label.contains("life steal") {
        out.life_tap_lifesteal_pct += frac.abs();
    } else if is_kill_skill && label.contains("damage reduction") {
        out.kinetic_reflection_damage_reduction_pct += frac.abs();
    } else if is_kill_skill && label.contains("deflected") && label.contains("damage") {
        out.kinetic_reflection_reflect_damage_scale += frac.abs();
    } else if label.contains("critical hit damage") || label.contains("critical damage") {
        out.crit_damage_bonus += frac;
    } else if label.contains("melee damage") {
        out.melee_damage_bonus += frac;
    } else if label.contains("max health") || label.contains("maximum health") {
        out.max_health_bonus += frac;
    } else if label.contains("allies") && is_percent {
        out.restoration_ally_heal_pct += frac.abs();
    } else if is_immolate && is_percent {
        out.immolate_ffyl_fire_bonus_pct += frac.abs();
    } else if label.contains("gun damage") || label.contains("weapon damage") {
        if is_wreck {
            out.wreck_gun_damage_bonus += frac;
        } else if is_reaper {
            out.reaper_over_half_hp_gun_damage_bonus += frac;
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
        if is_kill_skill {
            out.kill_skill_reload_speed_bonus += frac;
        } else {
            out.reload_speed_bonus += frac;
        }
    } else if label.contains("magazine size") || label.contains("clip size") {
        out.mag_size_bonus += frac;
    } else if label.contains("elemental effect chance") || label.contains("elemental chance") {
        out.elemental_chance_bonus += frac;
    } else if label.contains("phaselock duration") {
        out.phaselock_duration_add_sec += raw_value;
    } else if is_thoughtlock && label.contains("cooldown") && !is_percent {
        out.phaselock_cooldown_add_sec += raw_value;
    } else if label.contains("cooldown rate") {
        out.cooldown_rate_bonus += frac;
    } else if label.contains("health regeneration")
        || (label.contains("regenerate") && !label.contains("shield"))
    {
        if is_elated || label.contains("phaselock") {
            out.phaselock_health_regen_pct += frac.abs();
        } else if is_sustenance || label.contains("missing health") {
            out.sustenance_missing_hp_regen_pct += frac.abs();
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
    kill_skill_remaining_sec: f32,
    kill_skill_duration_sec: f32,
    blight_phoenix_tick_accum_sec: f32,
    scorn_cooldown_remaining_sec: f32,
    shield_max: f32,
    shield_was_full: bool,
    phaselock_charmed: bool,
    pending_maya_events: Vec<MayaCombatEvent>,
    /// Queued `Blight Phoenix` AoE damage pulses awaiting consumption by `play/combat.rs`
    /// without interfering with `pending_maya_events` VFX consumers (**UNVERIFIED** host wiring).
    pending_blight_phoenix_damage: Vec<([f32; 3], BlightPhoenixPulse)>,
    cached_maya_mods: LiveMayaSkillModifiers,
    /// Active Borderlands 2 playthrough scaling mode used by elemental/Slag DoT evaluators
    /// (`Normal` default; `UNVERIFIED` host stand-in).
    playthrough_mode: Bl2PlaythroughMode,
    /// Per-world deterministic throttler for elemental DoT tick VFX bursts, 3D spatial crackle/sizzle
    /// audio cues, and continuous-tick floating damage numbers (`UNVERIFIED` host tuning).
    dot_fx_throttler: ElementalDotFxThrottler,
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
            kill_skill_remaining_sec: 0.0,
            kill_skill_duration_sec: MAYA_KILL_SKILL_DURATION_SEC,
            blight_phoenix_tick_accum_sec: 0.0,
            scorn_cooldown_remaining_sec: 0.0,
            shield_max: 1.0,
            shield_was_full: true,
            phaselock_charmed: false,
            pending_maya_events: Vec::new(),
            pending_blight_phoenix_damage: Vec::new(),
            cached_maya_mods: LiveMayaSkillModifiers::default(),
            playthrough_mode: Bl2PlaythroughMode::Normal,
            dot_fx_throttler: ElementalDotFxThrottler::new(),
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
            self.kill_skill_remaining_sec = 0.0;
            self.blight_phoenix_tick_accum_sec = 0.0;
            self.scorn_cooldown_remaining_sec = 0.0;
            self.phaselock_charmed = false;
            self.pending_maya_events.clear();
            self.pending_blight_phoenix_damage.clear();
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

    /// Returns the active [`Bl2PlaythroughMode`] (`Normal`, `Tvhm`, or `Uvhm`) used by elemental/Slag
    /// DoT evaluators (`UNVERIFIED` host stand-in).
    pub const fn playthrough_mode(&self) -> Bl2PlaythroughMode {
        self.playthrough_mode
    }

    /// Updates the active [`Bl2PlaythroughMode`] (`Normal`, `Tvhm`, or `Uvhm`) used by elemental/Slag
    /// DoT evaluators (`UNVERIFIED` host stand-in).
    pub fn set_playthrough_mode(&mut self, mode: Bl2PlaythroughMode) {
        self.playthrough_mode = mode;
    }

    /// Read-only view of this world's [`ElementalDotFxThrottler`] (`UNVERIFIED` host tuning).
    pub fn dot_fx_throttler(&self) -> &ElementalDotFxThrottler {
        &self.dot_fx_throttler
    }

    /// Mutable access to this world's [`ElementalDotFxThrottler`] (`UNVERIFIED` host tuning).
    pub fn dot_fx_throttler_mut(&mut self) -> &mut ElementalDotFxThrottler {
        &mut self.dot_fx_throttler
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

    /// Remaining seconds on Maya's active kill-skill timer (`7.0 s` solo default; `0.0` when inactive; `UNVERIFIED`).
    pub fn kill_skill_remaining_sec(&self) -> f32 {
        sanitize_f32(self.kill_skill_remaining_sec, 0.0).max(0.0)
    }

    /// True while Maya's kill-skill window (`Inertia`, `Kinetic Reflection`, `Life Tap`, `Blight Phoenix`) is active.
    pub fn is_kill_skill_active(&self) -> bool {
        self.kill_skill_remaining_sec() > 0.0 && self.cached_maya_mods.has_any_kill_skill()
    }

    /// Remaining cooldown seconds on Maya's `Scorn` melee-override orb (`18.0 s` base; `0.0` when ready; `UNVERIFIED`).
    pub fn scorn_cooldown_remaining_sec(&self) -> f32 {
        sanitize_f32(self.scorn_cooldown_remaining_sec, 0.0).max(0.0)
    }

    /// True when Maya's current Phaselock target is charmed by `Thoughtlock` rather than lifted (`UNVERIFIED`).
    pub fn is_phaselock_charmed(&self) -> bool {
        self.phase == ActionSkillPhase::Active
            && self.profile.archetype == ActionSkillArchetype::Phaselock
            && self.phaselock_charmed
    }

    /// Sets the player's maximum shield capacity used by `Inertia` and `Backdraft` (`UNVERIFIED`).
    pub fn set_shield_max(&mut self, max_shield: f32) {
        self.shield_max = if max_shield.is_finite() && max_shield > 0.0 {
            max_shield.clamp(0.0, MAX_BASE_HEALTH)
        } else {
            0.0
        };
    }

    /// Drains any queued Wave 2 [`MayaCombatEvent`]s produced by `activate`, `tick`, or trigger hooks.
    pub fn drain_maya_events(&mut self) -> Vec<MayaCombatEvent> {
        std::mem::take(&mut self.pending_maya_events)
    }

    fn push_maya_event(&mut self, event: MayaCombatEvent) {
        if self.pending_maya_events.len() >= MAX_PENDING_MAYA_EVENTS {
            self.pending_maya_events.remove(0);
        }
        self.pending_maya_events.push(event);
    }

    /// Starts or refreshes Maya's kill-skill window (`7.0 s` solo, `8/9/10 s` for 2/3/4 players)
    /// when at least one kill skill (`Inertia`, `Kinetic Reflection`, `Life Tap`, `Blight Phoenix`)
    /// is trained (`NATIVE_SKILL_BEHAVIOURS.md` section 3.1; `UNVERIFIED`).
    pub fn on_enemy_killed(&mut self, num_players: u8) -> bool {
        if self.profile.class != VaultHunterClass::Siren || !self.cached_maya_mods.has_any_kill_skill() {
            return false;
        }
        let duration = kill_skill_duration_for_players(num_players);
        self.kill_skill_duration_sec = duration;
        self.kill_skill_remaining_sec = duration;
        self.push_maya_event(MayaCombatEvent::KillSkillsTriggered { duration_sec: duration });
        true
    }

    /// Clears Maya's kill-skill timer immediately (e.g. on skill tree respec / `ForceKillSkillsOff`).
    pub fn clear_kill_skills(&mut self) {
        if self.kill_skill_remaining_sec > 0.0 {
            self.kill_skill_remaining_sec = 0.0;
            self.blight_phoenix_tick_accum_sec = 0.0;
            self.pending_blight_phoenix_damage.clear();
            self.push_maya_event(MayaCombatEvent::KillSkillsExpired);
        }
    }

    /// Drains queued `Blight Phoenix` Fire + Corrosive AoE damage pulses emitted during kill-skill
    /// ticks so `play/combat.rs` applies real enemy damage independently of VFX draining (`UNVERIFIED`).
    pub fn drain_blight_phoenix_damage_pulses(&mut self) -> Vec<([f32; 3], BlightPhoenixPulse)> {
        std::mem::take(&mut self.pending_blight_phoenix_damage)
    }

    /// Casts Maya's `Scorn` melee-override slag orb when trained and off its `18.0 s` cooldown
    /// (`NATIVE_SKILL_BEHAVIOURS.md` section 4.1; `UNVERIFIED`).
    pub fn try_cast_scorn(
        &mut self,
        player_pos: [f32; 3],
        player_forward: [f32; 3],
    ) -> Option<MayaCombatEvent> {
        if self.profile.class != VaultHunterClass::Siren || self.scorn_cooldown_remaining_sec > 0.0 {
            return None;
        }
        let payload = self.cached_maya_mods.scorn_orb_payload(self.player_level)?;
        let pos = sanitize_pos(player_pos);
        let (fwd, _) = horizontal_forward_and_yaw(player_forward);
        self.scorn_cooldown_remaining_sec = payload.cooldown_sec;
        Some(MayaCombatEvent::ScornOrbLaunched {
            origin: pos,
            forward: fwd,
            payload,
        })
    }

    /// Uses Maya's `Res` game-changer to instantly revive a downed friendly player via Phaselock,
    /// starting full Phaselock cooldown with no lock hold (`NATIVE_SKILL_BEHAVIOURS.md` section 1.4; `UNVERIFIED`).
    pub fn try_res_ally(&mut self, ally_id: u32) -> Option<MayaCombatEvent> {
        if self.phase != ActionSkillPhase::Ready
            || self.profile.archetype != ActionSkillArchetype::Phaselock
            || !self.cached_maya_mods.res_available()
        {
            return None;
        }
        let cooldown = self
            .cached_maya_mods
            .phaselock_cooldown(self.profile.base_action_cooldown_sec);
        self.cooldown_duration_sec = cooldown;
        self.cooldown_remaining_sec = cooldown;
        self.active_remaining_sec = 0.0;
        self.phaselock_target_id = None;
        self.phaselock_charmed = false;
        self.phase = ActionSkillPhase::Cooldown;
        Some(MayaCombatEvent::ResReviveAlly { ally_id })
    }

    /// Updates shield state and triggers Maya's `Backdraft` incendiary nova when her shield depletes
    /// to `<= 0.0` after having been full (`NATIVE_SKILL_BEHAVIOURS.md` section 4.3; `UNVERIFIED`).
    pub fn on_shield_changed(
        &mut self,
        prev_shield: f32,
        new_shield: f32,
        max_shield: f32,
        player_pos: [f32; 3],
    ) -> Option<MayaCombatEvent> {
        self.set_shield_max(max_shield);
        self.set_shield_current(new_shield);
        if max_shield.is_finite() && max_shield > 0.0 && prev_shield.is_finite() && prev_shield >= max_shield - 1e-3 {
            self.shield_was_full = true;
        }
        if new_shield.is_finite() && new_shield >= max_shield - 1e-3 && max_shield > 0.0 {
            self.shield_was_full = true;
            return None;
        }
        if self.profile.class == VaultHunterClass::Siren
            && self.shield_was_full
            && new_shield.is_finite()
            && new_shield <= 0.0
            && max_shield.is_finite()
            && max_shield > 0.0
        {
            self.shield_was_full = false;
            if let Some(payload) = self
                .cached_maya_mods
                .backdraft_shield_nova_payload(self.player_level)
            {
                return Some(MayaCombatEvent::BackdraftShieldNova {
                    origin: sanitize_pos(player_pos),
                    payload,
                });
            }
        }
        None
    }

    /// Evaluates Maya's `Backdraft` melee incendiary strike on an enemy hit (`UNVERIFIED`).
    pub fn on_melee_hit_enemy(&self, target_id: u32) -> Option<MayaCombatEvent> {
        if self.profile.class != VaultHunterClass::Siren {
            return None;
        }
        let payload = self.cached_maya_mods.backdraft_melee_payload(self.player_level)?;
        Some(MayaCombatEvent::BackdraftMeleeFire { target_id, payload })
    }

    /// Evaluates Maya's `Recompense` damage reflection when an enemy deals health damage (`> 0`,
    /// not shield-only, Maya healthy and on foot; `roll_0_to_1` in `0.0..=1.0`; `UNVERIFIED`).
    pub fn on_health_damage_taken(
        &self,
        attacker_id: u32,
        health_damage: f32,
        in_ffyl: bool,
        on_foot: bool,
        roll_0_to_1: f32,
    ) -> Option<MayaCombatEvent> {
        if self.profile.class != VaultHunterClass::Siren || !roll_0_to_1.is_finite() {
            return None;
        }
        let payload = self
            .cached_maya_mods
            .recompense_reflect_payload(health_damage, in_ffyl, on_foot)?;
        if roll_0_to_1.clamp(0.0, 1.0) <= payload.reflect_chance {
            Some(MayaCombatEvent::RecompenseReflected {
                attacker_id,
                damage: payload.reflect_damage,
            })
        } else {
            None
        }
    }

    /// Evaluates damage-dealt combat triggers for Maya (`Life Tap` lifesteal while kill skills are
    /// active, and `Immolate` bonus Incendiary damage on bullet/rocket hits while in FFYL; `UNVERIFIED`).
    pub fn on_player_damage_dealt(
        &self,
        target_id: u32,
        damage_dealt: f32,
        is_bullet_or_rocket: bool,
        in_ffyl: bool,
    ) -> Vec<MayaCombatEvent> {
        let mut out = Vec::new();
        if self.profile.class != VaultHunterClass::Siren || !damage_dealt.is_finite() || damage_dealt <= 0.0 {
            return out;
        }
        let heal = self
            .cached_maya_mods
            .active_life_tap_heal(self.is_kill_skill_active(), damage_dealt);
        if heal > 0.0 {
            out.push(MayaCombatEvent::LifeTapHeal { amount: heal });
        }
        if is_bullet_or_rocket
            && let Some(payload) = self.cached_maya_mods.active_immolate_bonus_damage(
                in_ffyl,
                damage_dealt,
                self.player_level,
            )
        {
            out.push(MayaCombatEvent::ImmolateBonusFire { target_id, payload });
        }
        out
    }

    /// Wave 2 Phaselock target-kill hook supporting `Sweet Release` orbs, `Sub-Sequence` homing
    /// re-lock onto another alive enemy within `4000 uu` for the remaining Phaselock duration,
    /// and re-firing `Converge`/`Helios`/`Ruin` on the newly locked target (`NATIVE_SKILL_BEHAVIOURS.md`
    /// section 1.5; `UNVERIFIED`).
    pub fn on_phaselock_target_killed_with_subsequence(
        &mut self,
        dead_target_pos: [f32; 3],
        enemies: &[(u32, [f32; 3], bool)],
        roll_0_to_1: f32,
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> (Vec<ActionSkillEffectEvent>, Vec<MayaCombatEvent>) {
        if let Some(m) = maya_mods {
            self.set_maya_modifiers(*m);
        }
        if self.phase != ActionSkillPhase::Active
            || self.profile.archetype != ActionSkillArchetype::Phaselock
        {
            return (Vec::new(), Vec::new());
        }

        let mut action_events = Vec::new();
        let mut maya_events = Vec::new();
        let prev_target = self.phaselock_target_id;
        let mods = self.cached_maya_mods;

        // 1. Trigger kill skills on kill (solo 7.0 s default).
        if self.on_enemy_killed(1) {
            maya_events.extend(self.pending_maya_events.drain(..));
        }

        // 2. Sweet Release healing (legacy burst event + typed orb payload).
        let heal = mods.sweet_release_heal_amount(self.player_max_health);
        if heal > 0.0 {
            action_events.push(ActionSkillEffectEvent::HealPlayer { amount: heal });
        }
        if let Some(orbs) = mods.sweet_release_orb_payload(0.0, self.player_max_health) {
            maya_events.push(MayaCombatEvent::SweetReleaseOrbs { payload: orbs });
        }

        // 3. Sub-Sequence re-lock check (only when remaining duration > 0 and roll succeeds).
        let chance = mods.sub_sequence_relock_chance();
        let roll_passes = roll_0_to_1.is_finite() && roll_0_to_1.clamp(0.0, 1.0) <= chance;
        let origin = sanitize_pos(dead_target_pos);
        if chance > 0.0 && roll_passes && self.active_remaining_sec > 0.0 {
            let mut best_next: Option<(u32, f32)> = None;
            for &(id, pos, alive) in enemies {
                if !alive || Some(id) == prev_target || !is_finite_pos(pos) {
                    continue;
                }
                let dist = distance_3d(origin, pos);
                if !dist.is_finite() || dist > SUB_SEQUENCE_HOMING_RADIUS_UU {
                    continue;
                }
                let replace = match best_next {
                    None => true,
                    Some((best_id, best_dist)) => dist < best_dist || (dist == best_dist && id < best_id),
                };
                if replace {
                    best_next = Some((id, dist));
                }
            }

            if let Some((new_target_id, _)) = best_next {
                self.phaselock_target_id = Some(new_target_id);
                self.phaselock_charmed = mods.thoughtlock_active();
                let remaining = self.active_remaining_sec;
                maya_events.push(MayaCombatEvent::SubSequenceRelock {
                    previous_target_id: prev_target,
                    new_target_id,
                    remaining_duration_sec: remaining,
                });
                let helios_burst = if mods.helios_rank > 0 {
                    (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, self.player_level)
                        * f32::from(mods.helios_rank))
                    .clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
                } else {
                    0.0
                };
                action_events.push(ActionSkillEffectEvent::PhaselockHold {
                    target_id: Some(new_target_id),
                    converge_pull_radius_uu: mods.converge_pull_radius_uu(),
                    ruin_slag_corrode_shock: mods.ruin_rank > 0,
                    helios_burst_damage: helios_burst,
                });
                if let Some(conv) = mods.converge_singularity_payload(self.player_level) {
                    maya_events.push(MayaCombatEvent::ConvergeSingularity {
                        target_id: new_target_id,
                        payload: conv,
                    });
                }
                if let Some(helios) = mods.helios_nova_payload(self.player_level) {
                    maya_events.push(MayaCombatEvent::HeliosFireNova {
                        target_id: new_target_id,
                        payload: helios,
                    });
                }
                if let Some(ruin) = mods.ruin_payload(self.player_level) {
                    maya_events.push(MayaCombatEvent::RuinElementalCombo {
                        target_id: new_target_id,
                        payload: ruin,
                    });
                }
                return (action_events, maya_events);
            }
        }

        self.enter_cooldown(0.0, &mut action_events);
        (action_events, maya_events)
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
            let ctx = MayaCombatContext {
                phaselock_active,
                kill_skill_active: self.is_kill_skill_active(),
                shield_current: self.shield_current,
                shield_max: self.shield_max,
                health_current: self.player_max_health,
                health_max: self.player_max_health,
                in_ffyl: false,
                target_health_fraction: 0.0,
                on_foot: true,
            };
            self.cached_maya_mods.to_weapon_modifiers_with_context(ctx)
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

    /// Current live melee damage multiplier combining profile baseline with Maya's Mind's Eye,
    /// Decepti0n ambush (`1.0 -> 6.5x`), and Buzz Axe Rampage (`5.0x`) (`UNVERIFIED` host stand-in).
    pub fn live_melee_multiplier(&self) -> f32 {
        let mut mult = sanitize_scale(self.profile.melee_damage_scale);
        if self.profile.class == VaultHunterClass::Siren {
            mult *= self.cached_maya_mods.melee_damage_multiplier();
        }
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
                    let mods = self.cached_maya_mods;
                    self.phaselock_charmed = mods.thoughtlock_active();

                    events.push(ActionSkillEffectEvent::ActionSkillStarted { class, archetype });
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
                    if self.phaselock_charmed {
                        self.pending_maya_events
                            .push(MayaCombatEvent::ThoughtlockCharmStarted {
                                target_id,
                                threat_priority_bonus: THOUGHTLOCK_THREAT_PRIORITY_ADD,
                            });
                    }
                    if let Some(conv) = mods.converge_singularity_payload(self.player_level) {
                        self.pending_maya_events
                            .push(MayaCombatEvent::ConvergeSingularity {
                                target_id,
                                payload: conv,
                            });
                    }
                    if let Some(helios) = mods.helios_nova_payload(self.player_level) {
                        self.pending_maya_events.push(MayaCombatEvent::HeliosFireNova {
                            target_id,
                            payload: helios,
                        });
                    }
                    if let Some(ruin) = mods.ruin_payload(self.player_level) {
                        self.pending_maya_events
                            .push(MayaCombatEvent::RuinElementalCombo {
                                target_id,
                                payload: ruin,
                            });
                    }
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

    /// Activates Maya's Phaselock against classified enemies (`StandardLiftable` vs `UnliftableBoss`;
    /// `UNVERIFIED` host stand-in, lane WB-2).
    ///
    /// - Standard enemies (Bandits, Bullymongs, Monglets, Skags, Loaders) enter [`ActionSkillPhase::Active`]
    ///   for full `5.0 s + Suspension` (+ `Thoughtlock`) duration with `Wreck`/`Chain Reaction`/`Elated`
    ///   active and `Converge`/`Helios`/`Ruin` queued.
    /// - Unliftable bosses (e.g., Knuckle Dragger, Captain Flynt, Boom Bewm) receive BL2's instant direct
    ///   Phaselock burst damage, trigger `Converge`/`Helios`/`Ruin` immediately, and transition straight into
    ///   [`ActionSkillPhase::Cooldown`] with a shorter cooldown (`PHASELOCK_BOSS_COOLDOWN_SCALE`; `UNVERIFIED`).
    /// - When no alive enemy is in `PHASELOCK_RANGE_UU`, enters the `3.0 s` whiff cooldown and returns `None`.
    pub fn activate_phaselock_classified(
        &mut self,
        player_pos: [f32; 3],
        enemies: &[PhaselockEnemySample],
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> Option<PhaselockCastPlan> {
        if self.phase != ActionSkillPhase::Ready
            || self.profile.archetype != ActionSkillArchetype::Phaselock
        {
            return None;
        }
        if let Some(m) = maya_mods {
            self.set_maya_modifiers(*m);
        }

        let pos = sanitize_pos(player_pos);
        let mods = self.cached_maya_mods;
        // Avoid double-folding Suspension/Thoughtlock/Quicken when `self.profile` was built via
        // `VaultHunterCombatProfile::for_class(Siren).with_maya_skill_modifiers(&mods)`.
        let raw_base = VaultHunterCombatProfile::for_class(self.profile.class);
        let base_duration_in = if (self.profile.base_action_duration_sec
            - mods.phaselock_duration(raw_base.base_action_duration_sec))
        .abs()
            < 1e-4
        {
            raw_base.base_action_duration_sec
        } else {
            self.profile.base_action_duration_sec
        };
        let base_cooldown_in = if (self.profile.base_action_cooldown_sec
            - mods.phaselock_cooldown(raw_base.base_action_cooldown_sec))
        .abs()
            < 1e-4
        {
            raw_base.base_action_cooldown_sec
        } else {
            self.profile.base_action_cooldown_sec
        };
        let full_cooldown = mods.phaselock_cooldown(base_cooldown_in);

        let mut best: Option<(PhaselockEnemySample, f32)> = None;
        for &enemy in enemies {
            if !enemy.alive || !is_finite_pos(enemy.position) {
                continue;
            }
            let dist = distance_3d(pos, enemy.position);
            if !dist.is_finite() || dist > crate::loadout::PHASELOCK_RANGE_UU {
                continue;
            }
            let replace = match best {
                None => true,
                Some((prev, best_dist)) => {
                    dist < best_dist || (dist == best_dist && enemy.id < prev.id)
                }
            };
            if replace {
                best = Some((enemy, dist));
            }
        }

        let Some((target, _)) = best else {
            let whiff_cd = PHASELOCK_WHIFF_COOLDOWN_SEC.min(full_cooldown);
            self.phase = ActionSkillPhase::Cooldown;
            self.active_duration_sec = mods.phaselock_duration(base_duration_in);
            self.active_remaining_sec = 0.0;
            self.cooldown_duration_sec = full_cooldown;
            self.cooldown_remaining_sec = whiff_cd;
            self.phaselock_target_id = None;
            self.phaselock_initial_burst_emitted = false;
            self.phaselock_charmed = false;
            return None;
        };

        let plan = eval_phaselock_cast(
            &mods,
            target,
            self.player_level,
            base_duration_in,
            base_cooldown_in,
            enemies,
        );

        if plan.is_active_hold() {
            self.phase = ActionSkillPhase::Active;
            self.active_duration_sec = plan.hold_duration_sec;
            self.active_remaining_sec = plan.hold_duration_sec;
            self.cooldown_duration_sec = plan.cooldown_sec;
            self.cooldown_remaining_sec = 0.0;
            self.phaselock_target_id = Some(plan.target_id);
            self.phaselock_initial_burst_emitted = true;
            self.phaselock_charmed = plan.charms_target;
            if plan.charms_target {
                self.pending_maya_events
                    .push(MayaCombatEvent::ThoughtlockCharmStarted {
                        target_id: plan.target_id,
                        threat_priority_bonus: THOUGHTLOCK_THREAT_PRIORITY_ADD,
                    });
            }
        } else {
            // Unliftable boss fallback: instant burst + immediate Converge/Helios/Ruin + shorter cooldown (UNVERIFIED).
            self.phase = ActionSkillPhase::Cooldown;
            self.active_duration_sec = mods.phaselock_duration(base_duration_in);
            self.active_remaining_sec = 0.0;
            self.cooldown_duration_sec = full_cooldown;
            self.cooldown_remaining_sec = plan.cooldown_sec;
            self.phaselock_target_id = None;
            self.phaselock_initial_burst_emitted = false;
            self.phaselock_charmed = false;
        }

        if let Some(conv) = mods.converge_singularity_payload(self.player_level) {
            self.pending_maya_events
                .push(MayaCombatEvent::ConvergeSingularity {
                    target_id: plan.target_id,
                    payload: conv,
                });
        }
        if let Some(helios) = mods.helios_nova_payload(self.player_level) {
            self.pending_maya_events.push(MayaCombatEvent::HeliosFireNova {
                target_id: plan.target_id,
                payload: helios,
            });
        }
        if let Some(ruin) = mods.ruin_payload(self.player_level) {
            self.pending_maya_events
                .push(MayaCombatEvent::RuinElementalCombo {
                    target_id: plan.target_id,
                    payload: ruin,
                });
        }

        Some(plan)
    }

    /// Detailed variant of [`Self::activate_phaselock_classified`] distinguishing standard lift,
    /// immune-boss instant blast damage, whiff cooldown refund (~3s), and not-ready states
    /// (`UNVERIFIED` host stand-in).
    pub fn activate_phaselock_detailed(
        &mut self,
        player_pos: [f32; 3],
        enemies: &[PhaselockEnemySample],
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> PhaselockActivationOutcome {
        if self.phase != ActionSkillPhase::Ready
            || self.profile.archetype != ActionSkillArchetype::Phaselock
        {
            return PhaselockActivationOutcome::NotReady;
        }
        let mods_snapshot = maya_mods.copied().unwrap_or(self.cached_maya_mods);
        let full_cooldown = mods_snapshot.phaselock_cooldown(self.profile.base_action_cooldown_sec);
        match self.activate_phaselock_classified(player_pos, enemies, maya_mods) {
            Some(plan) if plan.target_kind == PhaselockTargetKind::UnliftableBoss => {
                PhaselockActivationOutcome::BossInstantBlast(plan)
            }
            Some(plan) => PhaselockActivationOutcome::Lifted(plan),
            None => {
                let cd = self.cooldown_remaining_sec();
                let refunded_frac = if full_cooldown > 0.0 {
                    ((full_cooldown - cd) / full_cooldown).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                PhaselockActivationOutcome::Whiffed {
                    cooldown_sec: cd,
                    refunded_frac,
                }
            }
        }
    }

    /// Wave 17 Maya Phaselock cast entry point returning [`PhaselockOutcome`], cleanly
    /// distinguishing standard lift, `Thoughtlock` faction-flip aggro charm, immune-boss
    /// instant heavy blast (`PhaselockOutcome::ImmuneBossBlast`) with immediate `Converge`/
    /// `Helios`/`Ruin` radial triggers and reduced cooldown refund feel, whiff cooldown, and
    /// not-ready states (`UNVERIFIED` host stand-in).
    pub fn activate_phaselock_outcome(
        &mut self,
        player_pos: [f32; 3],
        enemies: &[PhaselockEnemySample],
        maya_mods: Option<&LiveMayaSkillModifiers>,
    ) -> PhaselockOutcome {
        if self.phase != ActionSkillPhase::Ready
            || self.profile.archetype != ActionSkillArchetype::Phaselock
        {
            return PhaselockOutcome::NotReady;
        }
        let mods_snapshot = maya_mods.copied().unwrap_or(self.cached_maya_mods);
        let full_cooldown = mods_snapshot.phaselock_cooldown(self.profile.base_action_cooldown_sec);
        match self.activate_phaselock_classified(player_pos, enemies, maya_mods) {
            Some(plan) if plan.target_kind == PhaselockTargetKind::UnliftableBoss => {
                let blast_damage = plan.direct_burst_damage;
                let reduced_cooldown_sec = plan.cooldown_sec;
                let refunded_cooldown_frac = plan.refunded_cooldown_frac;
                let converge = plan.converge.clone();
                let helios = plan.helios.clone();
                let ruin = plan.ruin.clone();
                PhaselockOutcome::ImmuneBossBlast {
                    plan,
                    blast_damage,
                    reduced_cooldown_sec,
                    refunded_cooldown_frac,
                    converge,
                    helios,
                    ruin,
                }
            }
            Some(plan) if plan.charms_target => {
                let charmed_sample = enemies
                    .iter()
                    .copied()
                    .find(|e| e.id == plan.target_id)
                    .unwrap_or_else(|| {
                        PhaselockEnemySample::new(
                            plan.target_id,
                            plan.orb_position,
                            true,
                            PhaselockTargetKind::StandardLiftable,
                        )
                    });
                let aggro = eval_thoughtlock_aggro(&self.cached_maya_mods, charmed_sample, enemies)
                    .unwrap_or(ThoughtlockAggroState {
                        charmed_target_id: plan.target_id,
                        faction_flipped: true,
                        duration_delta_sec: THOUGHTLOCK_DURATION_ADD_SEC,
                        cooldown_delta_sec: THOUGHTLOCK_COOLDOWN_ADD_SEC,
                        threat_priority_bonus: THOUGHTLOCK_THREAT_PRIORITY_ADD,
                        aggro_radius_uu: THOUGHTLOCK_AGGRO_RADIUS_UU,
                        prioritized_by_enemy_ids: Vec::new(),
                    });
                PhaselockOutcome::Thoughtlocked { plan, aggro }
            }
            Some(plan) => PhaselockOutcome::Lifted(plan),
            None => {
                let cd = self.cooldown_remaining_sec();
                let refunded_frac = if full_cooldown > 0.0 {
                    ((full_cooldown - cd) / full_cooldown).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                PhaselockOutcome::Whiffed {
                    cooldown_sec: cd,
                    refunded_frac,
                }
            }
        }
    }

    /// Triggers Maya's Cloud Kill corrosive acid zone on a gun hit when `mods.cloud_kill_rank > 0`
    /// and the `7.0 s` Cloud Kill cooldown is ready (`UNVERIFIED` host stand-in).
    pub fn trigger_cloud_kill(
        &mut self,
        impact_pos: [f32; 3],
        mods: &LiveMayaSkillModifiers,
        player_level: u8,
    ) -> bool {
        if mods.effective_rank(MayaSkillId::CloudKill) == 0
            || self.cloud_kill_cooldown_sec > 0.0
            || !is_finite_pos(impact_pos)
        {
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

        // 1. Step Maya's Cloud Kill cooldown, active corrosive zone, Scorn cooldown, and kill-skill timer.
        self.cloud_kill_cooldown_sec = (self.cloud_kill_cooldown_sec - dt).max(0.0);
        self.scorn_cooldown_remaining_sec = (self.scorn_cooldown_remaining_sec - dt).max(0.0);

        if self.profile.class == VaultHunterClass::Siren && self.kill_skill_remaining_sec > 0.0 {
            let prev_kill_rem = self.kill_skill_remaining_sec;
            let kill_dt = dt.min(prev_kill_rem);
            self.kill_skill_remaining_sec = (prev_kill_rem - dt).max(0.0);

            if kill_dt > 0.0 && self.cached_maya_mods.has_any_kill_skill() {
                let (inertia_shield_ps, _) = self
                    .cached_maya_mods
                    .active_inertia_bonuses(true, self.shield_max);
                if inertia_shield_ps > 0.0 {
                    let amt = (inertia_shield_ps * kill_dt).clamp(0.0, MAX_BASE_HEALTH);
                    if amt > 0.0 {
                        self.push_maya_event(MayaCombatEvent::InertiaShieldRegen { amount: amt });
                    }
                }
                if let Some(pulse) = self
                    .cached_maya_mods
                    .active_blight_phoenix_pulse(true, self.player_level)
                {
                    self.blight_phoenix_tick_accum_sec += kill_dt;
                    let mut bp_ticks = 0usize;
                    while self.blight_phoenix_tick_accum_sec >= BLIGHT_PHOENIX_TICK_INTERVAL_SEC
                        && bp_ticks < MAX_SUB_TICKS_PER_STEP
                    {
                        self.blight_phoenix_tick_accum_sec -= BLIGHT_PHOENIX_TICK_INTERVAL_SEC;
                        bp_ticks += 1;
                        self.push_maya_event(MayaCombatEvent::BlightPhoenixAoE {
                            origin: pos,
                            payload: pulse,
                        });
                        if self.pending_blight_phoenix_damage.len() >= 16 {
                            self.pending_blight_phoenix_damage.remove(0);
                        }
                        self.pending_blight_phoenix_damage.push((pos, pulse));
                    }
                }
            }

            if self.kill_skill_remaining_sec <= 0.0 {
                self.kill_skill_remaining_sec = 0.0;
                self.blight_phoenix_tick_accum_sec = 0.0;
                self.push_maya_event(MayaCombatEvent::KillSkillsExpired);
            }
        }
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
                        let helios_rank = mods.effective_rank(MayaSkillId::Helios);
                        let ruin_rank = mods.effective_rank(MayaSkillId::Ruin);
                        let elated_pct = sanitize_f32(mods.phaselock_health_regen_pct, 0.0).clamp(0.0, 1.0);
                        let helios_burst = if !self.phaselock_initial_burst_emitted && helios_rank > 0 {
                            self.phaselock_initial_burst_emitted = true;
                            (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, self.player_level)
                                * f32::from(helios_rank))
                            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE)
                        } else {
                            0.0
                        };
                        events.push(ActionSkillEffectEvent::PhaselockHold {
                            target_id: self.phaselock_target_id,
                            converge_pull_radius_uu: mods.converge_pull_radius_uu(),
                            ruin_slag_corrode_shock: ruin_rank > 0,
                            helios_burst_damage: helios_burst,
                        });
                        if elated_pct > 0.0 && active_dt > 0.0 {
                            let heal = (self.player_max_health * elated_pct * active_dt)
                                .clamp(0.0, MAX_BASE_HEALTH);
                            if heal.is_finite() && heal > 0.0 {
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
        if self.phaselock_charmed
            && let Some(tid) = self.phaselock_target_id
        {
            self.push_maya_event(MayaCombatEvent::ThoughtlockCharmEnded { target_id: tid });
        }
        self.active_remaining_sec = 0.0;
        self.deployed_actor = None;
        self.phaselock_target_id = None;
        self.phaselock_initial_burst_emitted = false;
        self.phaselock_charmed = false;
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

// ---------------------------------------------------------------------------------------------------------------
// Wave B Lane WB-2: Complete Maya Phaselock Skill Pipeline (Boss Direct-Damage Fallback & Event Evaluators),
// Authoritative BL2 Elemental / Shield / Armor / Slag / Crit Multipliers & Shield-Overflow Splitter,
// and Deterministic Melee Lunge & Knockback Helpers (ALL UNVERIFIED unless noted)
// ---------------------------------------------------------------------------------------------------------------

/// Base level-1 instant direct Phaselock burst damage dealt to unliftable bosses (`10 * 20.0 = 200.0`,
/// mirroring `10 * PlayerMeleeDamage` in `NATIVE_SKILL_BEHAVIOURS.md` section 1.8 scaled by `1.13^(level - 1)`;
/// `UNVERIFIED` host stand-in).
pub const PHASELOCK_BOSS_BASE_DAMAGE_LV1: f32 = 200.0;
/// Shorter cooldown multiplier applied when Phaselock strikes an unliftable boss (`0.50x` of the full
/// Quicken-adjusted cooldown, starting immediately with no lift hold; `UNVERIFIED` host stand-in).
pub const PHASELOCK_BOSS_COOLDOWN_SCALE: f32 = 0.50;
/// Standard Phaselock vertical lift offset above a lifted enemy's ground position, uu (`UNVERIFIED` host stand-in).
pub const PHASELOCK_LIFT_HEIGHT_UU: f32 = 120.0;
/// Level-1 base Converge shockwave damage (`8.0 * 1.16 = 9.28`, scaled by `1.13^(level - 1)`; `UNVERIFIED`).
pub const CONVERGE_BASE_DAMAGE_LV1: f32 = 9.28;
/// Base inward pull speed for `Converge` singularity vectors, uu/s (`UNVERIFIED` host stand-in).
pub const CONVERGE_BASE_PULL_SPEED_UU_S: f32 = 900.0;
/// Hard speed cap for `Converge` inward pull vectors, uu/s (`UNVERIFIED` host guardrail).
pub const CONVERGE_MAX_PULL_SPEED_UU_S: f32 = 1_200.0;
/// Upward un-grounding lift added to `Converge` pull vectors on liftable targets, uu/s (`UNVERIFIED`).
pub const CONVERGE_PULL_UPLIFT_UU_S: f32 = 120.0;
/// Level-1 base Ruin per-element burst damage scaled by `1.13^(level - 1)` (`UNVERIFIED` host stand-in).
pub const RUIN_BASE_PULSE_DAMAGE_LV1: f32 = 32.0;
/// Level-1 base Ruin elemental status DPS scaled by `1.13^(level - 1)` (`UNVERIFIED` host stand-in).
pub const RUIN_BASE_STATUS_DPS_LV1: f32 = 12.0;
/// Default elemental status durations (seconds) emitted by Phaselock/Cataclysm evaluators (`UNVERIFIED`,
/// except Slag `8.0 s` observed in `WEAPON_PROJECTILES.md` section 4).
pub const PHASELOCK_FIRE_STATUS_DURATION_SEC: f32 = 5.0;
pub const PHASELOCK_SHOCK_STATUS_DURATION_SEC: f32 = 2.0;
pub const PHASELOCK_CORROSIVE_STATUS_DURATION_SEC: f32 = 8.0;
pub const PHASELOCK_SLAG_STATUS_DURATION_SEC: f32 = 8.0;

/// Default melee lunge acquisition range, uu (`~200 uu` BL2 melee lunge feel; `UNVERIFIED` host stand-in).
pub const MELEE_LUNGE_DEFAULT_RANGE_UU: f32 = 200.0;
/// Minimum standoff distance left between player and target during a melee lunge, uu (`UNVERIFIED`).
pub const MELEE_LUNGE_MIN_STANDOFF_UU: f32 = 72.0;
/// Maximum forward displacement of a single melee lunge dash, uu (`UNVERIFIED` host guardrail).
pub const MELEE_LUNGE_MAX_STEP_UU: f32 = 160.0;
/// Minimum look-direction dot product (`cos(45 deg)`) required to snap a melee lunge onto a target (`UNVERIFIED`).
pub const MELEE_LUNGE_CONE_MIN_DOT: f32 = 0.707_106_77;
/// Maximum vertical height delta allowed for a grounded melee lunge target, uu (`UNVERIFIED`).
pub const MELEE_LUNGE_MAX_VERTICAL_DELTA_UU: f32 = 140.0;
/// Duration over which a melee lunge dash executes inside the `0.30 s` melee windup, seconds (`UNVERIFIED`).
pub const MELEE_LUNGE_DURATION_SEC: f32 = 0.14;
/// Hard 3D speed cap for [`compute_knockback_velocity`], uu/s (`UNVERIFIED` host guardrail).
pub const MAX_KNOCKBACK_SPEED_UU_S: f32 = 1_400.0;
/// Hard vertical lift cap for [`compute_knockback_velocity`], uu/s (`UNVERIFIED` host guardrail).
pub const MAX_KNOCKBACK_UPLIFT_UU_S: f32 = 600.0;

/// Whether a Phaselock target can be lifted/suspended in midair or triggers BL2's unliftable boss
/// instant-damage fallback (`NATIVE_SKILL_BEHAVIOURS.md` section 1.8; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum PhaselockTargetKind {
    /// Standard enemy (Bandits, Psychos, Marauders, Bullymongs, Monglets, Skags, Loaders):
    /// receives full Phaselock lift/freeze duration (`5.0 s + Suspension` bonus, or Thoughtlock charm).
    #[default]
    StandardLiftable,
    /// Unliftable boss or heavy target (e.g., Knuckle Dragger, Boom Bewm, Captain Flynt):
    /// takes instant direct Phaselock burst damage, triggers `Converge`/`Helios`/`Ruin` immediately,
    /// and starts a shorter cooldown (`UNVERIFIED`).
    UnliftableBoss,
}

/// Classifies an enemy target for Maya's Phaselock lift vs unliftable boss fallback using either
/// an explicit `is_boss` flag or canonical enemy archetype/path hint (`UNVERIFIED` host heuristic).
pub fn classify_phaselock_target(is_boss: bool, actor_hint: &str) -> PhaselockTargetKind {
    if is_boss {
        return PhaselockTargetKind::UnliftableBoss;
    }
    let lower = actor_hint.trim().to_ascii_lowercase();
    let compact = strip_separators(&lower);
    let has_boss_token = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| matches!(tok, "boom" | "bewm" | "flynt" | "bertha"));
    if has_boss_token
        || compact.contains("knuckledragger")
        || compact.contains("captainflynt")
        || compact.contains("boombewm")
        || compact.contains("boomboom")
        || compact.contains("badmaw")
        || compact.contains("savagelee")
        || compact.contains("bigbertha")
        || compact.contains("popdefboom")
        || compact.contains("bossflynt")
        || compact.contains("flyntboss")
        || compact.contains("primalbeastboss")
        || compact.contains("constructor")
        || compact.contains("terramorphous")
        || compact.contains("bnk3r")
        || compact.contains("thewarrior")
        || lower.contains("boss_")
        || lower.contains("_boss")
    {
        PhaselockTargetKind::UnliftableBoss
    } else {
        PhaselockTargetKind::StandardLiftable
    }
}

/// Structured outcome of [`ActionSkillRuntime::activate_phaselock_detailed`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub enum PhaselockActivationOutcome {
    /// Standard liftable enemy suspended (or charmed via Thoughtlock) in the Phaselock orb.
    Lifted(PhaselockCastPlan),
    /// Immune boss resisted lift and took instant Phaselock blast damage + shorter cooldown.
    BossInstantBlast(PhaselockCastPlan),
    /// No valid enemy in range -> ~3s short whiff cooldown refund (`UNVERIFIED`).
    Whiffed {
        cooldown_sec: f32,
        refunded_frac: f32,
    },
    /// Action skill is currently active, on cooldown, or not Siren Phaselock.
    NotReady,
}

/// Sampled world-space Phaselock orb position and hover telemetry returned by
/// [`evaluate_phaselock_orb_position`] (`UNVERIFIED` rise ease; `30 uu` / `4.0 s` vertical hover
/// bob anchored to `REALGAME_GROUND_TRUTH.md`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockOrbMotion {
    pub position_uu: [f32; 3],
    /// Current vertical lift above `base_pos[2]` in uu (including hover oscillation).
    pub lift_offset_z_uu: f32,
    /// Normalized rise ease progress in `0.0..=1.0`.
    pub rise_progress_0_to_1: f32,
    /// Signed vertical hover oscillation component in `[-PHASELOCK_HOVER_AMPLITUDE_UU, +PHASELOCK_HOVER_AMPLITUDE_UU]`.
    pub hover_oscillation_z_uu: f32,
}

/// Computes Maya's Phaselock orb position at `elapsed_sec` after casting on a target rooted at
/// `base_pos`: smoothly rises to `+PHASELOCK_LIFT_HEIGHT_UU` (`120 uu`) over `0.45 s` (`UNVERIFIED`),
/// then gently oscillates vertically (`±30 uu`, `4.0 s` period) with subtle XY hover sway.
pub fn evaluate_phaselock_orb_position(
    base_pos: [f32; 3],
    elapsed_sec: f32,
    hold_duration_sec: f32,
) -> PhaselockOrbMotion {
    let base = sanitize_pos(base_pos);
    let max_t = if hold_duration_sec.is_finite() && hold_duration_sec > 0.0 {
        hold_duration_sec.clamp(0.0, MAX_PHASELOCK_DURATION_SEC)
    } else {
        MAX_PHASELOCK_DURATION_SEC
    };
    let t = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
        elapsed_sec.min(max_t)
    } else {
        0.0
    };
    let u = (t / PHASELOCK_RISE_DURATION_SEC).clamp(0.0, 1.0);
    // Smooth cubic ease-out rise so targets snap cleanly into midair without jarring pop.
    let rise_ease = 1.0 - (1.0 - u) * (1.0 - u) * (1.0 - u);
    let osc_phase = f64::from(t) * f64::from(PHASELOCK_HOVER_FREQ_RAD_S);
    let hover_osc_z = (sin_f64(osc_phase) as f32) * PHASELOCK_HOVER_AMPLITUDE_UU * rise_ease;
    let sway_x = (cos_f64(osc_phase * 0.75) as f32) * PHASELOCK_HOVER_SWAY_XY_UU * rise_ease;
    let sway_y = (sin_f64(osc_phase * 1.15) as f32) * PHASELOCK_HOVER_SWAY_XY_UU * rise_ease;
    let lift_z = PHASELOCK_LIFT_HEIGHT_UU * rise_ease + hover_osc_z;
    PhaselockOrbMotion {
        position_uu: [base[0] + sway_x, base[1] + sway_y, base[2] + lift_z],
        lift_offset_z_uu: lift_z,
        rise_progress_0_to_1: rise_ease,
        hover_oscillation_z_uu: hover_osc_z,
    }
}

/// Combined elemental DoT & status-proc synergy snapshot while Maya fights around Phaselock
/// (`Flicker`, `Helios`, `Ruin`, `Cloud Kill`, `Wreck`, and Slag `2.0x` amplification; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockElementalSynergy {
    pub effective_status_chance: f32,
    pub effective_dot_dps: f32,
    pub bonus_cataclysm_dps: f32,
    pub slag_amplified: bool,
}

/// Evaluates Maya's elemental DoT synergy combining `Flicker` status-chance scaling, active Phaselock
/// bonus (`+15%` elemental DoT resonance while target is Phaselocked or afflicted by Cataclysm),
/// `Cloud Kill` acid DPS, and Slag `2.0x` amplification on non-Slag DoTs (`UNVERIFIED` host stand-in).
pub fn eval_phaselock_elemental_dot_synergy(
    mods: &LiveMayaSkillModifiers,
    element: DamageElement,
    base_dot_dps: f32,
    base_status_chance: f32,
    phaselock_active: bool,
    target_slagged: bool,
    player_level: u8,
) -> PhaselockElementalSynergy {
    let clean_dps = sanitize_f32(base_dot_dps, 0.0).max(0.0);
    let clean_chance = sanitize_f32(base_status_chance, 0.0).clamp(0.0, 1.0);
    let chance_mult = (1.0 + sanitize_f32(mods.elemental_chance_bonus, 0.0))
        .clamp(MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER);
    let effective_status_chance = (clean_chance * chance_mult).clamp(0.0, 1.0);
    let slag_amplified = target_slagged && !matches!(element, DamageElement::Slag | DamageElement::Normal);
    let slag_mult = if slag_amplified { 2.0 } else { 1.0 };
    let phaselock_dot_mult = if phaselock_active { 1.15 } else { 1.0 };
    let effective_dot_dps = (clean_dps * slag_mult * phaselock_dot_mult).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let mut bonus_cataclysm_dps = 0.0f32;
    if phaselock_active {
        if mods.effective_rank(MayaSkillId::CloudKill) > 0 {
            bonus_cataclysm_dps += mods.cloud_kill_dps(player_level);
        }
        if mods.effective_rank(MayaSkillId::Helios) > 0 {
            let helios_dmg = level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, player_level)
                * f32::from(mods.effective_rank(MayaSkillId::Helios));
            bonus_cataclysm_dps += helios_dmg * 0.35;
        }
    }
    PhaselockElementalSynergy {
        effective_status_chance,
        effective_dot_dps,
        bonus_cataclysm_dps: (bonus_cataclysm_dps * slag_mult).clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
        slag_amplified,
    }
}

/// Lightweight enemy snapshot consumed by Maya's unified Phaselock pipeline and radial skill
/// evaluators (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockEnemySample {
    pub id: u32,
    pub position: [f32; 3],
    pub alive: bool,
    pub target_kind: PhaselockTargetKind,
}

impl PhaselockEnemySample {
    pub const fn new(
        id: u32,
        position: [f32; 3],
        alive: bool,
        target_kind: PhaselockTargetKind,
    ) -> Self {
        Self {
            id,
            position,
            alive,
            target_kind,
        }
    }
}

/// One elemental burst + status application emitted by Maya's `Helios`, `Ruin`, or `Cloud Kill`
/// evaluators (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockElementalApplication {
    pub element: DamageElement,
    pub burst_damage: f32,
    pub status_dps: f32,
    pub status_duration_sec: f32,
    /// Status application probability in `0.0..=1.0` (`1.0` for guaranteed Helios/Ruin procs).
    pub status_chance: f32,
    /// Delay after cast in seconds (`0.0` for immediate boss fallback / Cloud Kill ticks).
    pub delay_sec: f32,
}

/// Per-target singularity pull vector and radial damage produced by [`eval_converge_pull`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConvergeTargetPull {
    pub target_id: u32,
    pub distance_uu: f32,
    /// Bounded inward pull velocity `[vx, vy, vz]` in uu/s (`[0.0; 3]` for unliftable boss neighbors).
    pub pull_velocity_uu_s: [f32; 3],
    /// Bounded radial singularity shockwave damage scaled by `1.13^(level - 1)` and rank.
    pub damage: f32,
}

/// Complete `Converge` singularity evaluation result (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ConvergePullEvent {
    pub center: [f32; 3],
    pub radius_uu: f32,
    pub delay_sec: f32,
    pub with_thoughtlock: bool,
    pub pulls: Vec<ConvergeTargetPull>,
}

/// One affected target inside a radial Cataclysm burst (`Helios`, `Ruin`, `Cloud Kill`; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadialSkillHit {
    pub target_id: u32,
    pub distance_uu: f32,
    /// Falloff multiplier in `0.0..=1.0` (`1.0` for Cataclysm no-falloff bursts).
    pub falloff_scale: f32,
}

/// Unified radial burst payload emitted by [`eval_helios_burst`], [`eval_ruin_burst`], and
/// [`eval_cloud_kill_tick`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct RadialSkillBurstEvent {
    pub center: [f32; 3],
    pub radius_uu: f32,
    pub delay_sec: f32,
    pub applications: Vec<PhaselockElementalApplication>,
    pub hits: Vec<RadialSkillHit>,
}

/// Unified `Sweet Release` healing-orb spawn event emitted when a Phaselocked enemy dies (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweetReleaseEvent {
    pub origin: [f32; 3],
    pub target: [f32; 3],
    pub orb_count: u8,
    pub heal_per_orb: f32,
    pub total_heal: f32,
    pub orb_speed_uu_s: f32,
    pub lifespan_sec: f32,
    pub search_radius_uu: f32,
}

/// Complete unified Phaselock cast outcome covering standard enemy lift/freeze (`5.0 s + Suspension`),
/// unliftable boss instant direct-damage fallback + shorter cooldown, `Wreck`/`Chain Reaction`/`Elated`
/// gating, and `Converge`/`Helios`/`Ruin` radial bursts (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaselockCastPlan {
    pub target_id: u32,
    pub target_kind: PhaselockTargetKind,
    /// True when a standard target is physically lifted & frozen in the orb.
    pub lifts_target: bool,
    /// True when `Thoughtlock` charms a standard target instead of lifting it (`false` on bosses).
    pub charms_target: bool,
    /// World-space Phaselock orb center (lifted `+120 uu` in Z for lifted standard targets, target
    /// center for Thoughtlock charm or unliftable boss instant burst).
    pub orb_position: [f32; 3],
    /// Active lift/charm hold duration in seconds (`5.0 s + Suspension` for standard targets; `0.0` for bosses).
    pub hold_duration_sec: f32,
    /// Cooldown duration in seconds (Quicken-adjusted full cooldown for liftable enemies; shorter
    /// `PHASELOCK_BOSS_COOLDOWN_SCALE * full_cooldown` for unliftable bosses).
    pub cooldown_sec: f32,
    /// Fraction of full cooldown refunded (`0.0` for standard lift; `~0.50` for unliftable boss fallback).
    pub refunded_cooldown_frac: f32,
    /// Instant direct Phaselock burst damage dealt to `target_id` (`0.0` for liftable enemies;
    /// `PHASELOCK_BOSS_BASE_DAMAGE_LV1 * 1.13^(level - 1)` for unliftable bosses).
    pub direct_burst_damage: f32,
    /// Active `Wreck` `(gun_damage_bonus, fire_rate_bonus)` while Phaselock holds a target.
    pub wreck_bonuses: (f32, f32),
    /// Active `Chain Reaction` ricochet probability while Phaselock holds a target.
    pub chain_reaction_chance: f32,
    /// Active `Elated` max-health regeneration fraction/sec while Phaselock holds a target.
    pub elated_health_regen_pct: f32,
    /// `Converge` singularity pull & radial shockwave (`None` if untrained).
    pub converge: Option<ConvergePullEvent>,
    /// `Helios` incendiary nova (`None` if untrained).
    pub helios: Option<RadialSkillBurstEvent>,
    /// `Ruin` Slag / Shock / Corrosive burst (`None` if untrained; Fire stays in `self.helios` so
    /// callers iterating both never double-apply Helios damage).
    pub ruin: Option<RadialSkillBurstEvent>,
}

impl PhaselockCastPlan {
    /// True when Phaselock holds or charms the target for `hold_duration_sec > 0.0`.
    pub const fn is_active_hold(&self) -> bool {
        self.lifts_target || self.charms_target
    }

    /// Returns all combined elemental applications across `Helios` (`Fire`) and `Ruin` (`Slag`,
    /// `Shock`, `Corrosive`) in deterministic order with no duplicate Fire channel.
    pub fn all_elemental_applications(&self) -> Vec<PhaselockElementalApplication> {
        let mut out = Vec::new();
        if let Some(helios) = self.helios.as_ref() {
            out.extend(helios.applications.iter().copied());
        }
        if let Some(ruin) = self.ruin.as_ref() {
            out.extend(ruin.applications.iter().copied());
        }
        out
    }
}

/// Level-scaled instant direct Phaselock burst damage dealt to an unliftable boss
/// (`PHASELOCK_BOSS_BASE_DAMAGE_LV1 * 1.13^(level - 1)`; `UNVERIFIED` host stand-in).
pub fn phaselock_boss_direct_damage(player_level: u8) -> f32 {
    level_scaled_skill_damage(PHASELOCK_BOSS_BASE_DAMAGE_LV1, player_level)
}

/// Shorter cooldown duration started immediately when Phaselock strikes an unliftable boss
/// (`PHASELOCK_BOSS_COOLDOWN_SCALE * mods.phaselock_cooldown(base_cooldown_sec)`; `UNVERIFIED`).
pub fn phaselock_boss_cooldown(mods: &LiveMayaSkillModifiers, base_cooldown_sec: f32) -> f32 {
    let full = mods.phaselock_cooldown(base_cooldown_sec);
    let scaled = full * PHASELOCK_BOSS_COOLDOWN_SCALE;
    if scaled.is_finite() {
        scaled.clamp(MIN_PHASELOCK_COOLDOWN_SEC.min(full), full)
    } else {
        full
    }
}

/// Evaluates Maya's `Converge` singularity pull vectors and bounded radial damage around `center`
/// (`UNVERIFIED` host stand-in).
///
/// Damage scales smoothly by `1.13^(player_level - 1)` and effective skill rank (`1.0x` at rank 1,
/// `+0.25x` per additional rank). Unliftable boss neighbors take radial damage with `[0.0; 3]` pull
/// displacement so bosses are never yanked off their arenas.
pub fn eval_converge_pull(
    mods: &LiveMayaSkillModifiers,
    primary_target_id: Option<u32>,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
    immediate: bool,
) -> Option<ConvergePullEvent> {
    let rank = mods.effective_rank(MayaSkillId::Converge);
    if rank == 0 || !is_finite_pos(center) {
        return None;
    }
    let radius_uu = CONVERGE_PULL_RADIUS_UU;
    let rank_scale = 1.0 + 0.25 * f32::from(rank.saturating_sub(1));
    let damage = (level_scaled_skill_damage(CONVERGE_BASE_DAMAGE_LV1, player_level) * rank_scale)
        .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let mut pulls = Vec::new();
    for &enemy in enemies {
        if !enemy.alive || Some(enemy.id) == primary_target_id || !is_finite_pos(enemy.position) {
            continue;
        }
        let dist = distance_3d(enemy.position, center);
        if !dist.is_finite() || dist > radius_uu {
            continue;
        }
        let pull_velocity_uu_s = if enemy.target_kind == PhaselockTargetKind::UnliftableBoss || dist <= 1e-3 {
            [0.0, 0.0, 0.0]
        } else {
            let dx = f64::from(center[0]) - f64::from(enemy.position[0]);
            let dy = f64::from(center[1]) - f64::from(enemy.position[1]);
            let dz = f64::from(center[2]) - f64::from(enemy.position[2]);
            let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !d.is_finite() || d <= 1e-6 {
                [0.0, 0.0, 0.0]
            } else {
                let proximity = (1.0 - f64::from(dist / radius_uu)).clamp(0.0, 1.0);
                let speed = f64::from(CONVERGE_BASE_PULL_SPEED_UU_S) * (0.45 + 0.55 * proximity);
                let mut vx = (dx / d) * speed;
                let mut vy = (dy / d) * speed;
                let mut vz = (dz / d) * speed + f64::from(CONVERGE_PULL_UPLIFT_UU_S);
                let total = sqrt_f64(vx * vx + vy * vy + vz * vz);
                let cap = f64::from(CONVERGE_MAX_PULL_SPEED_UU_S);
                if total.is_finite() && total > cap {
                    let s = cap / total;
                    vx *= s;
                    vy *= s;
                    vz *= s;
                }
                if vx.is_finite() && vy.is_finite() && vz.is_finite() {
                    [vx as f32, vy as f32, vz as f32]
                } else {
                    [0.0, 0.0, 0.0]
                }
            }
        };
        pulls.push(ConvergeTargetPull {
            target_id: enemy.id,
            distance_uu: dist,
            pull_velocity_uu_s,
            damage,
        });
    }
    pulls.sort_by(|a, b| {
        a.distance_uu
            .total_cmp(&b.distance_uu)
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    Some(ConvergePullEvent {
        center,
        radius_uu,
        delay_sec: if immediate { 0.0 } else { CONVERGE_DELAY_SEC },
        with_thoughtlock: mods.thoughtlock_active(),
        pulls,
    })
}

fn collect_radial_hits(
    center: [f32; 3],
    radius_uu: f32,
    enemies: &[PhaselockEnemySample],
) -> Vec<RadialSkillHit> {
    let mut hits = Vec::new();
    for &enemy in enemies {
        if !enemy.alive || !is_finite_pos(enemy.position) {
            continue;
        }
        let dist = distance_3d(center, enemy.position);
        if !dist.is_finite() || dist > radius_uu {
            continue;
        }
        hits.push(RadialSkillHit {
            target_id: enemy.id,
            distance_uu: dist,
            falloff_scale: 1.0,
        });
    }
    hits.sort_by(|a, b| {
        a.distance_uu
            .total_cmp(&b.distance_uu)
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    hits
}

/// Evaluates Maya's `Helios` fiery nova radial burst and guaranteed Burn status application scaled
/// smoothly by `1.13^(player_level - 1)` and Helios rank (`0..=5`; `UNVERIFIED` host stand-in).
pub fn eval_helios_burst(
    mods: &LiveMayaSkillModifiers,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
    immediate: bool,
) -> Option<RadialSkillBurstEvent> {
    let rank = mods.effective_rank(MayaSkillId::Helios);
    if rank == 0 || !is_finite_pos(center) {
        return None;
    }
    let delay_sec = if immediate { 0.0 } else { HELIOS_DELAY_SEC };
    let burst_damage = (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, player_level)
        * f32::from(rank))
    .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let status_dps = (burst_damage * 0.35).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    Some(RadialSkillBurstEvent {
        center,
        radius_uu: HELIOS_RADIUS_UU,
        delay_sec,
        applications: vec![PhaselockElementalApplication {
            element: DamageElement::Fire,
            burst_damage,
            status_dps,
            status_duration_sec: PHASELOCK_FIRE_STATUS_DURATION_SEC,
            status_chance: 1.0,
            delay_sec,
        }],
        hits: collect_radial_hits(center, HELIOS_RADIUS_UU, enemies),
    })
}

fn eval_ruin_burst_inner(
    mods: &LiveMayaSkillModifiers,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
    immediate: bool,
    include_companion_helios_fire: bool,
) -> Option<RadialSkillBurstEvent> {
    let rank = mods.effective_rank(MayaSkillId::Ruin);
    if rank == 0 || !is_finite_pos(center) {
        return None;
    }
    let rank_scale = 1.0 + 0.25 * f32::from(rank.saturating_sub(1));
    let pulse_damage = (level_scaled_skill_damage(RUIN_BASE_PULSE_DAMAGE_LV1, player_level)
        * rank_scale)
    .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let status_dps = (level_scaled_skill_damage(RUIN_BASE_STATUS_DPS_LV1, player_level)
        * rank_scale)
    .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);

    let mut applications = Vec::with_capacity(4);
    if include_companion_helios_fire {
        let helios_rank = mods.effective_rank(MayaSkillId::Helios);
        if helios_rank > 0 {
            let fire_dmg = (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, player_level)
                * f32::from(helios_rank))
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
            applications.push(PhaselockElementalApplication {
                element: DamageElement::Fire,
                burst_damage: fire_dmg,
                status_dps: (fire_dmg * 0.35).clamp(0.0, MAX_ACTION_SKILL_DAMAGE),
                status_duration_sec: PHASELOCK_FIRE_STATUS_DURATION_SEC,
                status_chance: 1.0,
                delay_sec: if immediate { 0.0 } else { HELIOS_DELAY_SEC },
            });
        }
    }
    applications.push(PhaselockElementalApplication {
        element: DamageElement::Slag,
        burst_damage: pulse_damage,
        status_dps: 0.0,
        status_duration_sec: PHASELOCK_SLAG_STATUS_DURATION_SEC,
        status_chance: 1.0,
        delay_sec: if immediate { 0.0 } else { RUIN_PULSE_DELAYS_SEC[0] },
    });
    applications.push(PhaselockElementalApplication {
        element: DamageElement::Shock,
        burst_damage: pulse_damage,
        status_dps,
        status_duration_sec: PHASELOCK_SHOCK_STATUS_DURATION_SEC,
        status_chance: 1.0,
        delay_sec: if immediate { 0.0 } else { RUIN_PULSE_DELAYS_SEC[1] },
    });
    applications.push(PhaselockElementalApplication {
        element: DamageElement::Corrosive,
        burst_damage: pulse_damage,
        status_dps,
        status_duration_sec: PHASELOCK_CORROSIVE_STATUS_DURATION_SEC,
        status_chance: 1.0,
        delay_sec: if immediate { 0.0 } else { RUIN_PULSE_DELAYS_SEC[2] },
    });

    Some(RadialSkillBurstEvent {
        center,
        radius_uu: RUIN_RADIUS_UU,
        delay_sec: if immediate { 0.0 } else { RUIN_PULSE_DELAYS_SEC[0] },
        applications,
        hits: collect_radial_hits(center, RUIN_RADIUS_UU, enemies),
    })
}

/// Evaluates Maya's `Ruin` multi-elemental Phaselock burst (`Slag`, `Shock`, `Corrosive`, plus
/// companion `Fire` when `Helios` is also trained) scaled smoothly by `1.13^(player_level - 1)`
/// and skill rank (`0..=5`; `UNVERIFIED` host stand-in).
pub fn eval_ruin_burst(
    mods: &LiveMayaSkillModifiers,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
    immediate: bool,
) -> Option<RadialSkillBurstEvent> {
    eval_ruin_burst_inner(mods, center, player_level, enemies, immediate, true)
}

/// Evaluates one corrosive damage tick of Maya's `Cloud Kill` acid cloud around `center`, scaled
/// smoothly by `1.13^(player_level - 1)` and rank (`0..=5`; `UNVERIFIED` host stand-in).
pub fn eval_cloud_kill_tick(
    mods: &LiveMayaSkillModifiers,
    center: [f32; 3],
    player_level: u8,
    tick_dt_sec: f32,
    enemies: &[PhaselockEnemySample],
) -> Option<RadialSkillBurstEvent> {
    if mods.effective_rank(MayaSkillId::CloudKill) == 0
        || !is_finite_pos(center)
        || !tick_dt_sec.is_finite()
        || tick_dt_sec <= 0.0
    {
        return None;
    }
    let dt = tick_dt_sec.clamp(0.0, CLOUD_KILL_DURATION_SEC);
    let dps = mods.cloud_kill_dps(player_level);
    if !dps.is_finite() || dps <= 0.0 {
        return None;
    }
    let tick_damage = (dps * dt).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    Some(RadialSkillBurstEvent {
        center,
        radius_uu: CLOUD_KILL_RADIUS_UU,
        delay_sec: 0.0,
        applications: vec![PhaselockElementalApplication {
            element: DamageElement::Corrosive,
            burst_damage: tick_damage,
            status_dps: dps,
            status_duration_sec: 3.0,
            status_chance: 0.50,
            delay_sec: 0.0,
        }],
        hits: collect_radial_hits(center, CLOUD_KILL_RADIUS_UU, enemies),
    })
}

/// Evaluates Maya's `Sweet Release` life-orb healing burst spawned when a Phaselocked enemy dies
/// (`1..=5` orbs matching invested rank, each healing `15%` of missing health, total capped at
/// missing health; `UNVERIFIED` host stand-in).
pub fn eval_sweet_release_orbs(
    mods: &LiveMayaSkillModifiers,
    dead_target_pos: [f32; 3],
    player_pos: [f32; 3],
    player_health: f32,
    player_max_health: f32,
) -> Option<SweetReleaseEvent> {
    let rank = mods.effective_rank(MayaSkillId::SweetRelease);
    if rank == 0
        || !is_finite_pos(dead_target_pos)
        || !is_finite_pos(player_pos)
        || !player_health.is_finite()
        || !player_max_health.is_finite()
        || player_max_health <= 0.0
    {
        return None;
    }
    let orb_count = rank.clamp(1, 11);
    let clamped_max = player_max_health.clamp(0.0, MAX_BASE_HEALTH);
    let clamped_hp = player_health.clamp(0.0, clamped_max);
    let missing = (clamped_max - clamped_hp).max(0.0);
    let heal_per_orb = (missing * SWEET_RELEASE_HEAL_MISSING_PCT).clamp(0.0, clamped_max);
    let total_heal = (heal_per_orb * f32::from(orb_count)).clamp(0.0, missing);
    Some(SweetReleaseEvent {
        origin: dead_target_pos,
        target: player_pos,
        orb_count,
        heal_per_orb,
        total_heal,
        orb_speed_uu_s: SWEET_RELEASE_ORB_SPEED_UU_S,
        lifespan_sec: SWEET_RELEASE_ORB_LIFESPAN_SEC,
        search_radius_uu: SWEET_RELEASE_SEARCH_RADIUS_UU,
    })
}

/// Evaluates Maya's complete Phaselock cast pipeline against `target`, unifying:
/// - Standard enemy lift/freeze (`5.0 s + Suspension` bonus, or `Thoughtlock` charm) with `Wreck`,
///   `Chain Reaction`, and `Elated` active gating.
/// - Unliftable boss fallback (Knuckle Dragger, Captain Flynt, Boom Bewm, etc.): instant direct
///   Phaselock burst damage + immediate `Converge`/`Helios`/`Ruin` triggers + shorter cooldown.
///
/// `UNVERIFIED` host stand-in.
pub fn eval_phaselock_cast(
    mods: &LiveMayaSkillModifiers,
    target: PhaselockEnemySample,
    player_level: u8,
    base_duration_sec: f32,
    base_cooldown_sec: f32,
    nearby_enemies: &[PhaselockEnemySample],
) -> PhaselockCastPlan {
    let clean_pos = sanitize_pos(target.position);
    let full_cooldown = mods.phaselock_cooldown(base_cooldown_sec);

    match target.target_kind {
        PhaselockTargetKind::StandardLiftable => {
            let charms = mods.thoughtlock_active();
            let lifts = !charms;
            let orb_position = if lifts {
                [clean_pos[0], clean_pos[1], clean_pos[2] + PHASELOCK_LIFT_HEIGHT_UU]
            } else {
                clean_pos
            };
            let hold_duration_sec = mods.phaselock_duration(base_duration_sec);
            let converge = eval_converge_pull(
                mods,
                Some(target.id),
                orb_position,
                player_level,
                nearby_enemies,
                false,
            );
            let helios = eval_helios_burst(mods, orb_position, player_level, nearby_enemies, false);
            let ruin = eval_ruin_burst_inner(
                mods,
                orb_position,
                player_level,
                nearby_enemies,
                false,
                false,
            );
            PhaselockCastPlan {
                target_id: target.id,
                target_kind: PhaselockTargetKind::StandardLiftable,
                lifts_target: lifts,
                charms_target: charms,
                orb_position,
                hold_duration_sec,
                cooldown_sec: full_cooldown,
                refunded_cooldown_frac: 0.0,
                direct_burst_damage: 0.0,
                wreck_bonuses: mods.active_wreck_bonuses(true),
                chain_reaction_chance: mods.chain_reaction_ricochet_chance(true),
                elated_health_regen_pct: sanitize_f32(mods.phaselock_health_regen_pct, 0.0)
                    .clamp(0.0, 1.0),
                converge,
                helios,
                ruin,
            }
        }
        PhaselockTargetKind::UnliftableBoss => {
            let boss_cd = phaselock_boss_cooldown(mods, base_cooldown_sec);
            let refunded = if full_cooldown > 0.0 {
                ((full_cooldown - boss_cd) / full_cooldown).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let direct_burst_damage = phaselock_boss_direct_damage(player_level);
            let converge = eval_converge_pull(
                mods,
                Some(target.id),
                clean_pos,
                player_level,
                nearby_enemies,
                true,
            );
            let helios = eval_helios_burst(mods, clean_pos, player_level, nearby_enemies, true);
            let ruin = eval_ruin_burst_inner(
                mods,
                clean_pos,
                player_level,
                nearby_enemies,
                true,
                false,
            );
            PhaselockCastPlan {
                target_id: target.id,
                target_kind: PhaselockTargetKind::UnliftableBoss,
                lifts_target: false,
                charms_target: false,
                orb_position: clean_pos,
                hold_duration_sec: 0.0,
                cooldown_sec: boss_cd,
                refunded_cooldown_frac: refunded,
                direct_burst_damage,
                wreck_bonuses: (0.0, 0.0),
                chain_reaction_chance: 0.0,
                elated_health_regen_pct: 0.0,
                converge,
                helios,
                ruin,
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 17 Maya Phaselock Depth: Immune-Boss Blast, Converge Stagger, Helios (up to 11/5), Ruin
// Simultaneous Detonation, Sweet Release Homing Orbs, Cloud Kill Tracker, Sub-Sequence Chain Cap,
// & Thoughtlock Faction-Flip Aggro (ALL host curves/radii/caps UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Wave 17 `Converge` radial pull + stagger impulse radius, uu (`UNVERIFIED` host stand-in).
pub const CONVERGE_STAGGER_RADIUS_UU: f32 = 600.0;
/// Maximum normalized stagger impulse emitted by `Converge` (`UNVERIFIED` host stand-in).
pub const CONVERGE_STAGGER_IMPULSE_MAX: f32 = 1.0;
/// Wave 17 `Sweet Release` bounded homing healing orb cap (up to `11/5` with Class Mod; `UNVERIFIED`).
pub const SWEET_RELEASE_MAX_ORBS: u8 = MAX_BOOSTED_SKILL_RANK;
/// Wave 17 `Sweet Release` per-orb heal fraction of player max HP (`15%`; `UNVERIFIED` host stand-in).
pub const SWEET_RELEASE_MAX_HP_FRAC_PER_ORB: f32 = 0.15;
/// Wave 17 `Cloud Kill` lingering acid cloud duration, seconds (`UNVERIFIED` host stand-in).
pub const CLOUD_KILL_WAVE17_DURATION_SEC: f32 = 5.0;
/// Wave 17 `Cloud Kill` internal trigger cooldown on gun hit, seconds (`UNVERIFIED` host stand-in).
pub const CLOUD_KILL_WAVE17_COOLDOWN_SEC: f32 = 1.5;
/// Wave 17 `Cloud Kill` maximum concurrent active acid clouds (`UNVERIFIED` host guardrail).
pub const CLOUD_KILL_MAX_ACTIVE_CLOUDS: usize = 4;
/// Wave 17 `Sub-Sequence` chain-seek target search radius, uu (`UNVERIFIED` host stand-in).
pub const SUB_SEQUENCE_CHAIN_SEEK_RADIUS_UU: f32 = 1200.0;
/// Wave 17 `Sub-Sequence` maximum chain jumps allowed per single Phaselock cast (`UNVERIFIED` guardrail).
pub const SUB_SEQUENCE_MAX_CHAINS_PER_CAST: u8 = 5;
/// Wave 17 `Thoughtlock` nearby enemy aggro-redirect radius, uu (`UNVERIFIED` host stand-in).
pub const THOUGHTLOCK_AGGRO_RADIUS_UU: f32 = 1800.0;

/// Wave 17 Maya Phaselock outcome enum cleanly separating standard lift, `Thoughtlock` faction-flip
/// charm, immune-boss instant heavy blast (`ImmuneBossBlast`), whiff cooldown refund, and not-ready
/// states (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub enum PhaselockOutcome {
    /// Standard liftable enemy suspended in the Phaselock orb.
    Lifted(PhaselockCastPlan),
    /// Standard enemy charmed by `Thoughtlock` (`+4 s` duration, `+3 s` cooldown, faction-flip aggro).
    Thoughtlocked {
        plan: PhaselockCastPlan,
        aggro: ThoughtlockAggroState,
    },
    /// Immune boss (Knuckle Dragger, Boom Bewm, Captain Flynt, Bad Maw, Savage Lee, etc.) resisted
    /// lift and took instant heavy skill-scaled Phaselock blast damage while still triggering
    /// `Helios`, `Converge`, and `Ruin` around the boss with reduced cooldown refund feel.
    ImmuneBossBlast {
        plan: PhaselockCastPlan,
        blast_damage: f32,
        reduced_cooldown_sec: f32,
        refunded_cooldown_frac: f32,
        converge: Option<ConvergePullEvent>,
        helios: Option<RadialSkillBurstEvent>,
        ruin: Option<RadialSkillBurstEvent>,
    },
    /// No valid enemy in range -> short whiff cooldown refund (`UNVERIFIED`).
    Whiffed {
        cooldown_sec: f32,
        refunded_frac: f32,
    },
    /// Action skill is currently active, on cooldown, or not Siren Phaselock.
    NotReady,
}

/// Per-target radial pull vector and stagger impulse emitted by [`eval_converge_stagger_pull`]
/// within `600 uu` (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConvergeStaggerTarget {
    pub target_id: u32,
    pub distance_uu: f32,
    /// Bounded inward radial pull velocity `[vx, vy, vz]` in uu/s (`[0.0; 3]` for unliftable bosses).
    pub pull_velocity_uu_s: [f32; 3],
    /// Normalized stagger impulse in `0.0..=1.0` (`0.0` for unliftable bosses).
    pub stagger_impulse: f32,
    /// Bounded level-scaled radial shockwave damage.
    pub damage: f32,
}

/// Complete Wave 17 `Converge` pull + stagger evaluation within `600 uu` (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct ConvergeStaggerPullEvent {
    pub center: [f32; 3],
    pub radius_uu: f32,
    pub targets: Vec<ConvergeStaggerTarget>,
}

/// Evaluates Maya's `Converge` bounded radial pull vector & stagger impulse (`600 uu`) dragging
/// nearby enemies toward the Phaselocked target (`UNVERIFIED` host stand-in).
///
/// Unliftable boss neighbors take radial damage with zero displacement and zero stagger impulse so
/// bosses cannot be yanked out of their arenas.
pub fn eval_converge_stagger_pull(
    mods: &LiveMayaSkillModifiers,
    primary_target_id: Option<u32>,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
) -> Option<ConvergeStaggerPullEvent> {
    let rank = mods.effective_rank(MayaSkillId::Converge);
    if rank == 0 || !is_finite_pos(center) {
        return None;
    }
    let radius_uu = CONVERGE_STAGGER_RADIUS_UU;
    let rank_scale = 1.0 + 0.25 * f32::from(rank.saturating_sub(1));
    let damage = (level_scaled_skill_damage(CONVERGE_BASE_DAMAGE_LV1, player_level) * rank_scale)
        .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let mut targets = Vec::new();
    for &enemy in enemies {
        if !enemy.alive || Some(enemy.id) == primary_target_id || !is_finite_pos(enemy.position) {
            continue;
        }
        let dist = distance_3d(enemy.position, center);
        if !dist.is_finite() || dist > radius_uu {
            continue;
        }
        let (pull_velocity_uu_s, stagger_impulse) =
            if enemy.target_kind == PhaselockTargetKind::UnliftableBoss || dist <= 1e-3 {
                ([0.0, 0.0, 0.0], 0.0)
            } else {
                let dx = f64::from(center[0]) - f64::from(enemy.position[0]);
                let dy = f64::from(center[1]) - f64::from(enemy.position[1]);
                let dz = f64::from(center[2]) - f64::from(enemy.position[2]);
                let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if !d.is_finite() || d <= 1e-6 {
                    ([0.0, 0.0, 0.0], 0.0)
                } else {
                    let proximity = (1.0 - f64::from(dist / radius_uu)).clamp(0.0, 1.0);
                    let speed =
                        f64::from(CONVERGE_BASE_PULL_SPEED_UU_S) * (0.45 + 0.55 * proximity);
                    let mut vx = (dx / d) * speed;
                    let mut vy = (dy / d) * speed;
                    let mut vz = (dz / d) * speed + f64::from(CONVERGE_PULL_UPLIFT_UU_S);
                    let total = sqrt_f64(vx * vx + vy * vy + vz * vz);
                    let cap = f64::from(CONVERGE_MAX_PULL_SPEED_UU_S);
                    if total.is_finite() && total > cap {
                        let s = cap / total;
                        vx *= s;
                        vy *= s;
                        vz *= s;
                    }
                    let vel = if vx.is_finite() && vy.is_finite() && vz.is_finite() {
                        [vx as f32, vy as f32, vz as f32]
                    } else {
                        [0.0, 0.0, 0.0]
                    };
                    let stagger = ((0.35 + 0.65 * proximity) as f32)
                        .clamp(0.0, CONVERGE_STAGGER_IMPULSE_MAX);
                    (vel, stagger)
                }
            };
        targets.push(ConvergeStaggerTarget {
            target_id: enemy.id,
            distance_uu: dist,
            pull_velocity_uu_s,
            stagger_impulse,
            damage,
        });
    }
    targets.sort_by(|a, b| {
        a.distance_uu
            .total_cmp(&b.distance_uu)
            .then_with(|| a.target_id.cmp(&b.target_id))
    });
    Some(ConvergeStaggerPullEvent {
        center,
        radius_uu,
        targets,
    })
}

/// Fiery detonation blast + burn DoT descriptor emitted by Maya's `Helios` scaled by effective
/// rank up to `11/5` via Class Mods (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct HeliosDetonationDescriptor {
    pub effective_rank: u8,
    pub center: [f32; 3],
    pub radius_uu: f32,
    pub blast_damage: f32,
    pub burn_dps: f32,
    pub burn_duration_sec: f32,
    pub status_chance: f32,
    pub hits: Vec<RadialSkillHit>,
}

/// Evaluates Maya's `Helios` fiery detonation blast + burn DoT descriptor scaled by effective rank
/// (`1..=11` with Class Mod boost; `UNVERIFIED` host stand-in).
pub fn eval_helios_detonation(
    mods: &LiveMayaSkillModifiers,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
) -> Option<HeliosDetonationDescriptor> {
    let effective_rank = mods.effective_rank(MayaSkillId::Helios).min(MAX_BOOSTED_SKILL_RANK);
    if effective_rank == 0 || !is_finite_pos(center) {
        return None;
    }
    let rank_f = f32::from(effective_rank);
    let blast_damage = (level_scaled_skill_damage(HELIOS_BASE_BURST_DAMAGE, player_level) * rank_f)
        .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let burn_dps = (blast_damage * 0.35).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    Some(HeliosDetonationDescriptor {
        effective_rank,
        center,
        radius_uu: HELIOS_RADIUS_UU,
        blast_damage,
        burn_dps,
        burn_duration_sec: PHASELOCK_FIRE_STATUS_DURATION_SEC,
        status_chance: 1.0,
        hits: collect_radial_hits(center, HELIOS_RADIUS_UU, enemies),
    })
}

/// Simultaneous Slag + Shock + Corrosive status detonation emitted by Maya's `Ruin` capstone on
/// Phaselock lock (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct RuinSimultaneousDetonation {
    pub center: [f32; 3],
    pub radius_uu: f32,
    pub slag: PhaselockElementalApplication,
    pub shock: PhaselockElementalApplication,
    pub corrosive: PhaselockElementalApplication,
    pub hits: Vec<RadialSkillHit>,
}

impl RuinSimultaneousDetonation {
    /// Returns all three simultaneous elemental applications `[Slag, Shock, Corrosive]`.
    pub const fn applications(&self) -> [PhaselockElementalApplication; 3] {
        [self.slag, self.shock, self.corrosive]
    }
}

/// Evaluates Maya's `Ruin` capstone as a simultaneous (`delay_sec == 0.0`) Slag + Shock + Corrosive
/// status detonation on Phaselock lock (`UNVERIFIED` host stand-in).
pub fn eval_ruin_simultaneous_detonation(
    mods: &LiveMayaSkillModifiers,
    center: [f32; 3],
    player_level: u8,
    enemies: &[PhaselockEnemySample],
) -> Option<RuinSimultaneousDetonation> {
    let rank = mods.effective_rank(MayaSkillId::Ruin);
    if rank == 0 || !is_finite_pos(center) {
        return None;
    }
    let rank_scale = 1.0 + 0.25 * f32::from(rank.saturating_sub(1));
    let burst_damage = (level_scaled_skill_damage(RUIN_BASE_PULSE_DAMAGE_LV1, player_level)
        * rank_scale)
        .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    let status_dps = (level_scaled_skill_damage(RUIN_BASE_STATUS_DPS_LV1, player_level)
        * rank_scale)
        .clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
    Some(RuinSimultaneousDetonation {
        center,
        radius_uu: RUIN_RADIUS_UU,
        slag: PhaselockElementalApplication {
            element: DamageElement::Slag,
            burst_damage,
            status_dps: 0.0,
            status_duration_sec: PHASELOCK_SLAG_STATUS_DURATION_SEC,
            status_chance: 1.0,
            delay_sec: 0.0,
        },
        shock: PhaselockElementalApplication {
            element: DamageElement::Shock,
            burst_damage,
            status_dps,
            status_duration_sec: PHASELOCK_SHOCK_STATUS_DURATION_SEC,
            status_chance: 1.0,
            delay_sec: 0.0,
        },
        corrosive: PhaselockElementalApplication {
            element: DamageElement::Corrosive,
            burst_damage,
            status_dps,
            status_duration_sec: PHASELOCK_CORROSIVE_STATUS_DURATION_SEC,
            status_chance: 1.0,
            delay_sec: 0.0,
        },
        hits: collect_radial_hits(center, RUIN_RADIUS_UU, enemies),
    })
}

/// Wave 17 `Sweet Release` homing healing orb burst spawned on Phaselocked enemy kill: `1..=5`
/// orbs (up to `11` with Class Mod, bounded cap!), each restoring a percentage of player max HP
/// with total applied heal clamped cleanly to missing health (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweetReleaseHomingOrbBurst {
    pub origin: [f32; 3],
    pub target: [f32; 3],
    pub orb_count: u8,
    pub max_hp_pct_per_orb: f32,
    pub heal_per_orb: f32,
    pub raw_total_heal: f32,
    pub effective_heal: f32,
    pub orb_speed_uu_s: f32,
    pub lifespan_sec: f32,
}

/// Evaluates Maya's Wave 17 `Sweet Release` homing healing orbs on Phaselocked enemy kill
/// (`1..=11` bounded orb cap; each orb restores `15%` of player max HP, effective heal clamped to
/// missing HP; `UNVERIFIED` host stand-in).
pub fn eval_sweet_release_homing_orbs(
    mods: &LiveMayaSkillModifiers,
    dead_target_pos: [f32; 3],
    player_pos: [f32; 3],
    player_health: f32,
    player_max_health: f32,
) -> Option<SweetReleaseHomingOrbBurst> {
    let rank = mods.effective_rank(MayaSkillId::SweetRelease);
    if rank == 0
        || !is_finite_pos(dead_target_pos)
        || !is_finite_pos(player_pos)
        || !player_health.is_finite()
        || !player_max_health.is_finite()
        || player_max_health <= 0.0
    {
        return None;
    }
    let orb_count = rank.clamp(1, SWEET_RELEASE_MAX_ORBS);
    let clamped_max = player_max_health.clamp(0.0, MAX_BASE_HEALTH);
    let clamped_hp = player_health.clamp(0.0, clamped_max);
    let missing = (clamped_max - clamped_hp).max(0.0);
    let heal_per_orb = (clamped_max * SWEET_RELEASE_MAX_HP_FRAC_PER_ORB).clamp(0.0, clamped_max);
    let raw_total_heal = (heal_per_orb * f32::from(orb_count)).clamp(0.0, MAX_BASE_HEALTH);
    let effective_heal = raw_total_heal.clamp(0.0, missing);
    Some(SweetReleaseHomingOrbBurst {
        origin: dead_target_pos,
        target: player_pos,
        orb_count,
        max_hp_pct_per_orb: SWEET_RELEASE_MAX_HP_FRAC_PER_ORB,
        heal_per_orb,
        raw_total_heal,
        effective_heal,
        orb_speed_uu_s: SWEET_RELEASE_ORB_SPEED_UU_S,
        lifespan_sec: SWEET_RELEASE_ORB_LIFESPAN_SEC,
    })
}

/// Bounded multi-cloud `Cloud Kill` tracker supporting `5.0 s` lingering corrosive acid clouds,
/// `1.5 s` internal trigger cooldown on gun hit, and a strict [`CLOUD_KILL_MAX_ACTIVE_CLOUDS`]
/// active cloud cap (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CloudKillTracker {
    active_clouds: Vec<ActiveCloudKillZone>,
    cooldown_remaining_sec: f32,
    max_active_clouds: usize,
}

impl CloudKillTracker {
    /// Creates a ready tracker with [`CLOUD_KILL_MAX_ACTIVE_CLOUDS`] cap (`UNVERIFIED`).
    pub fn new() -> Self {
        Self {
            active_clouds: Vec::new(),
            cooldown_remaining_sec: 0.0,
            max_active_clouds: CLOUD_KILL_MAX_ACTIVE_CLOUDS,
        }
    }

    /// Creates a ready tracker with a custom bounded cap clamped to `1..=CLOUD_KILL_MAX_ACTIVE_CLOUDS`.
    pub fn with_max_clouds(max_clouds: usize) -> Self {
        Self {
            active_clouds: Vec::new(),
            cooldown_remaining_sec: 0.0,
            max_active_clouds: max_clouds.clamp(1, CLOUD_KILL_MAX_ACTIVE_CLOUDS),
        }
    }

    pub fn active_clouds(&self) -> &[ActiveCloudKillZone] {
        &self.active_clouds
    }

    pub fn active_cloud_count(&self) -> usize {
        self.active_clouds.len()
    }

    pub fn cooldown_remaining_sec(&self) -> f32 {
        sanitize_f32(self.cooldown_remaining_sec, 0.0).max(0.0)
    }

    pub const fn max_active_clouds(&self) -> usize {
        self.max_active_clouds
    }

    /// Attempts to spawn a `5.0 s` corrosive acid cloud on gun hit when `Cloud Kill` is trained
    /// and the `1.5 s` internal cooldown is ready (`UNVERIFIED` host stand-in).
    pub fn on_gun_hit(
        &mut self,
        impact_pos: [f32; 3],
        mods: &LiveMayaSkillModifiers,
        player_level: u8,
    ) -> bool {
        if mods.effective_rank(MayaSkillId::CloudKill) == 0
            || self.cooldown_remaining_sec > 0.0
            || !is_finite_pos(impact_pos)
        {
            return false;
        }
        let dps = mods.cloud_kill_dps(player_level);
        if !dps.is_finite() || dps <= 0.0 {
            return false;
        }
        let cap = self.max_active_clouds.clamp(1, CLOUD_KILL_MAX_ACTIVE_CLOUDS);
        while self.active_clouds.len() >= cap {
            self.active_clouds.remove(0);
        }
        self.active_clouds.push(ActiveCloudKillZone {
            origin: impact_pos,
            remaining_sec: CLOUD_KILL_WAVE17_DURATION_SEC,
            tick_accum_sec: 0.0,
            dps,
            radius_uu: CLOUD_KILL_RADIUS_UU,
        });
        self.cooldown_remaining_sec = CLOUD_KILL_WAVE17_COOLDOWN_SEC;
        true
    }

    /// Advances internal cooldown and all active acid clouds by `dt_sec`, emitting bounded corrosive
    /// radial tick bursts and expiring finished clouds. Safe against `NaN`, infinite, zero, and
    /// negative `dt_sec` (`UNVERIFIED` host stand-in).
    pub fn tick(
        &mut self,
        dt_sec: f32,
        enemies: &[PhaselockEnemySample],
    ) -> Vec<RadialSkillBurstEvent> {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return Vec::new();
        }
        let dt = dt_sec.clamp(0.0, MAX_TICK_DT_SEC);
        self.cooldown_remaining_sec = (self.cooldown_remaining_sec - dt).max(0.0);

        let mut events = Vec::new();
        for cloud in &mut self.active_clouds {
            let active_dt = dt.min(cloud.remaining_sec.max(0.0));
            cloud.remaining_sec = (cloud.remaining_sec - dt).max(0.0);
            cloud.tick_accum_sec += active_dt;
            let mut ticks = 0usize;
            while cloud.tick_accum_sec >= CLOUD_KILL_TICK_INTERVAL_SEC && ticks < MAX_SUB_TICKS_PER_STEP
            {
                cloud.tick_accum_sec -= CLOUD_KILL_TICK_INTERVAL_SEC;
                ticks += 1;
                let tick_damage =
                    (cloud.dps * CLOUD_KILL_TICK_INTERVAL_SEC).clamp(0.0, MAX_ACTION_SKILL_DAMAGE);
                events.push(RadialSkillBurstEvent {
                    center: cloud.origin,
                    radius_uu: cloud.radius_uu,
                    delay_sec: 0.0,
                    applications: vec![PhaselockElementalApplication {
                        element: DamageElement::Corrosive,
                        burst_damage: tick_damage,
                        status_dps: cloud.dps,
                        status_duration_sec: 3.0,
                        status_chance: 0.50,
                        delay_sec: 0.0,
                    }],
                    hits: collect_radial_hits(cloud.origin, cloud.radius_uu, enemies),
                });
            }
        }
        self.active_clouds.retain(|c| c.remaining_sec > 0.0);
        events
    }
}

/// Result of a successful `Sub-Sequence` chain-seek jump transferring remaining Phaselock duration
/// to the nearest valid enemy within `1200 uu` (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubSequenceChainSeek {
    pub previous_target_id: u32,
    pub next_target_id: u32,
    pub distance_uu: f32,
    pub transferred_duration_sec: f32,
    pub chain_index: u8,
    pub max_chains: u8,
}

/// Bounded per-cast `Sub-Sequence` chain-seek tracker (`20%..=100%` chance by rank, max chains
/// capped per cast, `1200 uu` seek radius; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubSequenceChainTracker {
    chains_used: u8,
    max_chains: u8,
}

impl Default for SubSequenceChainTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl SubSequenceChainTracker {
    pub const fn new() -> Self {
        Self {
            chains_used: 0,
            max_chains: SUB_SEQUENCE_MAX_CHAINS_PER_CAST,
        }
    }

    pub const fn with_max_chains(max_chains: u8) -> Self {
        let cap = if max_chains == 0 {
            1
        } else if max_chains > SUB_SEQUENCE_MAX_CHAINS_PER_CAST {
            SUB_SEQUENCE_MAX_CHAINS_PER_CAST
        } else {
            max_chains
        };
        Self {
            chains_used: 0,
            max_chains: cap,
        }
    }

    pub fn reset(&mut self) {
        self.chains_used = 0;
    }

    pub const fn chains_used(&self) -> u8 {
        self.chains_used
    }

    pub const fn max_chains(&self) -> u8 {
        self.max_chains
    }

    pub const fn remaining_chains(&self) -> u8 {
        self.max_chains.saturating_sub(self.chains_used)
    }

    /// Returns `Sub-Sequence` chain probability by effective rank (`20%` per rank, `0.0..=1.0`; `UNVERIFIED`).
    pub fn chance_for_rank(rank: u8) -> f32 {
        (f32::from(rank.min(MAX_BOOSTED_SKILL_RANK)) * SUB_SEQUENCE_CHANCE_PER_RANK).clamp(0.0, 1.0)
    }

    /// Attempts to chain Phaselock on kill to the nearest alive liftable enemy within `1200 uu`,
    /// transferring `remaining_duration_sec` and enforcing `self.max_chains` (`UNVERIFIED`).
    pub fn try_chain_seek(
        &mut self,
        mods: &LiveMayaSkillModifiers,
        dead_target_id: u32,
        dead_target_pos: [f32; 3],
        remaining_duration_sec: f32,
        roll_0_to_1: f32,
        enemies: &[PhaselockEnemySample],
    ) -> Option<SubSequenceChainSeek> {
        if self.chains_used >= self.max_chains
            || !is_finite_pos(dead_target_pos)
            || !remaining_duration_sec.is_finite()
            || remaining_duration_sec <= 0.0
            || !roll_0_to_1.is_finite()
        {
            return None;
        }
        let rank = mods.effective_rank(MayaSkillId::SubSequence);
        let chance = Self::chance_for_rank(rank);
        if chance <= 0.0 || roll_0_to_1.clamp(0.0, 1.0) > chance {
            return None;
        }

        let mut best: Option<(u32, f32)> = None;
        for &enemy in enemies {
            if !enemy.alive
                || enemy.id == dead_target_id
                || enemy.target_kind != PhaselockTargetKind::StandardLiftable
                || !is_finite_pos(enemy.position)
            {
                continue;
            }
            let dist = distance_3d(dead_target_pos, enemy.position);
            if !dist.is_finite() || dist > SUB_SEQUENCE_CHAIN_SEEK_RADIUS_UU {
                continue;
            }
            let replace = match best {
                None => true,
                Some((best_id, best_dist)) => {
                    dist < best_dist || (dist == best_dist && enemy.id < best_id)
                }
            };
            if replace {
                best = Some((enemy.id, dist));
            }
        }

        let (next_target_id, distance_uu) = best?;
        self.chains_used = self.chains_used.saturating_add(1);
        Some(SubSequenceChainSeek {
            previous_target_id: dead_target_id,
            next_target_id,
            distance_uu,
            transferred_duration_sec: remaining_duration_sec.clamp(0.0, MAX_PHASELOCK_DURATION_SEC),
            chain_index: self.chains_used,
            max_chains: self.max_chains,
        })
    }
}

/// Faction-flip aggro state produced by Maya's `Thoughtlock` capstone (`+4 s` duration, `+3 s`
/// cooldown), causing nearby enemies to prioritize the Thoughtlocked target (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct ThoughtlockAggroState {
    pub charmed_target_id: u32,
    pub faction_flipped: bool,
    pub duration_delta_sec: f32,
    pub cooldown_delta_sec: f32,
    pub threat_priority_bonus: f32,
    pub aggro_radius_uu: f32,
    pub prioritized_by_enemy_ids: Vec<u32>,
}

/// Evaluates Maya's `Thoughtlock` faction-flip aggro state for a charmed standard enemy and
/// collects sorted IDs of nearby alive enemies within `1800 uu` that now prioritize attacking it
/// (`UNVERIFIED` host stand-in).
pub fn eval_thoughtlock_aggro(
    mods: &LiveMayaSkillModifiers,
    charmed_target: PhaselockEnemySample,
    nearby_enemies: &[PhaselockEnemySample],
) -> Option<ThoughtlockAggroState> {
    if !mods.thoughtlock_active()
        || !charmed_target.alive
        || charmed_target.target_kind != PhaselockTargetKind::StandardLiftable
        || !is_finite_pos(charmed_target.position)
    {
        return None;
    }
    let mut prioritized = Vec::new();
    for &enemy in nearby_enemies {
        if !enemy.alive || enemy.id == charmed_target.id || !is_finite_pos(enemy.position) {
            continue;
        }
        let dist = distance_3d(charmed_target.position, enemy.position);
        if dist.is_finite() && dist <= THOUGHTLOCK_AGGRO_RADIUS_UU {
            prioritized.push((dist, enemy.id));
        }
    }
    prioritized.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    Some(ThoughtlockAggroState {
        charmed_target_id: charmed_target.id,
        faction_flipped: true,
        duration_delta_sec: THOUGHTLOCK_DURATION_ADD_SEC,
        cooldown_delta_sec: THOUGHTLOCK_COOLDOWN_ADD_SEC,
        threat_priority_bonus: THOUGHTLOCK_THREAT_PRIORITY_ADD,
        aggro_radius_uu: THOUGHTLOCK_AGGRO_RADIUS_UU,
        prioritized_by_enemy_ids: prioritized.into_iter().map(|(_, id)| id).collect(),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// BL2 Elemental × Defense Matrix, Slag Amplification, Type A/B Crit Scaling & Shield-Overflow Splitter
// ---------------------------------------------------------------------------------------------------------------

/// Borderlands 2 playthrough difficulty tier controlling elemental surface matching and Slag
/// amplification (`UNVERIFIED` except NVHM Flesh Fire `1.5x` & Corrosive `0.9x` noted in
/// `docs/verification/WEAPON_PROJECTILES.md:102`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Bl2PlaythroughMode {
    #[default]
    Normal,
    Tvhm,
    Uvhm,
}

/// Parameterized Slag damage amplification multipliers (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bl2SlagConfig {
    /// Multiplier for non-Slag damage against a slagged target (`2.0x` Normal/TVHM, `3.0x` UVHM).
    pub non_slag_mult: f32,
    /// Multiplier for Slag damage against an already-slagged target (`1.0x` Normal/TVHM, `1.5x` UVHM).
    pub slag_vs_slag_mult: f32,
}

impl Bl2SlagConfig {
    /// Returns Borderlands 2's canonical Slag amplification configuration for `mode` (`UNVERIFIED`).
    pub const fn for_mode(mode: Bl2PlaythroughMode) -> Self {
        match mode {
            Bl2PlaythroughMode::Normal | Bl2PlaythroughMode::Tvhm => Self {
                non_slag_mult: 2.0,
                slag_vs_slag_mult: 1.0,
            },
            Bl2PlaythroughMode::Uvhm => Self {
                non_slag_mult: 3.0,
                slag_vs_slag_mult: 1.5,
            },
        }
    }
}

/// Critical hit parameters modeling BL2's Type A (additive) and Type B (multiplicative) critical
/// hit bonuses (`UNVERIFIED` except base `2.0x` crit multiplier in `NATIVE_COMBAT_GROUNDWORK.md`
/// section 3.4 and live `Mind's Eye` linear grade scaling).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bl2CritParams {
    pub is_crit: bool,
    /// Anatomical base critical hit multiplier (`2.0` default for bullets and melee).
    pub base_crit_mult: f32,
    /// Additive weapon card / barrel critical bonus fraction (Type A, e.g. `+1.0` for `+100%` sniper).
    pub weapon_crit_bonus_type_a: f32,
    /// Additive skill / Class Mod / Badass Rank critical bonus fraction (Type A, e.g. Mind's Eye `+0.25`).
    pub skill_crit_bonus_type_a: f32,
    /// Multiplicative Type B critical bonus fraction (e.g. `+0.15` Jakobs innate crit bonus).
    pub multiplicative_crit_bonus_type_b: f32,
    /// Optional BL2 weapon-class critical hit penalty divisor (`1.0` default; e.g. `1.2` for vanilla AR `-20%`).
    pub crit_penalty_divisor: f32,
}

impl Default for Bl2CritParams {
    fn default() -> Self {
        Self {
            is_crit: false,
            base_crit_mult: 2.0,
            weapon_crit_bonus_type_a: 0.0,
            skill_crit_bonus_type_a: 0.0,
            multiplicative_crit_bonus_type_b: 0.0,
            crit_penalty_divisor: 1.0,
        }
    }
}

impl Bl2CritParams {
    /// Convenience constructor for a non-critical hit (`1.0x`).
    pub const fn non_crit() -> Self {
        Self {
            is_crit: false,
            base_crit_mult: 2.0,
            weapon_crit_bonus_type_a: 0.0,
            skill_crit_bonus_type_a: 0.0,
            multiplicative_crit_bonus_type_b: 0.0,
            crit_penalty_divisor: 1.0,
        }
    }

    /// Convenience constructor for a standard critical hit (`base = 2.0`) with weapon Type A,
    /// skill Type A, and optional Type B bonuses.
    pub const fn crit(
        weapon_crit_bonus_type_a: f32,
        skill_crit_bonus_type_a: f32,
        multiplicative_crit_bonus_type_b: f32,
    ) -> Self {
        Self {
            is_crit: true,
            base_crit_mult: 2.0,
            weapon_crit_bonus_type_a,
            skill_crit_bonus_type_a,
            multiplicative_crit_bonus_type_b,
            crit_penalty_divisor: 1.0,
        }
    }
}

/// Complete input bundle for [`eval_bl2_damage_multiplier`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bl2DamageMultiplierInput {
    pub mode: Bl2PlaythroughMode,
    pub element: DamageElement,
    pub surface: TargetSurface,
    pub target_slagged: bool,
    /// Optional explicit Slag amplification override (`None` uses [`Bl2SlagConfig::for_mode`]).
    pub slag_override: Option<Bl2SlagConfig>,
    pub crit: Bl2CritParams,
    /// True for lingering elemental status DoT ticks (cannot critically strike in BL2).
    pub is_status_dot: bool,
}

/// Decomposed damage multiplier breakdown returned by [`eval_bl2_damage_multiplier`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bl2DamageMultiplierBreakdown {
    pub surface_mult: f32,
    pub slag_mult: f32,
    pub crit_mult: f32,
    pub total_mult: f32,
}

/// Authoritative 6 × 3 Borderlands 2 Elemental × Defense surface multiplier table across Normal
/// (NVHM) and TVHM/UVHM modes.
///
/// Verification status: NVHM Flesh Fire (`1.5x`) and Corrosive (`0.9x`) match live notes in
/// `docs/verification/WEAPON_PROJECTILES.md:102`; all other NVHM/TVHM/UVHM cells are **UNVERIFIED**
/// in the running game.
pub const fn bl2_element_surface_multiplier(
    mode: Bl2PlaythroughMode,
    element: DamageElement,
    surface: TargetSurface,
) -> f32 {
    match mode {
        Bl2PlaythroughMode::Normal => match (element, surface) {
            (DamageElement::Normal, TargetSurface::Flesh) => 1.0,
            (DamageElement::Normal, TargetSurface::Shield) => 1.0,
            (DamageElement::Normal, TargetSurface::Armor) => 0.8,
            (DamageElement::Fire, TargetSurface::Flesh) => 1.5,
            (DamageElement::Fire, TargetSurface::Shield) => 0.75,
            (DamageElement::Fire, TargetSurface::Armor) => 0.75,
            (DamageElement::Shock, TargetSurface::Flesh) => 1.0,
            (DamageElement::Shock, TargetSurface::Shield) => 2.0,
            (DamageElement::Shock, TargetSurface::Armor) => 1.0,
            (DamageElement::Corrosive, TargetSurface::Flesh) => 0.9,
            (DamageElement::Corrosive, TargetSurface::Shield) => 0.75,
            (DamageElement::Corrosive, TargetSurface::Armor) => 1.5,
            (DamageElement::Slag, TargetSurface::Flesh) => 1.0,
            (DamageElement::Slag, TargetSurface::Shield) => 1.0,
            (DamageElement::Slag, TargetSurface::Armor) => 1.0,
            (DamageElement::Explosive, TargetSurface::Flesh) => 1.0,
            (DamageElement::Explosive, TargetSurface::Shield) => 0.8,
            (DamageElement::Explosive, TargetSurface::Armor) => 1.0,
        },
        Bl2PlaythroughMode::Tvhm | Bl2PlaythroughMode::Uvhm => match (element, surface) {
            (DamageElement::Normal, TargetSurface::Flesh) => 1.0,
            (DamageElement::Normal, TargetSurface::Shield) => 1.0,
            (DamageElement::Normal, TargetSurface::Armor) => 0.8,
            (DamageElement::Fire, TargetSurface::Flesh) => 1.75,
            (DamageElement::Fire, TargetSurface::Shield) => 0.4,
            (DamageElement::Fire, TargetSurface::Armor) => 0.4,
            (DamageElement::Shock, TargetSurface::Flesh) => 1.0,
            (DamageElement::Shock, TargetSurface::Shield) => 2.5,
            (DamageElement::Shock, TargetSurface::Armor) => 1.0,
            (DamageElement::Corrosive, TargetSurface::Flesh) => 0.6,
            (DamageElement::Corrosive, TargetSurface::Shield) => 0.4,
            (DamageElement::Corrosive, TargetSurface::Armor) => 1.75,
            (DamageElement::Slag, TargetSurface::Flesh) => 1.0,
            (DamageElement::Slag, TargetSurface::Shield) => 1.0,
            (DamageElement::Slag, TargetSurface::Armor) => 1.0,
            (DamageElement::Explosive, TargetSurface::Flesh) => 1.0,
            (DamageElement::Explosive, TargetSurface::Shield) => 0.8,
            (DamageElement::Explosive, TargetSurface::Armor) => 1.0,
        },
    }
}

/// Evaluates BL2's Slag amplification multiplier (`1.0` when not slagged; `2.0x` non-Slag / `1.0x`
/// Slag-vs-Slag in Normal/TVHM; `3.0x` non-Slag / `1.5x` Slag-vs-Slag in UVHM; cleanly
/// overridable via `override_cfg`; `UNVERIFIED`).
pub fn bl2_slag_multiplier(
    mode: Bl2PlaythroughMode,
    element: DamageElement,
    target_slagged: bool,
    override_cfg: Option<Bl2SlagConfig>,
) -> f32 {
    if !target_slagged {
        return 1.0;
    }
    let cfg = override_cfg.unwrap_or_else(|| Bl2SlagConfig::for_mode(mode));
    let raw = if element == DamageElement::Slag {
        cfg.slag_vs_slag_mult
    } else {
        cfg.non_slag_mult
    };
    sanitize_positive_clamped(raw, 1.0, MIN_STAT_MULTIPLIER, MAX_STAT_MULTIPLIER)
}

/// Evaluates BL2's critical hit multiplier combining `base_crit_mult`, additive Type A weapon +
/// skill bonuses, multiplicative Type B bonus, and optional weapon-class penalty divisor
/// (`UNVERIFIED` beyond base `2.0x` and live `Mind's Eye` linear grade scaling).
///
/// Status DoT ticks (`is_status_dot == true`) and non-crits (`!crit.is_crit`) always return `1.0`.
pub fn bl2_crit_multiplier(crit: Bl2CritParams, is_status_dot: bool) -> f32 {
    if !crit.is_crit || is_status_dot {
        return 1.0;
    }
    let base = sanitize_positive_clamped(crit.base_crit_mult, 2.0, 0.1, 20.0);
    let type_a_weapon = sanitize_f32(crit.weapon_crit_bonus_type_a, 0.0).clamp(-0.9, 20.0);
    let type_a_skill = sanitize_f32(crit.skill_crit_bonus_type_a, 0.0).clamp(-0.9, 20.0);
    let type_a_mult = (1.0 + type_a_weapon + type_a_skill).clamp(0.1, 40.0);
    let type_b_mult = (1.0 + sanitize_f32(crit.multiplicative_crit_bonus_type_b, 0.0).clamp(-0.9, 20.0))
        .clamp(0.1, 20.0);
    let divisor = sanitize_positive_clamped(crit.crit_penalty_divisor, 1.0, 0.1, 10.0);
    let raw = (base * type_a_mult * type_b_mult) / divisor;
    if raw.is_finite() {
        raw.clamp(0.1, 100.0)
    } else {
        base
    }
}

/// Authoritative BL2 damage multiplier evaluator combining Elemental × Defense surface scaling
/// (`Normal`/`TVHM`/`UVHM`), Slag amplification, and Type A/B critical-hit scaling (`UNVERIFIED`
/// host stand-in).
pub fn eval_bl2_damage_multiplier(input: Bl2DamageMultiplierInput) -> Bl2DamageMultiplierBreakdown {
    let surface_mult = bl2_element_surface_multiplier(input.mode, input.element, input.surface);
    let slag_mult = bl2_slag_multiplier(
        input.mode,
        input.element,
        input.target_slagged,
        input.slag_override,
    );
    let crit_mult = bl2_crit_multiplier(input.crit, input.is_status_dot);
    let raw_total = surface_mult * slag_mult * crit_mult;
    let total_mult = if raw_total.is_finite() {
        raw_total.clamp(0.0, 1_000.0)
    } else {
        1.0
    };
    Bl2DamageMultiplierBreakdown {
        surface_mult,
        slag_mult,
        crit_mult,
        total_mult,
    }
}

/// Output of [`apply_damage_through_shield_and_armor`] detailing shield absorption, unconsumed
/// overflow fraction carried into Flesh/Armor, and remaining defensive pools (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShieldArmorDamageSplit {
    /// Damage absorbed by the target's Shield layer (`0.0` if unshielded or bypassed).
    pub shield_damage: f32,
    /// Full post-multiplier damage dealt to the underlying Flesh/Armor health pool (uncapped for
    /// floating damage readout).
    pub health_damage: f32,
    /// Actual health points deducted from `health_current` (`health_damage.min(health_current)`).
    pub applied_health_damage: f32,
    /// Combined damage displayed (`shield_damage + health_damage`).
    pub total_damage: f32,
    pub remaining_shield: f32,
    pub remaining_health: f32,
    /// Fraction of the pre-surface shot (`0.0..=1.0`) left unconsumed after the shield layer.
    pub overflow_fraction: f32,
    pub shield_broken: bool,
    pub killed: bool,
    pub shield_mult: f32,
    pub health_surface_mult: f32,
    pub slag_mult: f32,
    pub crit_mult: f32,
}

/// Splits a single incoming hit cleanly across a target's Shield layer and underlying Flesh/Armor
/// health pool using BL2's two-stage overflow rule (`NATIVE_DAMAGE_DEATH.md` steps 10 & 12;
/// `UNVERIFIED` host stand-in).
///
/// When a massive Shock shot breaks a target's shield with the `2.0x` (Normal) / `2.5x` (TVHM/UVHM)
/// Shield multiplier, ONLY the remaining unconsumed raw damage fraction
/// `(effective_shield_dmg - shield_absorbed) / shield_mult` carries into the target's underlying
/// `Flesh` or `Armor` pool with that underlying surface's multiplier.
#[allow(clippy::too_many_arguments)]
pub fn apply_damage_through_shield_and_armor(
    raw_damage: f32,
    element: DamageElement,
    mode: Bl2PlaythroughMode,
    shield_current: f32,
    health_current: f32,
    underlying_surface: TargetSurface,
    target_slagged: bool,
    crit: Bl2CritParams,
    is_status_dot: bool,
    bypasses_shield: bool,
) -> ShieldArmorDamageSplit {
    let shield_start = if shield_current.is_finite() {
        shield_current.clamp(0.0, MAX_BASE_HEALTH * 100.0)
    } else {
        0.0
    };
    let health_start = if health_current.is_finite() {
        health_current.clamp(0.0, MAX_BASE_HEALTH * 100.0)
    } else {
        0.0
    };
    let shield_mult = bl2_element_surface_multiplier(mode, element, TargetSurface::Shield);
    let health_surface_mult = bl2_element_surface_multiplier(mode, element, underlying_surface);
    let slag_mult = bl2_slag_multiplier(mode, element, target_slagged, None);
    let crit_mult = bl2_crit_multiplier(crit, is_status_dot);

    if !raw_damage.is_finite() || raw_damage <= 0.0 {
        return ShieldArmorDamageSplit {
            shield_damage: 0.0,
            health_damage: 0.0,
            applied_health_damage: 0.0,
            total_damage: 0.0,
            remaining_shield: shield_start,
            remaining_health: health_start,
            overflow_fraction: 0.0,
            shield_broken: false,
            killed: false,
            shield_mult,
            health_surface_mult,
            slag_mult,
            crit_mult,
        };
    }

    let pre_surface_damage = (raw_damage * slag_mult * crit_mult).clamp(0.0, MAX_ACTION_SKILL_DAMAGE * 10.0);

    let mut remaining_shield = shield_start;
    let mut shield_damage = 0.0f32;
    let mut shield_broken = false;
    let mut overflow_fraction = 1.0f32;
    let mut remaining_pre_surface = pre_surface_damage;

    if !bypasses_shield && shield_start > 0.0 {
        let effective_shield_dmg = pre_surface_damage * shield_mult;
        if effective_shield_dmg <= shield_start {
            shield_damage = effective_shield_dmg;
            remaining_shield = (shield_start - effective_shield_dmg).max(0.0);
            shield_broken = remaining_shield <= 1e-6;
            if shield_broken {
                remaining_shield = 0.0;
            }
            overflow_fraction = 0.0;
            remaining_pre_surface = 0.0;
        } else {
            shield_damage = shield_start;
            remaining_shield = 0.0;
            shield_broken = true;
            if effective_shield_dmg > 0.0 && shield_mult > 0.0 {
                let unabsorbed_effective = (effective_shield_dmg - shield_start).max(0.0);
                overflow_fraction = (unabsorbed_effective / effective_shield_dmg).clamp(0.0, 1.0);
                remaining_pre_surface = (unabsorbed_effective / shield_mult).max(0.0);
            } else {
                overflow_fraction = 0.0;
                remaining_pre_surface = 0.0;
            }
        }
    }

    let mut health_damage = 0.0f32;
    let mut applied_health_damage = 0.0f32;
    let mut remaining_health = health_start;
    if remaining_pre_surface > 0.0 && health_start > 0.0 {
        let eff_health = (remaining_pre_surface * health_surface_mult)
            .clamp(0.0, MAX_ACTION_SKILL_DAMAGE * 10.0);
        health_damage = eff_health;
        applied_health_damage = eff_health.min(health_start);
        remaining_health = (health_start - applied_health_damage).max(0.0);
        if remaining_health <= 1e-6 {
            remaining_health = 0.0;
        }
    }
    let killed = health_start > 0.0 && remaining_health <= 0.0;
    let total_damage = (shield_damage + health_damage).clamp(0.0, MAX_ACTION_SKILL_DAMAGE * 10.0);

    ShieldArmorDamageSplit {
        shield_damage,
        health_damage,
        applied_health_damage,
        total_damage,
        remaining_shield,
        remaining_health,
        overflow_fraction,
        shield_broken,
        killed,
        shield_mult,
        health_surface_mult,
        slag_mult,
        crit_mult,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Deterministic Melee Lunge Assist & Physical Knockback Vector Helpers (UNVERIFIED host stand-ins)
// ---------------------------------------------------------------------------------------------------------------

/// Candidate enemy target inspected by [`compute_melee_lunge_step`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeleeLungeTarget {
    pub id: u32,
    pub position: [f32; 3],
    pub radius_uu: f32,
    pub alive: bool,
}

impl MeleeLungeTarget {
    /// Creates a candidate with BL2's default `36.0 uu` enemy capsule radius (`UNVERIFIED`).
    pub const fn new(id: u32, position: [f32; 3], alive: bool) -> Self {
        Self {
            id,
            position,
            radius_uu: 36.0,
            alive,
        }
    }
}

/// Deterministic short forward melee lunge step toward an aimed enemy (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeleeLungeStep {
    pub target_id: u32,
    /// World-space horizontal displacement `[dx, dy, 0.0]` in Unreal units.
    pub delta_uu: [f32; 3],
    /// Equivalent launch velocity `[vx, vy, 0.0]` in uu/s over `duration_sec`.
    pub velocity_uu_s: [f32; 3],
    pub duration_sec: f32,
    pub target_distance_uu: f32,
    pub aim_dot: f32,
}

/// Selects the best centered alive enemy inside the player's aiming cone within
/// `max_lunge_range_uu` (`~200 uu`) and returns a bounded, standoff-safe forward lunge step
/// (`UNVERIFIED` host stand-in).
///
/// Ignores dead targets, non-finite coordinates, targets behind or outside the `45°` half-angle
/// aim cone, targets with excessive vertical offset (`> 140 uu`), and targets beyond range.
pub fn compute_melee_lunge_step(
    player_pos: [f32; 3],
    look_dir: [f32; 3],
    targets: &[MeleeLungeTarget],
    max_lunge_range_uu: f32,
) -> Option<MeleeLungeStep> {
    if !is_finite_pos(player_pos)
        || !is_finite_pos(look_dir)
        || !max_lunge_range_uu.is_finite()
        || max_lunge_range_uu <= 0.0
    {
        return None;
    }
    let lx = f64::from(look_dir[0]);
    let ly = f64::from(look_dir[1]);
    let lz = f64::from(look_dir[2]);
    let look_len = sqrt_f64(lx * lx + ly * ly + lz * lz);
    if !look_len.is_finite() || look_len <= 1e-6 {
        return None;
    }
    let nx = lx / look_len;
    let ny = ly / look_len;
    let nz = lz / look_len;
    let max_range = f64::from(max_lunge_range_uu.clamp(1.0, 600.0));

    let mut best: Option<(MeleeLungeTarget, f64, f64, f64)> = None;
    for &t in targets {
        if !t.alive || !is_finite_pos(t.position) {
            continue;
        }
        let dx = f64::from(t.position[0]) - f64::from(player_pos[0]);
        let dy = f64::from(t.position[1]) - f64::from(player_pos[1]);
        let dz = f64::from(t.position[2]) - f64::from(player_pos[2]);
        if dz.abs() > f64::from(MELEE_LUNGE_MAX_VERTICAL_DELTA_UU) {
            continue;
        }
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        if !dist.is_finite() || dist > max_range {
            continue;
        }
        let aim_dot = if dist <= 1e-4 {
            1.0
        } else {
            (dx * nx + dy * ny + dz * nz) / dist
        };
        if !aim_dot.is_finite() || aim_dot < f64::from(MELEE_LUNGE_CONE_MIN_DOT) {
            continue;
        }
        // Favor enemies closest to the crosshair center, breaking ties toward nearer targets then lowest id.
        let score = aim_dot - 0.15 * (dist / max_range);
        let replace = match best {
            None => true,
            Some((prev, prev_score, _, _)) => {
                score > prev_score || ((score - prev_score).abs() <= 1e-12 && t.id < prev.id)
            }
        };
        if replace {
            best = Some((t, score, dist, aim_dot));
        }
    }

    let (chosen, _, dist, aim_dot) = best?;
    let dx = f64::from(chosen.position[0]) - f64::from(player_pos[0]);
    let dy = f64::from(chosen.position[1]) - f64::from(player_pos[1]);
    let horiz = sqrt_f64(dx * dx + dy * dy);
    let target_radius = sanitize_f32(chosen.radius_uu, 36.0).clamp(0.0, 120.0);
    let standoff = (36.0 + target_radius).clamp(MELEE_LUNGE_MIN_STANDOFF_UU, 160.0);
    let step_dist = if horiz.is_finite() {
        (horiz - f64::from(standoff))
            .max(0.0)
            .min(f64::from(MELEE_LUNGE_MAX_STEP_UU))
    } else {
        0.0
    };
    let delta_uu = if horiz.is_finite() && horiz > 1e-4 && step_dist > 0.0 {
        let sx = (dx / horiz) * step_dist;
        let sy = (dy / horiz) * step_dist;
        if sx.is_finite() && sy.is_finite() {
            [sx as f32, sy as f32, 0.0]
        } else {
            [0.0, 0.0, 0.0]
        }
    } else {
        [0.0, 0.0, 0.0]
    };
    let velocity_uu_s = [
        delta_uu[0] / MELEE_LUNGE_DURATION_SEC,
        delta_uu[1] / MELEE_LUNGE_DURATION_SEC,
        0.0,
    ];
    Some(MeleeLungeStep {
        target_id: chosen.id,
        delta_uu,
        velocity_uu_s,
        duration_sec: MELEE_LUNGE_DURATION_SEC,
        target_distance_uu: dist as f32,
        aim_dot: aim_dot.clamp(-1.0, 1.0) as f32,
    })
}

/// Computes a deterministic, NaN-safe, speed-capped knockback velocity `[vx, vy, vz]` in uu/s
/// pushing `target_pos` horizontally away from `origin` at `force_uu_s` with vertical launch
/// `up_lift_uu_s` (`UNVERIFIED` host stand-in).
///
/// Coincident `origin == target_pos` yields zero horizontal impulse (only clamped `up_lift_uu_s`),
/// and non-finite coordinates yield `[0.0, 0.0, 0.0]`. Total 3D speed is capped at
/// [`MAX_KNOCKBACK_SPEED_UU_S`].
pub fn compute_knockback_velocity(
    origin: [f32; 3],
    target_pos: [f32; 3],
    force_uu_s: f32,
    up_lift_uu_s: f32,
) -> [f32; 3] {
    if !is_finite_pos(origin) || !is_finite_pos(target_pos) {
        return [0.0, 0.0, 0.0];
    }
    let force = if force_uu_s.is_finite() {
        force_uu_s.clamp(0.0, MAX_KNOCKBACK_SPEED_UU_S)
    } else {
        0.0
    };
    let lift = if up_lift_uu_s.is_finite() {
        up_lift_uu_s.clamp(-MAX_KNOCKBACK_UPLIFT_UU_S, MAX_KNOCKBACK_UPLIFT_UU_S)
    } else {
        0.0
    };
    if force == 0.0 && lift == 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let dx = f64::from(target_pos[0]) - f64::from(origin[0]);
    let dy = f64::from(target_pos[1]) - f64::from(origin[1]);
    let horiz = sqrt_f64(dx * dx + dy * dy);
    let (mut vx, mut vy) = if horiz.is_finite() && horiz > 1e-6 {
        ((dx / horiz) * f64::from(force), (dy / horiz) * f64::from(force))
    } else {
        (0.0, 0.0)
    };
    let mut vz = f64::from(lift);
    let speed = sqrt_f64(vx * vx + vy * vy + vz * vz);
    if !speed.is_finite() {
        return [0.0, 0.0, 0.0];
    }
    let cap = f64::from(MAX_KNOCKBACK_SPEED_UU_S);
    if speed > cap {
        let scale = cap / speed;
        vx *= scale;
        vy *= scale;
        vz *= scale;
    }
    if vx.is_finite() && vy.is_finite() && vz.is_finite() {
        [vx as f32, vy as f32, vz as f32]
    } else {
        [0.0, 0.0, 0.0]
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Elemental DoT Tick Damage Resolution & Throttled Audio / VFX Feedback (UNVERIFIED host tunings)
// ---------------------------------------------------------------------------------------------------------------

/// Upper safety clamp for a single elemental DoT tick damage value (`UNVERIFIED` host guardrail).
pub const MAX_STATUS_DOT_TICK_DAMAGE: f64 = 1_000_000.0;

/// Minimum global per-element cooldown (seconds) between elemental DoT tick crackle/sizzle audio
/// cues so multiple burning, electrocuted, or corroding enemies never audio-spam (`UNVERIFIED`
/// host tuning against the running game).
pub const DOT_TICK_AUDIO_COOLDOWN_SEC: f32 = 0.35;

/// Minimum per-(target, element) cooldown (seconds) between elemental DoT tick VFX bursts so rapid
/// 60 Hz continuous ticks emit clean periodic ember/arc/splatter/droplet puffs without particle
/// spam (`UNVERIFIED` host tuning against the running game).
pub const DOT_TICK_VFX_COOLDOWN_SEC: f32 = 0.25;

/// Minimum per-(target, element) cooldown (seconds) between floating elemental tick damage numbers
/// accumulated from continuous 60 Hz world-encounter DoTs (`UNVERIFIED` host tuning matching BL2's
/// `0.33 s` DoT clock).
pub const DOT_TICK_DAMAGE_NUMBER_COOLDOWN_SEC: f32 = 0.33;

/// Hard cap on tracked per-(target, element) DoT throttle entries (`UNVERIFIED` host guardrail).
const MAX_DOT_FX_TRACKED_ENTRIES: usize = 128;

/// Evaluates finite, non-negative, clamped elemental DoT tick damage applying Borderlands 2 Slag
/// (`2.0x` Normal/TVHM, `3.0x` UVHM, `1.0x`/`1.5x` Slag-vs-Slag) and Elemental × Defense surface
/// multipliers (`Fire` vs `Flesh`, `Shock` vs `Shield`, `Corrosive` vs `Armor`).
///
/// Returns `0.0` for NaN, infinite, or non-positive `base_tick_damage`.
/// Verification status: NVHM Flesh Fire (`1.5x`), Corrosive (`0.9x`), and Slag (`2.0x`) match
/// `docs/verification/WEAPON_PROJECTILES.md`; all other table cells and UVHM scaling remain
/// **UNVERIFIED** in the running game.
pub fn eval_status_dot_tick_damage(
    base_tick_damage: f64,
    element: DamageElement,
    surface: TargetSurface,
    target_slagged: bool,
    mode: Bl2PlaythroughMode,
) -> f64 {
    if !base_tick_damage.is_finite() || base_tick_damage <= 0.0 {
        return 0.0;
    }
    let slag_mult = f64::from(bl2_slag_multiplier(mode, element, target_slagged, None));
    let surf_mult = f64::from(bl2_element_surface_multiplier(mode, element, surface));
    if !slag_mult.is_finite() || slag_mult < 0.0 || !surf_mult.is_finite() || surf_mult < 0.0 {
        return 0.0;
    }
    let scaled = base_tick_damage * slag_mult * surf_mult;
    if scaled.is_finite() && scaled > 0.0 {
        return scaled.clamp(0.0, MAX_STATUS_DOT_TICK_DAMAGE);
    }
    if scaled.is_infinite() && scaled.is_sign_positive() {
        return MAX_STATUS_DOT_TICK_DAMAGE;
    }
    return 0.0;
}

/// Active elemental DoT presentation channel driving compact tick VFX bursts and subtle spatial
/// crackle/sizzle audio cues (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementalDotFxKind {
    /// Incendiary burn flame embers (`Fire`).
    Burn = 0,
    /// Electrocute electric arcs (`Shock`).
    Shock = 1,
    /// Corrosive acid splatter (`Corrosive`).
    Corrosive = 2,
    /// Slag purple droplets (`Slag`).
    Slag = 3,
}

impl ElementalDotFxKind {
    pub const COUNT: usize = 4;

    /// Maps a [`DamageElement`] onto its elemental DoT FX channel (`None` for Normal / Explosive).
    pub const fn from_damage_element(element: DamageElement) -> Option<Self> {
        match element {
            DamageElement::Fire => Some(Self::Burn),
            DamageElement::Shock => Some(Self::Shock),
            DamageElement::Corrosive => Some(Self::Corrosive),
            DamageElement::Slag => Some(Self::Slag),
            DamageElement::Normal | DamageElement::Explosive => None,
        }
    }

    /// Converts back to [`DamageElement`].
    pub const fn to_damage_element(self) -> DamageElement {
        match self {
            Self::Burn => DamageElement::Fire,
            Self::Shock => DamageElement::Shock,
            Self::Corrosive => DamageElement::Corrosive,
            Self::Slag => DamageElement::Slag,
        }
    }

    pub const fn index(self) -> usize {
        self as usize
    }

    /// Compact per-tick VFX burst radius in Unreal units (`UNVERIFIED` host visual tuning).
    pub const fn burst_radius_uu(self) -> f32 {
        match self {
            Self::Burn => 42.0,
            Self::Shock => 48.0,
            Self::Corrosive => 38.0,
            Self::Slag => 44.0,
        }
    }

    /// Bank-verified `Startup_SFX` Wwise event name used for subtle 3D spatial DoT crackle/sizzle
    /// playback (`UNVERIFIED` host DoT cue pairing against the running game).
    pub const fn sfx_event_name(self) -> &'static str {
        match self {
            Self::Burn => "Ak_Play_FX_Player_Shield_Nova_Power_On",
            Self::Shock => "Ak_Play_UI_Shield_Impact",
            Self::Corrosive => "Ak_Play_Imp_Debris_Light",
            Self::Slag => "Ak_Play_UI_Player_Shield_Absorption",
        }
    }

    /// Subtle linear mix gain for 3D spatial elemental DoT crackle/sizzle cues (`UNVERIFIED` host
    /// mix tuning).
    pub const fn sfx_gain(self) -> f32 {
        match self {
            Self::Burn => 0.24,
            Self::Shock => 0.26,
            Self::Corrosive => 0.26,
            Self::Slag => 0.24,
        }
    }

    /// Audible spatial attenuation radius in Unreal units for DoT crackle/sizzle cues (`UNVERIFIED`).
    pub const fn sfx_max_distance_uu(self) -> f32 {
        1_800.0
    }
}

/// Throttled VFX, audio, and floating-damage emission decision for one active elemental DoT tick
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalDotTickFxOutput {
    pub kind: ElementalDotFxKind,
    /// Sanitized finite world position `[x, y, z]` (uu) of the afflicted enemy.
    pub position_uu: [f32; 3],
    /// When `true`, emit a compact elemental tick VFX burst at `position_uu` with `vfx_radius_uu`.
    pub emit_vfx: bool,
    pub vfx_radius_uu: f32,
    /// When `true`, emit a subtle 3D-spatialized elemental crackle/sizzle cue.
    pub emit_audio: bool,
    pub sfx_event_name: &'static str,
    pub sfx_gain: f32,
    pub sfx_max_distance_uu: f32,
    /// When `true`, push a floating elemental tick damage readout with `display_damage`.
    pub emit_damage_number: bool,
    pub display_damage: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DotFxTargetStamp {
    target_key: u64,
    kind_idx: u8,
    last_time_sec: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct DotDamageAccumEntry {
    target_key: u64,
    kind_idx: u8,
    last_emit_time_sec: f32,
    accumulated_damage: f32,
}

/// Deterministic per-world throttler governing elemental DoT tick VFX bursts, per-element audio
/// crackle/sizzle cooldowns (`>= 0.35 s` so multiple burning bandits never audio-spam), and
/// continuous-tick floating damage number aggregation (`UNVERIFIED` host tuning).
#[derive(Debug, Clone, PartialEq)]
pub struct ElementalDotFxThrottler {
    last_audio_time_sec: [Option<f32>; ElementalDotFxKind::COUNT],
    target_vfx_stamps: Vec<DotFxTargetStamp>,
    target_damage_accums: Vec<DotDamageAccumEntry>,
    audio_cooldown_sec: f32,
    vfx_cooldown_sec: f32,
    damage_number_cooldown_sec: f32,
}

impl Default for ElementalDotFxThrottler {
    fn default() -> Self {
        Self::new()
    }
}

impl ElementalDotFxThrottler {
    /// Creates a throttler with default host cooldowns (`0.35 s` audio, `0.25 s` VFX, `0.33 s`
    /// continuous damage readout; **UNVERIFIED** against the running game).
    pub fn new() -> Self {
        Self::with_cooldowns(
            DOT_TICK_AUDIO_COOLDOWN_SEC,
            DOT_TICK_VFX_COOLDOWN_SEC,
            DOT_TICK_DAMAGE_NUMBER_COOLDOWN_SEC,
        )
    }

    /// Creates a throttler with custom sanitized cooldown intervals (`UNVERIFIED` host tuning).
    pub fn with_cooldowns(
        audio_cooldown_sec: f32,
        vfx_cooldown_sec: f32,
        damage_number_cooldown_sec: f32,
    ) -> Self {
        let audio_cd = if audio_cooldown_sec.is_finite() && audio_cooldown_sec > 0.0 {
            audio_cooldown_sec.clamp(0.05, 10.0)
        } else {
            DOT_TICK_AUDIO_COOLDOWN_SEC
        };
        let vfx_cd = if vfx_cooldown_sec.is_finite() && vfx_cooldown_sec > 0.0 {
            vfx_cooldown_sec.clamp(0.01, 10.0)
        } else {
            DOT_TICK_VFX_COOLDOWN_SEC
        };
        let dmg_cd = if damage_number_cooldown_sec.is_finite() && damage_number_cooldown_sec > 0.0 {
            damage_number_cooldown_sec.clamp(0.01, 10.0)
        } else {
            DOT_TICK_DAMAGE_NUMBER_COOLDOWN_SEC
        };
        Self {
            last_audio_time_sec: [None; ElementalDotFxKind::COUNT],
            target_vfx_stamps: Vec::new(),
            target_damage_accums: Vec::new(),
            audio_cooldown_sec: audio_cd,
            vfx_cooldown_sec: vfx_cd,
            damage_number_cooldown_sec: dmg_cd,
        }
    }

    pub const fn audio_cooldown_sec(&self) -> f32 {
        self.audio_cooldown_sec
    }

    pub const fn vfx_cooldown_sec(&self) -> f32 {
        self.vfx_cooldown_sec
    }

    pub const fn damage_number_cooldown_sec(&self) -> f32 {
        self.damage_number_cooldown_sec
    }

    /// Removes all per-target VFX and floating-damage state when an enemy dies or despawns so
    /// dead enemies immediately stop emitting DoT tick feedback.
    pub fn clear_target(&mut self, target_key: u64) {
        self.target_vfx_stamps
            .retain(|entry| entry.target_key != target_key);
        self.target_damage_accums
            .retain(|entry| entry.target_key != target_key);
    }

    /// Resets all cooldown timers and tracked targets (e.g. on map transition).
    pub fn reset(&mut self) {
        self.last_audio_time_sec = [None; ElementalDotFxKind::COUNT];
        self.target_vfx_stamps.clear();
        self.target_damage_accums.clear();
    }

    /// Evaluates throttled VFX, audio, and floating-damage emission for one active elemental DoT
    /// tick at `now_sec`.
    ///
    /// Returns `None` cleanly (never panicking or emitting bogus cues) when:
    /// - `!target_alive` (and purges `target_key` from tracked state),
    /// - `element` is non-elemental (`Normal` / `Explosive`),
    /// - `damage_dealt` is non-finite or `<= 0.0`,
    /// - `position_uu` contains any NaN/Inf coordinate, or
    /// - `now_sec` is non-finite or `< 0.0`.
    ///
    /// When `discrete_tick` is `true` (e.g. BL2's discrete `0.33 s` `TargetStatusTracker` tick),
    /// `emit_damage_number` is always `true` with `display_damage = damage_dealt`. When `false`
    /// (continuous 60 Hz ticks), fractional tick damage is accumulated and emitted on the first
    /// tick and thereafter every `>= damage_number_cooldown_sec` seconds.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_tick(
        &mut self,
        target_key: u64,
        element: DamageElement,
        position_uu: [f32; 3],
        damage_dealt: f32,
        target_alive: bool,
        now_sec: f32,
        discrete_tick: bool,
    ) -> Option<ElementalDotTickFxOutput> {
        if !target_alive {
            self.clear_target(target_key);
            return None;
        }
        let kind = ElementalDotFxKind::from_damage_element(element)?;
        if !damage_dealt.is_finite()
            || damage_dealt <= 0.0
            || !is_finite_pos(position_uu)
            || !now_sec.is_finite()
            || now_sec < 0.0
        {
            return None;
        }
        let clamped_dmg = damage_dealt.clamp(0.0, MAX_STATUS_DOT_TICK_DAMAGE as f32);
        let kind_idx = kind.index();
        let kind_u8 = kind_idx as u8;

        // 1. Per-element global audio cooldown (`>= 0.35 s` default) prevents N burning bandits
        //    from spamming overlapping crackle/sizzle cues.
        let emit_audio = match self.last_audio_time_sec[kind_idx] {
            None => true,
            Some(prev) => now_sec < prev || (now_sec - prev) >= self.audio_cooldown_sec - 1e-5,
        };
        if emit_audio {
            self.last_audio_time_sec[kind_idx] = Some(now_sec);
        }

        // 2. Per-(target, element) VFX burst cooldown (`>= 0.25 s` default) emits clean periodic
        //    flame embers / electric arcs / acid splatter / slag droplets at each enemy's position.
        let emit_vfx = if let Some(entry) = self
            .target_vfx_stamps
            .iter_mut()
            .find(|e| e.target_key == target_key && e.kind_idx == kind_u8)
        {
            let ready = now_sec < entry.last_time_sec
                || (now_sec - entry.last_time_sec) >= self.vfx_cooldown_sec - 1e-5;
            if ready {
                entry.last_time_sec = now_sec;
            }
            ready
        } else {
            if self.target_vfx_stamps.len() >= MAX_DOT_FX_TRACKED_ENTRIES {
                self.target_vfx_stamps.remove(0);
            }
            self.target_vfx_stamps.push(DotFxTargetStamp {
                target_key,
                kind_idx: kind_u8,
                last_time_sec: now_sec,
            });
            true
        };

        // 3. Floating damage readout throttling: discrete 0.33 s ticks emit directly; continuous
        //    60 Hz ticks emit immediately on first tick and accumulate between 0.33 s windows.
        let (emit_damage_number, display_damage) = if discrete_tick {
            (true, clamped_dmg)
        } else if let Some(entry) = self
            .target_damage_accums
            .iter_mut()
            .find(|e| e.target_key == target_key && e.kind_idx == kind_u8)
        {
            let next_sum = (entry.accumulated_damage + clamped_dmg)
                .clamp(0.0, MAX_STATUS_DOT_TICK_DAMAGE as f32);
            let ready = now_sec < entry.last_emit_time_sec
                || (now_sec - entry.last_emit_time_sec) >= self.damage_number_cooldown_sec - 1e-5;
            if ready {
                entry.last_emit_time_sec = now_sec;
                entry.accumulated_damage = 0.0;
                (true, next_sum)
            } else {
                entry.accumulated_damage = next_sum;
                (false, 0.0)
            }
        } else {
            if self.target_damage_accums.len() >= MAX_DOT_FX_TRACKED_ENTRIES {
                self.target_damage_accums.remove(0);
            }
            self.target_damage_accums.push(DotDamageAccumEntry {
                target_key,
                kind_idx: kind_u8,
                last_emit_time_sec: now_sec,
                accumulated_damage: 0.0,
            });
            (true, clamped_dmg)
        };

        Some(ElementalDotTickFxOutput {
            kind,
            position_uu,
            emit_vfx,
            vfx_radius_uu: kind.burst_radius_uu(),
            emit_audio,
            sfx_event_name: kind.sfx_event_name(),
            sfx_gain: kind.sfx_gain(),
            sfx_max_distance_uu: kind.sfx_max_distance_uu(),
            emit_damage_number,
            display_damage,
        })
    }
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
    is_send::<MayaSkillBranch>();
    is_send::<MayaSkillKind>();
    is_send::<MayaElement>();
    is_send::<MayaSkillId>();
    is_send::<MayaSkillSpec>();
    is_send::<MayaBuildValidationError>();
    is_send::<MayaCombatContext>();
    is_send::<KineticReflectionPayload>();
    is_send::<ConvergePayload>();
    is_send::<HeliosPayload>();
    is_send::<RuinPayload>();
    is_send::<CloudKillPayload>();
    is_send::<SubSequencePayload>();
    is_send::<SweetReleasePayload>();
    is_send::<RecompensePayload>();
    is_send::<ImmolatePayload>();
    is_send::<BackdraftMeleePayload>();
    is_send::<BackdraftNovaPayload>();
    is_send::<BlightPhoenixPulse>();
    is_send::<ScornPayload>();
    is_send::<MayaCombatEvent>();
    is_send::<PhaselockTargetKind>();
    is_send::<PhaselockEnemySample>();
    is_send::<PhaselockElementalApplication>();
    is_send::<ConvergeTargetPull>();
    is_send::<ConvergePullEvent>();
    is_send::<RadialSkillHit>();
    is_send::<RadialSkillBurstEvent>();
    is_send::<SweetReleaseEvent>();
    is_send::<PhaselockCastPlan>();
    is_send::<Bl2PlaythroughMode>();
    is_send::<Bl2SlagConfig>();
    is_send::<Bl2CritParams>();
    is_send::<Bl2DamageMultiplierInput>();
    is_send::<Bl2DamageMultiplierBreakdown>();
    is_send::<ShieldArmorDamageSplit>();
    is_send::<MeleeLungeTarget>();
    is_send::<MeleeLungeStep>();
    is_send::<ElementalDotFxKind>();
    is_send::<ElementalDotTickFxOutput>();
    is_send::<ElementalDotFxThrottler>();
    is_send::<ChainReactionRoll>();
    is_send::<ReaperDamageBonus>();
    is_send::<BlightPhoenixAuraState>();
    is_send::<KineticReflectionState>();
    is_send::<LifeTapHealCalc>();
    fn is_sync<T: Sync>() {}
    is_sync::<ChainReactionRoll>();
    is_sync::<ReaperDamageBonus>();
    is_sync::<BlightPhoenixAuraState>();
    is_sync::<KineticReflectionState>();
    is_sync::<LifeTapHealCalc>();
};

// ---------------------------------------------------------------------------------------------------------------
// Wave 26 Maya Mid/Capstone Combat Skill Formulas (0..=11 Class Mod boosted ranks; ALL UNVERIFIED host curves)
// ---------------------------------------------------------------------------------------------------------------

/// Maximum `Chain Reaction` ricochet probability at `11/5` (`0.08 * 11 = 0.88`; `UNVERIFIED` host curve).
pub const CHAIN_REACTION_MAX_RICOCHET_CHANCE: f32 = 0.88;
/// Maximum ricochet hops allowed per bullet under `Chain Reaction` (`UNVERIFIED` host guardrail).
pub const CHAIN_REACTION_MAX_HOPS: u8 = 1;
/// `Reaper` gun-damage bonus fraction per effective rank when target HP ratio `> 0.50` (`UNVERIFIED`).
pub const REAPER_BONUS_PER_RANK: f32 = 0.08;
/// `Kinetic Reflection` incoming bullet damage reduction fraction per effective rank (`UNVERIFIED`).
pub const KINETIC_REFLECTION_DR_PER_RANK: f32 = 0.10;
/// `Kinetic Reflection` deflected bullet damage multiplier per effective rank (`UNVERIFIED`).
pub const KINETIC_REFLECTION_DEFLECT_PER_RANK: f32 = 0.20;
/// Maximum finite cap on `Kinetic Reflection` deflected bullet damage multiplier (`UNVERIFIED` host guard).
pub const KINETIC_REFLECTION_MAX_DEFLECT_MULT: f32 = 4.0;
/// `Life Tap` lifesteal fraction per effective rank during kill-skill window (`UNVERIFIED`).
pub const LIFE_TAP_LIFESTEAL_PER_RANK: f32 = 0.012;

/// Deterministic splitmix64 sample in `[0.0, 1.0)` for clean-room ricochet rolls (`UNVERIFIED`).
fn deterministic_roll_unit(seed: u64) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let unit = ((z >> 40) as f32) / ((1u32 << 24) as f32);
    if unit.is_finite() { unit.clamp(0.0, 0.999_999_94) } else { 0.0 }
}

/// Deterministic `Chain Reaction` ricochet roll supporting Class Mod boosted ranks `0..=11`
/// (capped at `<= 0.88`, strictly gated on `phaselock_active`, max 1 ricochet hop per bullet;
/// **UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ChainReactionRoll {
    pub effective_rank: u8,
    pub phaselock_active: bool,
    pub ricochet_chance: f32,
    pub hops_used: u8,
    pub max_hops: u8,
    pub roll_u: f32,
    pub triggered: bool,
}

impl ChainReactionRoll {
    /// Returns the Phaselock-gated `Chain Reaction` ricochet chance in `0.0..=0.88` for ranks `0..=11`
    /// (`0.0` when `!phaselock_active` or `rank == 0`; **UNVERIFIED** host curve).
    pub fn chance_for_rank(rank: u8, phaselock_active: bool) -> f32 {
        let clamped_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        if !phaselock_active || clamped_rank == 0 {
            return 0.0;
        }
        (f32::from(clamped_rank) * CHAIN_REACTION_CHANCE_PER_RANK)
            .clamp(0.0, CHAIN_REACTION_MAX_RICOCHET_CHANCE)
    }

    /// Evaluates a single `Chain Reaction` ricochet roll using a caller-supplied sample `roll_u` in `[0.0, 1.0)`.
    ///
    /// Non-finite or out-of-range `roll_u` values fail closed (`triggered = false`), and bullets with
    /// `hops_used >= CHAIN_REACTION_MAX_HOPS` (`1`) never ricochet again (**UNVERIFIED**).
    pub fn evaluate(rank: u8, phaselock_active: bool, hops_used: u8, roll_u: f32) -> Self {
        let effective_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        let ricochet_chance = Self::chance_for_rank(effective_rank, phaselock_active);
        let max_hops = CHAIN_REACTION_MAX_HOPS;
        let roll_valid = roll_u.is_finite() && (0.0..1.0).contains(&roll_u);
        let sanitized_roll = if roll_valid { roll_u } else { 1.0 };
        let triggered = phaselock_active
            && effective_rank > 0
            && hops_used < max_hops
            && roll_valid
            && sanitized_roll < ricochet_chance;
        Self {
            effective_rank,
            phaselock_active,
            ricochet_chance,
            hops_used,
            max_hops,
            roll_u: sanitized_roll,
            triggered,
        }
    }

    /// Evaluates a deterministic `Chain Reaction` ricochet roll seeded by `seed` (**UNVERIFIED**).
    pub fn evaluate_deterministic(
        rank: u8,
        phaselock_active: bool,
        hops_used: u8,
        seed: u64,
    ) -> Self {
        let roll_u = deterministic_roll_unit(seed);
        Self::evaluate(rank, phaselock_active, hops_used, roll_u)
    }

    /// Builds a [`ChainReactionRoll`] from [`LiveMayaSkillModifiers`] (**UNVERIFIED**).
    pub fn from_modifiers(
        mods: &LiveMayaSkillModifiers,
        phaselock_active: bool,
        hops_used: u8,
        roll_u: f32,
    ) -> Self {
        Self::evaluate(
            mods.effective_rank(MayaSkillId::ChainReaction),
            phaselock_active,
            hops_used,
            roll_u,
        )
    }

    /// Returns the updated hop count after applying this roll (never exceeds `max_hops`).
    pub const fn next_hop_count(self) -> u8 {
        if self.triggered {
            let incremented = self.hops_used.saturating_add(1);
            if incremented > self.max_hops {
                self.max_hops
            } else {
                incremented
            }
        } else if self.hops_used > self.max_hops {
            self.max_hops
        } else {
            self.hops_used
        }
    }

    /// True if this roll triggered a valid single-hop ricochet.
    pub const fn is_triggered(self) -> bool {
        self.triggered
    }
}

/// `Reaper` gun-damage bonus calculator supporting Class Mod boosted ranks `0..=11`
/// (active strictly when `target_hp_ratio > 0.50`, finite-guarded; **UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ReaperDamageBonus {
    pub effective_rank: u8,
    pub target_hp_ratio: f32,
    pub active: bool,
    pub bonus_fraction: f32,
    pub damage_multiplier: f32,
}

impl ReaperDamageBonus {
    /// Evaluates `Reaper`'s gun-damage multiplier for `rank` (`0..=11`) and `target_hp_ratio`.
    ///
    /// Non-finite, negative, or `<= 0.50` ratios return inactive (`bonus_fraction = 0.0`,
    /// `damage_multiplier = 1.0`). Ratios `> 1.0` are clamped to `1.0` for reporting while still
    /// activating the bonus (**UNVERIFIED** host curve).
    pub fn evaluate(rank: u8, target_hp_ratio: f32) -> Self {
        let effective_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        let ratio_finite = target_hp_ratio.is_finite();
        let clamped_ratio = if ratio_finite { target_hp_ratio.clamp(0.0, 1.0) } else { 0.0 };
        let active = effective_rank > 0 && ratio_finite && target_hp_ratio > REAPER_MIN_TARGET_HEALTH_FRAC;
        let bonus_fraction = if active {
            (f32::from(effective_rank) * REAPER_BONUS_PER_RANK).clamp(0.0, 9.0)
        } else {
            return Self { effective_rank, target_hp_ratio: clamped_ratio, active: false, bonus_fraction: 0.0, damage_multiplier: 1.0 };
        };
        let damage_multiplier = (1.0 + bonus_fraction).clamp(1.0, MAX_STAT_MULTIPLIER);
        Self {
            effective_rank,
            target_hp_ratio: clamped_ratio,
            active,
            bonus_fraction,
            damage_multiplier,
        }
    }

    /// Evaluates `Reaper` directly from [`LiveMayaSkillModifiers`] (**UNVERIFIED**).
    pub fn from_modifiers(mods: &LiveMayaSkillModifiers, target_hp_ratio: f32) -> Self {
        Self::evaluate(mods.effective_rank(MayaSkillId::Reaper), target_hp_ratio)
    }

    /// Applies this `Reaper` multiplier to `base_damage`, returning `0.0` for non-finite or non-positive input.
    pub fn apply_to_damage(self, base_damage: f64) -> f64 {
        if !(base_damage.is_finite() && base_damage > 0.0) {
            return 0.0;
        }
        let mult = f64::from(sanitize_f32(self.damage_multiplier, 1.0).clamp(1.0, MAX_STAT_MULTIPLIER));
        let out = base_damage * mult;
        if out.is_finite() && out >= 0.0 { out } else { 0.0 }
    }
}

/// Kill-skill `Blight Phoenix` dual Fire + Corrosive close-range wing aura state machine
/// supporting Class Mod boosted ranks `0..=11` (**UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlightPhoenixAuraState {
    pub effective_rank: u8,
    pub player_level: u8,
    pub active: bool,
    pub remaining_sec: f32,
    pub tick_interval_sec: f32,
    pub tick_accum_sec: f32,
    pub radius_uu: f32,
    pub fire_damage_per_tick: f32,
    pub corrosive_damage_per_tick: f32,
    pub fire_dps: f32,
    pub corrosive_dps: f32,
    pub status_chance: f32,
    pub status_damage: f32,
    pub ticks_emitted: u64,
}

impl Default for BlightPhoenixAuraState {
    fn default() -> Self {
        Self::new(0, 1)
    }
}

impl BlightPhoenixAuraState {
    /// Creates an inactive `Blight Phoenix` aura descriptor for `rank` (`0..=11`) and `player_level`.
    pub fn new(rank: u8, player_level: u8) -> Self {
        let effective_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        let level = player_level.clamp(1, MAX_PLAYER_LEVEL);
        let tick_interval_sec = BLIGHT_PHOENIX_TICK_INTERVAL_SEC;
        let g = f32::from(effective_rank);
        let melee = player_melee_damage(level, 0.0);
        let per_elem = if effective_rank > 0 { (BLIGHT_PHOENIX_MELEE_SCALE_PER_RANK * g * melee).clamp(0.0, MAX_ACTION_SKILL_DAMAGE) } else { 0.0 };
        let status_damage = if effective_rank > 0 { (0.5 * g * player_skill_status_damage(level)).clamp(0.0, MAX_ACTION_SKILL_DAMAGE) } else { 0.0 };
        let dps_per_elem = if tick_interval_sec > 0.0 { (per_elem / tick_interval_sec).clamp(0.0, MAX_ACTION_SKILL_DAMAGE) } else { 0.0 };
        Self {
            effective_rank,
            player_level: level,
            active: false,
            remaining_sec: 0.0,
            tick_interval_sec,
            tick_accum_sec: 0.0,
            radius_uu: BLIGHT_PHOENIX_RADIUS_UU,
            fire_damage_per_tick: per_elem,
            corrosive_damage_per_tick: per_elem,
            fire_dps: dps_per_elem,
            corrosive_dps: dps_per_elem,
            status_chance: if effective_rank > 0 { BLIGHT_PHOENIX_STATUS_CHANCE } else { 0.0 },
            status_damage,
            ticks_emitted: 0,
        }
    }

    /// Creates an inactive [`BlightPhoenixAuraState`] from [`LiveMayaSkillModifiers`] (**UNVERIFIED**).
    pub fn from_modifiers(mods: &LiveMayaSkillModifiers, player_level: u8) -> Self {
        Self::new(mods.effective_rank(MayaSkillId::BlightPhoenix), player_level)
    }

    /// Activates or refreshes the kill-skill wing aura for `duration_sec` (ignores non-finite or `<= 0.0` durations,
    /// and stays inactive when `effective_rank == 0`).
    pub fn trigger_kill(&mut self, duration_sec: f32) {
        if self.effective_rank == 0 || !(duration_sec.is_finite() && duration_sec > 0.0) {
            return;
        }
        if !self.active {
            self.tick_accum_sec = 0.0;
        }
        self.active = true;
        self.remaining_sec = duration_sec.clamp(0.0, MAX_ACTION_DURATION_SEC);
    }

    /// Deactivates the aura and clears remaining time and tick accumulator.
    pub fn clear(&mut self) {
        self.active = false;
        self.remaining_sec = 0.0;
        self.tick_accum_sec = 0.0;
    }

    /// Advances the wing aura by `dt_sec`, returning the number of Fire + Corrosive pulses emitted this step.
    ///
    /// Non-finite or `<= 0.0` `dt_sec` values are safe no-ops; huge `dt_sec` values are clamped by
    /// `MAX_TICK_DT_SEC` and `MAX_SUB_TICKS_PER_STEP`.
    pub fn step(&mut self, dt_sec: f32) -> u32 {
        if !self.active || self.effective_rank == 0 || !(dt_sec.is_finite() && dt_sec > 0.0) {
            return 0;
        }
        let step_dt = dt_sec.min(MAX_TICK_DT_SEC);
        let active_dt = step_dt.min(self.remaining_sec.max(0.0));
        self.remaining_sec = (self.remaining_sec - step_dt).max(0.0);
        self.tick_accum_sec += active_dt;

        let mut emitted = 0u32;
        if self.tick_interval_sec.is_finite() && self.tick_interval_sec > 0.0 {
            while self.tick_accum_sec + 1e-5 >= self.tick_interval_sec
                && (emitted as usize) < MAX_SUB_TICKS_PER_STEP
            {
                self.tick_accum_sec = (self.tick_accum_sec - self.tick_interval_sec).max(0.0);
                emitted = emitted.saturating_add(1);
                self.ticks_emitted = self.ticks_emitted.saturating_add(1);
            }
        }
        if self.remaining_sec <= 1e-5 {
            self.active = false;
            self.remaining_sec = 0.0;
            self.tick_accum_sec = 0.0;
        }
        emitted
    }

    /// Returns the combined Fire + Corrosive DPS while the aura is active (`0.0` when inactive).
    pub fn total_active_dps(&self) -> f32 {
        if !self.active || self.effective_rank == 0 {
            return 0.0;
        }
        let sum = sanitize_f32(self.fire_dps, 0.0) + sanitize_f32(self.corrosive_dps, 0.0);
        if sum.is_finite() { sum.clamp(0.0, MAX_ACTION_SKILL_DAMAGE) } else { 0.0 }
    }

    /// Returns a [`BlightPhoenixPulse`] descriptor when the aura is active and trained.
    pub fn current_pulse(&self) -> Option<BlightPhoenixPulse> {
        if !self.active || self.effective_rank == 0 {
            return None;
        }
        Some(BlightPhoenixPulse {
            radius_uu: self.radius_uu,
            tick_interval_sec: self.tick_interval_sec,
            corrosive_damage: self.corrosive_damage_per_tick,
            incendiary_damage: self.fire_damage_per_tick,
            status_damage: self.status_damage,
            status_chance: self.status_chance,
        })
    }
}

/// Kill-skill `Kinetic Reflection` incoming bullet damage reduction & deflection state supporting
/// Class Mod boosted ranks `0..=11` (damage reduction clamped strictly to `0.0..=1.0`; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct KineticReflectionState {
    pub effective_rank: u8,
    pub active: bool,
    pub on_foot: bool,
    pub damage_reduction_fraction: f32,
    pub incoming_damage_scale: f32,
    pub deflection_damage_multiplier: f32,
    pub reflect_chance: f32,
    pub reflect_radius_uu: f32,
    pub reflected_speed_scale: f32,
}

impl KineticReflectionState {
    /// Evaluates `Kinetic Reflection` from rank `0..=11`, kill-skill state, and on-foot state.
    ///
    /// Damage reduction (`0.10 * rank`) is strictly clamped to `0.0..=1.0`, preventing negative
    /// incoming damage at `10/5` (`100%`) and `11/5` (`110%` raw -> `100%` clamped; **UNVERIFIED**).
    pub fn evaluate(rank: u8, kill_skill_active: bool, on_foot: bool) -> Self {
        let clamped_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        let g = f32::from(clamped_rank);
        Self::evaluate_with_custom_dr(
            clamped_rank,
            kill_skill_active,
            on_foot,
            KINETIC_REFLECTION_DR_PER_RANK * g,
            KINETIC_REFLECTION_DEFLECT_PER_RANK * g,
        )
    }

    /// Evaluates `Kinetic Reflection` with caller-supplied DR/deflection values (sanitized and clamped
    /// so `damage_reduction_fraction` never exceeds `1.0` or drops below `0.0`; **UNVERIFIED**).
    pub fn evaluate_with_custom_dr(
        rank: u8,
        kill_skill_active: bool,
        on_foot: bool,
        raw_dr_fraction: f32,
        raw_deflect_mult: f32,
    ) -> Self {
        let effective_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        let active = kill_skill_active && on_foot && effective_rank > 0;
        if !active {
            return Self {
                effective_rank,
                active: false,
                on_foot,
                damage_reduction_fraction: 0.0,
                incoming_damage_scale: 1.0,
                deflection_damage_multiplier: 0.0,
                reflect_chance: 0.0,
                reflect_radius_uu: 0.0,
                reflected_speed_scale: 0.0,
            };
        }
        let dr = sanitize_f32(raw_dr_fraction, 0.0).clamp(0.0, 1.0);
        let deflect = sanitize_f32(raw_deflect_mult, 0.0).clamp(0.0, KINETIC_REFLECTION_MAX_DEFLECT_MULT);
        Self {
            effective_rank,
            active: true,
            on_foot,
            damage_reduction_fraction: dr,
            incoming_damage_scale: (1.0 - dr).clamp(0.0, 1.0),
            deflection_damage_multiplier: deflect,
            reflect_chance: 1.0,
            reflect_radius_uu: BULLET_REFLECTION_RADIUS_UU,
            reflected_speed_scale: BULLET_REFLECTION_SPEED_SCALE,
        }
    }

    /// Builds a [`KineticReflectionState`] from [`LiveMayaSkillModifiers`] (**UNVERIFIED**).
    pub fn from_modifiers(
        mods: &LiveMayaSkillModifiers,
        kill_skill_active: bool,
        on_foot: bool,
    ) -> Self {
        Self::evaluate_with_custom_dr(
            mods.effective_rank(MayaSkillId::KineticReflection),
            kill_skill_active,
            on_foot,
            mods.kinetic_reflection_damage_reduction_pct,
            mods.kinetic_reflection_reflect_damage_scale,
        )
    }

    /// Computes mitigated incoming bullet damage (guaranteed finite and within `0.0..=incoming_damage`).
    pub fn mitigate_incoming_damage(self, incoming_damage: f32) -> f32 {
        if !(incoming_damage.is_finite() && incoming_damage > 0.0) {
            return 0.0;
        }
        let scale = sanitize_f32(self.incoming_damage_scale, 1.0).clamp(0.0, 1.0);
        let out = incoming_damage * scale;
        if out.is_finite() { out.clamp(0.0, incoming_damage) } else { 0.0 }
    }

    /// Computes deflected bullet damage returned to a nearby enemy (`0.0` when inactive or invalid input).
    pub fn deflected_bullet_damage(self, incoming_damage: f32) -> f32 {
        if !self.active || !(incoming_damage.is_finite() && incoming_damage > 0.0) {
            return 0.0;
        }
        let mult = sanitize_f32(self.deflection_damage_multiplier, 0.0)
            .clamp(0.0, KINETIC_REFLECTION_MAX_DEFLECT_MULT);
        let out = incoming_damage * mult;
        if out.is_finite() { out.clamp(0.0, MAX_ACTION_SKILL_DAMAGE) } else { 0.0 }
    }

    /// Converts this state to the existing [`KineticReflectionPayload`] struct.
    pub const fn to_payload(self) -> KineticReflectionPayload {
        KineticReflectionPayload {
            active: self.active,
            reflect_chance: self.reflect_chance,
            incoming_damage_scale: self.incoming_damage_scale,
            reflected_damage_scale: self.deflection_damage_multiplier,
            reflect_radius_uu: self.reflect_radius_uu,
            speed_scale: self.reflected_speed_scale,
        }
    }
}

/// Kill-skill `Life Tap` lifesteal calculation supporting Class Mod boosted ranks `0..=11`
/// (guaranteed finite and non-negative; **UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LifeTapHealCalc {
    pub effective_rank: u8,
    pub kill_skill_active: bool,
    pub lifesteal_fraction: f32,
    pub dealt_damage: f32,
    pub heal_amount: f32,
}

impl LifeTapHealCalc {
    /// Computes finite, non-negative `Life Tap` lifesteal healing from `dealt_damage` for ranks `0..=11`.
    pub fn compute(rank: u8, kill_skill_active: bool, dealt_damage: f32) -> Self {
        let effective_rank = rank.min(MAX_BOOSTED_SKILL_RANK);
        let clean_damage = if dealt_damage.is_finite() && dealt_damage > 0.0 { dealt_damage } else { 0.0 };
        let lifesteal_fraction = if kill_skill_active && effective_rank > 0 { (f32::from(effective_rank) * LIFE_TAP_LIFESTEAL_PER_RANK).clamp(0.0, 1.0) } else { 0.0 };
        let raw_heal = clean_damage * lifesteal_fraction;
        let heal_amount = if raw_heal.is_finite() && raw_heal > 0.0 { raw_heal.clamp(0.0, MAX_BASE_HEALTH) } else { 0.0 };
        Self {
            effective_rank,
            kill_skill_active,
            lifesteal_fraction,
            dealt_damage: clean_damage,
            heal_amount,
        }
    }

    /// Computes [`LifeTapHealCalc`] directly from [`LiveMayaSkillModifiers`] (**UNVERIFIED**).
    pub fn from_modifiers(
        mods: &LiveMayaSkillModifiers,
        kill_skill_active: bool,
        dealt_damage: f32,
    ) -> Self {
        Self::compute(
            mods.effective_rank(MayaSkillId::LifeTap),
            kill_skill_active,
            dealt_damage,
        )
    }

    /// Returns the non-negative heal amount capped by `missing_health` (prevents over-healing).
    pub fn compute_capped(
        rank: u8,
        kill_skill_active: bool,
        dealt_damage: f32,
        missing_health: f32,
    ) -> f32 {
        if !(missing_health.is_finite() && missing_health > 0.0) {
            return 0.0;
        }
        Self::compute(rank, kill_skill_active, dealt_damage)
            .heal_amount
            .min(missing_health)
            .max(0.0)
    }
}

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

    #[test]
    fn maya_3_tree_catalog_has_all_30_skills_valid_max_ranks_and_tier_unlock_boundaries() {
        assert_eq!(MayaSkillId::ALL.len(), 30);
        let mut by_branch = [0usize; 3];
        let mut kill_count = 0usize;
        let mut augment_count = 0usize;
        let mut one_point_count = 0usize;

        for (i, &skill) in MayaSkillId::ALL.iter().enumerate() {
            assert_eq!(skill.index(), i);
            let spec = skill.spec();
            assert_eq!(spec.id, skill);
            assert!(spec.tier <= 5);
            assert!(spec.column <= 2);
            assert!(spec.max_rank == 5 || spec.max_rank == 1);
            assert_eq!(spec.required_branch_points(), u32::from(spec.tier) * 5);
            by_branch[spec.branch.index()] += 1;
            if spec.is_kill_skill() {
                kill_count += 1;
            }
            if spec.is_action_augment() {
                augment_count += 1;
            }
            if spec.is_one_point_skill() {
                one_point_count += 1;
            }
        }
        assert_eq!(by_branch, [10, 10, 10]);
        assert_eq!(kill_count, 4);
        assert_eq!(augment_count, 2);
        assert_eq!(one_point_count, 6);

        // Tier-unlock boundary check: 4 -> locked, 5 -> unlocked (and 0/5/10/15/20/25).
        assert!(!is_maya_tier_unlocked(false, 25, 0));
        for tier in 0u8..=5 {
            let req = u32::from(tier) * 5;
            if req > 0 {
                assert!(
                    !is_maya_tier_unlocked(true, req - 1, tier),
                    "tier {tier} must be locked at {} points",
                    req - 1
                );
            }
            assert!(
                is_maya_tier_unlocked(true, req, tier),
                "tier {tier} must unlock at {req} points"
            );
        }

        // validate_maya_build rejects Phaselock locked, over-max-rank, and 4-point tier 1 spend.
        assert_eq!(
            validate_maya_build(false, &[(MayaSkillId::Ward, 1)]),
            Err(MayaBuildValidationError::ActionSkillLocked)
        );
        assert_eq!(
            validate_maya_build(true, &[(MayaSkillId::Ward, 6)]),
            Err(MayaBuildValidationError::ExceedsMaxRank {
                skill: MayaSkillId::Ward,
                rank: 6,
                max_rank: 5,
            })
        );
        assert_eq!(
            validate_maya_build(
                true,
                &[
                    (MayaSkillId::Ward, 5),
                    (MayaSkillId::Suspension, 5),
                    (MayaSkillId::Converge, 2),
                ]
            ),
            Err(MayaBuildValidationError::ExceedsMaxRank {
                skill: MayaSkillId::Converge,
                rank: 2,
                max_rank: 1,
            })
        );
        assert_eq!(
            validate_maya_build(
                true,
                &[(MayaSkillId::Ward, 4), (MayaSkillId::Suspension, 1)]
            ),
            Err(MayaBuildValidationError::TierLocked {
                skill: MayaSkillId::Suspension,
                branch: MayaSkillBranch::Motion,
                tier: 1,
                required_points: 5,
                lower_tier_points: 4,
            })
        );
        assert_eq!(
            validate_maya_build(
                true,
                &[(MayaSkillId::Ward, 5), (MayaSkillId::Suspension, 1)]
            ),
            Ok(())
        );

        // Token resolution must NOT confuse "Res" with "Restoration" or "Foresight".
        assert_eq!(
            MayaSkillId::from_node_id_or_name("Skill_Restoration", "Restoration"),
            Some(MayaSkillId::Restoration)
        );
        assert_eq!(
            MayaSkillId::from_node_id_or_name("Skill_Foresight", "Foresight"),
            Some(MayaSkillId::Foresight)
        );
        assert_eq!(
            MayaSkillId::from_node_id_or_name("Skill_Res", "Res"),
            Some(MayaSkillId::Res)
        );
        assert_eq!(
            MayaSkillId::from_node_id_or_name("GD_Siren_Skills.Harmony.Res", "Res"),
            Some(MayaSkillId::Res)
        );
    }

    #[test]
    fn maya_motion_tree_all_10_skills_rank_scaling_and_constraints() {
        // 1. Ward (1..=5): +5%/rank shield cap, -8%/rank reciprocal delay.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Ward, g)]);
            let gf = f32::from(g);
            assert!((m.shield_capacity_multiplier() - (1.0 + 0.05 * gf)).abs() < 1e-5);
            assert!((m.shield_recharge_delay_multiplier() - (1.0 / (1.0 + 0.08 * gf))).abs() < 1e-5);
        }

        // 2. Accelerate (1..=5): +3%/rank gun damage, +4%/rank projectile speed.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Accelerate, g)]);
            let w = m.to_weapon_modifiers(false);
            let gf = f32::from(g);
            assert!((w.gun_damage_mult - (1.0 + 0.03 * gf)).abs() < 1e-5);
            assert!((w.projectile_speed_mult - (1.0 + 0.04 * gf)).abs() < 1e-5);
        }

        // 3. Suspension (1..=5): +0.5 s/rank Phaselock duration.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Suspension, g)]);
            assert!((m.phaselock_duration(5.0) - (5.0 + 0.5 * f32::from(g))).abs() < 1e-5);
        }

        // 4. Kinetic Reflection (1..=5, kill skill): inactive off kill-skill or off-foot, active on kill + on-foot.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::KineticReflection, g)]);
            assert!(!m.active_kinetic_reflection(false, true).active);
            assert!(!m.active_kinetic_reflection(true, false).active);
            let kr = m.active_kinetic_reflection(true, true);
            assert!(kr.active);
            assert!((kr.reflect_chance - 1.0).abs() < 1e-5);
            assert!((kr.incoming_damage_scale - (1.0 - 0.10 * f32::from(g))).abs() < 1e-5);
            assert!((kr.reflected_damage_scale - (0.20 * f32::from(g))).abs() < 1e-5);
        }

        // 5. Fleet (1..=5): +10%/rank ONLY when shield <= 0.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Fleet, g)]);
            assert_eq!(m.active_fleet_move_bonus(10.0), 0.0);
            assert!((m.active_fleet_move_bonus(0.0) - 0.10 * f32::from(g)).abs() < 1e-5);
        }

        // 6. Converge (1): singularity pull payload (2000 uu, 1.25 s, -110000 momentum, 1.16x PlayerSkillDamage).
        let conv_m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Converge, 1)]);
        let conv = conv_m.converge_singularity_payload(8).expect("converge payload");
        assert!((conv.radius_uu - CONVERGE_DATA_PULL_RADIUS_UU).abs() < 1e-4);
        assert!((conv.delay_sec - CONVERGE_DELAY_SEC).abs() < 1e-5);
        assert!((conv.pull_momentum - CONVERGE_PULL_MOMENTUM).abs() < 1e-3);
        assert!((conv.damage - CONVERGE_DAMAGE_SCALE * player_skill_damage(8)).abs() < 1e-3);
        assert!(!conv.with_thoughtlock);

        // 7. Inertia (1..=5, kill skill): 0.8%/rank shield regen + 10%/rank reload speed ONLY when kill skill active.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Inertia, g)]);
            assert_eq!(m.active_inertia_bonuses(false, 200.0), (0.0, 0.0));
            let (s_regen, reload) = m.active_inertia_bonuses(true, 200.0);
            assert!((s_regen - (200.0 * 0.008 * f32::from(g))).abs() < 1e-4);
            assert!((reload - (0.10 * f32::from(g))).abs() < 1e-5);
        }

        // 8. Quicken (1..=5): +6%/rank cooldown rate.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Quicken, g)]);
            let expected = 13.0 / (1.0 + 0.06 * f32::from(g));
            assert!((m.phaselock_cooldown(13.0) - expected).abs() < 1e-4);
        }

        // 9. Sub-Sequence (1..=5): 20%/rank re-lock chance.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::SubSequence, g)]);
            assert!((m.sub_sequence_relock_chance() - 0.20 * f32::from(g)).abs() < 1e-5);
            let ss = m.sub_sequence_payload().expect("sub-sequence payload");
            assert!((ss.homing_radius_uu - SUB_SEQUENCE_HOMING_RADIUS_UU).abs() < 1e-4);
        }

        // 10. Thoughtlock (1): +4 s duration, +3 s cooldown (13 -> 16 s), charms target.
        let tl = LiveMayaSkillModifiers::from_maya_ranks(
            true,
            &[(MayaSkillId::Thoughtlock, 1), (MayaSkillId::Converge, 1)],
        );
        assert!(tl.thoughtlock_active());
        assert!((tl.phaselock_duration(5.0) - 9.0).abs() < 1e-5);
        assert!((tl.phaselock_cooldown(13.0) - 16.0).abs() < 1e-5);
        assert!(tl.converge_singularity_payload(8).unwrap().with_thoughtlock);
    }

    #[test]
    fn maya_harmony_tree_all_10_skills_rank_scaling_and_constraints() {
        // 1. Mind's Eye (1..=5): +5%/rank crit, +6%/rank melee.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::MindsEye, g)]);
            let gf = f32::from(g);
            assert!((m.to_weapon_modifiers(false).crit_damage_mult - (1.0 + 0.05 * gf)).abs() < 1e-5);
            assert!((m.melee_damage_multiplier() - (1.0 + 0.06 * gf)).abs() < 1e-5);
        }

        // 2. Sweet Release (1..=5): g orbs, 15% of missing health each.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::SweetRelease, g)]);
            let sr = m.sweet_release_orb_payload(100.0, 300.0).expect("sweet release orbs");
            assert_eq!(sr.orb_count, g);
            assert!((sr.heal_per_orb - 30.0).abs() < 1e-4);
            assert!((sr.total_potential_heal - (30.0 * f32::from(g)).min(200.0)).abs() < 1e-4);
        }

        // 3. Restoration (1..=5): +3%/rank max health, 6%/rank ally heal on shoot.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Restoration, g)]);
            let gf = f32::from(g);
            assert!((m.max_health_multiplier() - (1.0 + 0.03 * gf)).abs() < 1e-5);
            assert!((m.restoration_ally_heal(100.0) - 6.0 * gf).abs() < 1e-4);
        }

        // 4. Wreck (1..=5): +10%/rank fire rate & +6%/rank gun damage ONLY while Phaselock is active.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Wreck, g)]);
            let gf = f32::from(g);
            assert_eq!(m.active_wreck_bonuses(false), (0.0, 0.0));
            let w_off = m.to_weapon_modifiers(false);
            assert!((w_off.gun_damage_mult - 1.0).abs() < 1e-5);
            assert!((w_off.fire_rate_mult - 1.0).abs() < 1e-5);
            let w_on = m.to_weapon_modifiers(true);
            assert!((w_on.gun_damage_mult - (1.0 + 0.06 * gf)).abs() < 1e-5);
            assert!((w_on.fire_rate_mult - (1.0 + 0.10 * gf)).abs() < 1e-5);
        }

        // 5. Elated (1..=5): +1%/rank max HP/s ONLY while Phaselock is active.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Elated, g)]);
            assert_eq!(m.active_elated_regen_per_sec(false, 400.0), 0.0);
            assert!((m.active_elated_regen_per_sec(true, 400.0) - 4.0 * f32::from(g)).abs() < 1e-4);
        }

        // 6. Res (1): ally FFYL revive gate.
        let res = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Res, 1)]);
        assert!(res.res_available());
        assert!(!LiveMayaSkillModifiers::default().res_available());

        // 7. Recompense (1..=5): 10%/rank reflect chance on health damage only (not shield-only / FFYL).
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Recompense, g)]);
            assert!(m.recompense_reflect_payload(0.0, false, true).is_none());
            assert!(m.recompense_reflect_payload(50.0, true, true).is_none());
            assert!(m.recompense_reflect_payload(50.0, false, false).is_none());
            let rec = m.recompense_reflect_payload(50.0, false, true).expect("recompense");
            assert!((rec.reflect_chance - 0.10 * f32::from(g)).abs() < 1e-5);
            assert!((rec.reflect_damage - 50.0).abs() < 1e-5);
        }

        // 8. Sustenance (1..=5): 0.4%/rank of MISSING health per second.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Sustenance, g)]);
            assert_eq!(m.active_sustenance_regen_per_sec(500.0, 500.0), 0.0);
            let regen = m.active_sustenance_regen_per_sec(250.0, 500.0);
            assert!((regen - 250.0 * 0.004 * f32::from(g)).abs() < 1e-4);
        }

        // 9. Life Tap (1..=5, kill skill): 1.2%/rank lifesteal ONLY while kill skill active.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::LifeTap, g)]);
            assert_eq!(m.active_life_tap_heal(false, 1000.0), 0.0);
            assert!((m.active_life_tap_heal(true, 1000.0) - 12.0 * f32::from(g)).abs() < 1e-4);
        }

        // 10. Scorn (1): 18 s cooldown slag orb payload.
        let scorn_m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Scorn, 1)]);
        let scorn = scorn_m.scorn_orb_payload(12).expect("scorn payload");
        assert!((scorn.cooldown_sec - SCORN_COOLDOWN_SEC).abs() < 1e-5);
        assert!((scorn.explosion_damage - 10.0 * player_skill_damage(12)).abs() < 1e-2);
    }

    #[test]
    fn maya_cataclysm_tree_all_10_skills_rank_scaling_and_payloads() {
        // 1. Flicker (1..=5): +6%/rank elemental effect chance.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Flicker, g)]);
            assert!(
                (m.to_weapon_modifiers(false).elemental_chance_mult - (1.0 + 0.06 * f32::from(g)))
                    .abs()
                    < 1e-5
            );
        }

        // 2. Foresight (1..=5): +4%/rank mag size, +5%/rank reload speed.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Foresight, g)]);
            let w = m.to_weapon_modifiers(false);
            let gf = f32::from(g);
            assert!((w.mag_size_mult - (1.0 + 0.04 * gf)).abs() < 1e-5);
            assert!((w.reload_speed_mult - (1.0 + 0.05 * gf)).abs() < 1e-5);
        }

        // 3. Immolate (1..=5): +10%/rank fire damage ONLY in FFYL.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Immolate, g)]);
            assert!(m.active_immolate_bonus_damage(false, 200.0, 10).is_none());
            let imm = m.active_immolate_bonus_damage(true, 200.0, 10).expect("immolate in FFYL");
            assert!((imm.bonus_fire_damage - 20.0 * f32::from(g)).abs() < 1e-4);
            assert!(imm.status_damage > 0.0);
        }

        // 4. Helios (1..=5): +0.75 s fire nova, radius 650 uu, 0.29 * g * PlayerSkillDamage.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Helios, g)]);
            let h = m.helios_nova_payload(8).expect("helios payload");
            assert!((h.delay_sec - HELIOS_DELAY_SEC).abs() < 1e-5);
            assert!((h.radius_uu - HELIOS_RADIUS_UU).abs() < 1e-4);
            assert!(
                (h.fire_damage - HELIOS_DAMAGE_SCALE_PER_RANK * f32::from(g) * player_skill_damage(8))
                    .abs()
                    < 1e-3
            );
        }

        // 5. Chain Reaction (1..=5): 8%/rank ricochet ONLY while Phaselock active.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::ChainReaction, g)]);
            assert_eq!(m.chain_reaction_ricochet_chance(false), 0.0);
            assert!((m.chain_reaction_ricochet_chance(true) - 0.08 * f32::from(g)).abs() < 1e-5);
        }

        // 6. Cloud Kill (1): corrosive cloud payload (220 uu, 5 s, 0.25 s tick, 5.5 s data CD).
        let ck_m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::CloudKill, 1)]);
        let ck = ck_m.cloud_kill_cloud_payload(10).expect("cloud kill payload");
        assert!((ck.radius_uu - CLOUD_KILL_DATA_RADIUS_UU).abs() < 1e-4);
        assert!((ck.duration_sec - CLOUD_KILL_DURATION_SEC).abs() < 1e-5);
        assert!((ck.tick_interval_sec - CLOUD_KILL_DATA_TICK_INTERVAL_SEC).abs() < 1e-5);
        assert!((ck.cooldown_sec - CLOUD_KILL_DATA_COOLDOWN_SEC).abs() < 1e-5);
        assert!((ck.damage_per_tick - 0.25 * player_skill_damage(10)).abs() < 1e-3);

        // 7. Backdraft (1..=5): melee fire bonus + shield-depleted fire nova.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Backdraft, g)]);
            let gf = f32::from(g);
            let melee = m.backdraft_melee_payload(10).expect("backdraft melee");
            let nova = m.backdraft_shield_nova_payload(10).expect("backdraft nova");
            assert!((melee.fire_damage - 0.05 * gf * player_skill_damage(10)).abs() < 1e-3);
            assert!((nova.radius_uu - BACKDRAFT_NOVA_RADIUS_UU).abs() < 1e-4);
            assert!((nova.fire_damage - 0.856 * gf * player_skill_damage(10)).abs() < 1e-2);
        }

        // 8. Blight Phoenix (1..=5, kill skill): 0.5 s Corrosive + Incendiary AoE ONLY during kill skill.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::BlightPhoenix, g)]);
            assert!(m.active_blight_phoenix_pulse(false, 10).is_none());
            let bp = m.active_blight_phoenix_pulse(true, 10).expect("blight phoenix pulse");
            let expected = 0.02 * f32::from(g) * player_melee_damage(10, 0.0);
            assert!((bp.radius_uu - BLIGHT_PHOENIX_RADIUS_UU).abs() < 1e-4);
            assert!((bp.corrosive_damage - expected).abs() < 1e-3);
            assert!((bp.incendiary_damage - expected).abs() < 1e-3);
        }

        // 9. Reaper (1..=5): +8%/rank gun damage strictly when target HP fraction > 0.50.
        for g in 1u8..=5 {
            let m = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Reaper, g)]);
            assert_eq!(m.active_reaper_gun_damage_bonus(0.50), 0.0);
            assert_eq!(m.active_reaper_gun_damage_bonus(0.25), 0.0);
            assert_eq!(m.active_reaper_gun_damage_bonus(f32::NAN), 0.0);
            assert!((m.active_reaper_gun_damage_bonus(0.501) - 0.08 * f32::from(g)).abs() < 1e-5);
            let ctx_high = MayaCombatContext {
                target_health_fraction: 0.75,
                ..MayaCombatContext::default()
            };
            let ctx_low = MayaCombatContext {
                target_health_fraction: 0.50,
                ..MayaCombatContext::default()
            };
            assert!(
                (m.to_weapon_modifiers_with_context(ctx_high).gun_damage_mult
                    - (1.0 + 0.08 * f32::from(g)))
                .abs()
                    < 1e-5
            );
            assert!((m.to_weapon_modifiers_with_context(ctx_low).gun_damage_mult - 1.0).abs() < 1e-5);
        }

        // 10. Ruin (1): Slag + Shock + Corrosive (+ Fire when paired with Helios).
        let ruin_only = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Ruin, 1)]);
        let rp = ruin_only.ruin_payload(8).expect("ruin payload");
        assert!((rp.radius_uu - RUIN_RADIUS_UU).abs() < 1e-4);
        assert_eq!(rp.pulse_delays_sec, [1.0, 2.0, 3.0]);
        assert!((rp.slag_damage - player_skill_damage(8)).abs() < 1e-3);
        assert!((rp.shock_damage - player_skill_damage(8)).abs() < 1e-3);
        assert!((rp.corrosive_damage - player_skill_damage(8)).abs() < 1e-3);
        assert!(!rp.includes_fire());
        assert_eq!(
            rp.elements(),
            vec![MayaElement::Slag, MayaElement::Shock, MayaElement::Corrosive]
        );

        let ruin_plus_helios = LiveMayaSkillModifiers::from_maya_ranks(
            true,
            &[(MayaSkillId::Ruin, 1), (MayaSkillId::Helios, 5)],
        );
        let rp_all = ruin_plus_helios.ruin_payload(8).expect("ruin+helios payload");
        assert!(rp_all.includes_fire());
        assert_eq!(
            rp_all.elements(),
            vec![
                MayaElement::Slag,
                MayaElement::Shock,
                MayaElement::Corrosive,
                MayaElement::Fire,
            ]
        );
    }

    #[test]
    fn maya_kill_skill_7s_timer_expiry_sub_sequence_relock_and_combat_hooks() {
        let mods = LiveMayaSkillModifiers::from_maya_ranks(
            true,
            &[
                (MayaSkillId::Inertia, 5),
                (MayaSkillId::KineticReflection, 5),
                (MayaSkillId::LifeTap, 5),
                (MayaSkillId::BlightPhoenix, 5),
                (MayaSkillId::SubSequence, 5),
                (MayaSkillId::Converge, 1),
                (MayaSkillId::Helios, 5),
                (MayaSkillId::Ruin, 1),
                (MayaSkillId::SweetRelease, 3),
                (MayaSkillId::Backdraft, 5),
                (MayaSkillId::Immolate, 5),
                (MayaSkillId::Recompense, 5),
                (MayaSkillId::Scorn, 1),
                (MayaSkillId::Res, 1),
            ],
        );

        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
        rt.set_player_level(15);
        rt.set_player_max_health(400.0);
        rt.set_shield_max(200.0);
        rt.set_maya_modifiers(mods);

        // 1. Kill-skill 7.0 s timer starts on enemy kill, boosts Inertia reload + Blight Phoenix + Life Tap, then expires.
        assert!(!rt.is_kill_skill_active());
        assert!((rt.live_weapon_multipliers().reload_speed_mult - 1.0).abs() < 1e-5);
        assert!(rt.on_enemy_killed(1));
        assert!(rt.is_kill_skill_active());
        assert!((rt.kill_skill_remaining_sec() - MAYA_KILL_SKILL_DURATION_SEC).abs() < 1e-5);
        assert!((rt.live_weapon_multipliers().reload_speed_mult - 1.50).abs() < 1e-5);
        let _ = rt.drain_maya_events();

        // Advance 2.0 s -> 4 Blight Phoenix pulses (0.5 s cadence) + Inertia shield regen; 5.0 s left.
        let _ = rt.tick(2.0, [0.0; 3], &[], None);
        let mid_events = rt.drain_maya_events();
        let bp_count = mid_events
            .iter()
            .filter(|e| matches!(e, MayaCombatEvent::BlightPhoenixAoE { .. }))
            .count();
        assert_eq!(bp_count, 4);
        assert!(mid_events
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::InertiaShieldRegen { amount } if *amount > 0.0)));
        assert!((rt.kill_skill_remaining_sec() - 5.0).abs() < 1e-4);

        // Life Tap & Immolate hooks during kill-skill window + FFYL.
        let dealt_ev = rt.on_player_damage_dealt(99, 1000.0, true, true);
        assert!(dealt_ev
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::LifeTapHeal { amount } if (*amount - 60.0).abs() < 1e-3)));
        assert!(dealt_ev
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::ImmolateBonusFire { target_id: 99, payload } if (payload.bonus_fire_damage - 500.0).abs() < 1e-3)));

        // Advance 5.0 s -> kill-skill timer expires cleanly, Inertia drops back to 1.0x reload!
        let _ = rt.tick(5.0, [0.0; 3], &[], None);
        let exp_events = rt.drain_maya_events();
        assert!(!rt.is_kill_skill_active());
        assert_eq!(rt.kill_skill_remaining_sec(), 0.0);
        assert!((rt.live_weapon_multipliers().reload_speed_mult - 1.0).abs() < 1e-5);
        assert!(exp_events
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::KillSkillsExpired)));
        // After kill-skill expiry, Life Tap no longer heals; non-FFYL no longer triggers Immolate.
        assert!(rt.on_player_damage_dealt(99, 1000.0, true, false).is_empty());

        // 2. Sub-Sequence re-lock: kill locked target 10 -> re-locks alive neighbor 20 for remaining duration!
        let enemies = [
            (10, [300.0, 0.0, 0.0], true),
            (20, [900.0, 0.0, 0.0], true),
        ];
        let _ = rt.activate([0.0; 3], [1.0, 0.0, 0.0], &enemies, None);
        assert_eq!(rt.phaselock_target_id(), Some(10));
        let start_maya = rt.drain_maya_events();
        assert!(start_maya
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::ConvergeSingularity { target_id: 10, .. })));
        assert!(start_maya
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::HeliosFireNova { target_id: 10, .. })));
        assert!(start_maya
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::RuinElementalCombo { target_id: 10, .. })));

        // Advance 1.5 s (3.5 s remaining), then kill target 10 -> Sub-Sequence re-locks target 20!
        let _ = rt.tick(1.5, [0.0; 3], &enemies, None);
        let remaining_before = rt.active_remaining_sec();
        let enemies_after_kill = [
            (10, [300.0, 0.0, 0.0], false),
            (20, [900.0, 0.0, 0.0], true),
        ];
        let (act_ev, sub_ev) = rt.on_phaselock_target_killed_with_subsequence(
            [300.0, 0.0, 0.0],
            &enemies_after_kill,
            0.25,
            None,
        );
        assert_eq!(rt.phase(), ActionSkillPhase::Active);
        assert_eq!(rt.phaselock_target_id(), Some(20));
        assert!((rt.active_remaining_sec() - remaining_before).abs() < 1e-5);
        assert!(act_ev
            .iter()
            .any(|e| matches!(e, ActionSkillEffectEvent::PhaselockHold { target_id: Some(20), .. })));
        assert!(sub_ev.iter().any(|e| matches!(
            e,
            MayaCombatEvent::SubSequenceRelock {
                previous_target_id: Some(10),
                new_target_id: 20,
                ..
            }
        )));
        assert!(sub_ev
            .iter()
            .any(|e| matches!(e, MayaCombatEvent::SweetReleaseOrbs { payload } if payload.orb_count == 3)));

        // Kill target 20 with no other alive enemy -> transitions cleanly into cooldown.
        let no_enemies = [
            (10, [300.0, 0.0, 0.0], false),
            (20, [900.0, 0.0, 0.0], false),
        ];
        let _ = rt.on_phaselock_target_killed_with_subsequence(
            [900.0, 0.0, 0.0],
            &no_enemies,
            0.0,
            None,
        );
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);

        // 3. Scorn melee-override cooldown, Backdraft melee & shield-deplete nova, Recompense, Res.
        let scorn_ev = rt.try_cast_scorn([0.0; 3], [1.0, 0.0, 0.0]);
        assert!(matches!(scorn_ev, Some(MayaCombatEvent::ScornOrbLaunched { .. })));
        assert!((rt.scorn_cooldown_remaining_sec() - SCORN_COOLDOWN_SEC).abs() < 1e-5);
        assert!(rt.try_cast_scorn([0.0; 3], [1.0, 0.0, 0.0]).is_none());

        assert!(matches!(
            rt.on_melee_hit_enemy(55),
            Some(MayaCombatEvent::BackdraftMeleeFire { target_id: 55, .. })
        ));
        assert!(matches!(
            rt.on_shield_changed(200.0, 0.0, 200.0, [10.0, 20.0, 0.0]),
            Some(MayaCombatEvent::BackdraftShieldNova { .. })
        ));
        // Second 0-shield hit without refilling to full must NOT re-trigger Backdraft nova.
        assert!(rt.on_shield_changed(0.0, 0.0, 200.0, [10.0, 20.0, 0.0]).is_none());

        assert!(matches!(
            rt.on_health_damage_taken(77, 80.0, false, true, 0.40),
            Some(MayaCombatEvent::RecompenseReflected { attacker_id: 77, damage }) if (damage - 80.0).abs() < 1e-4
        ));
        assert!(rt.on_health_damage_taken(77, 80.0, false, true, 0.90).is_none());

        // Recover Phaselock cooldown, then Res revives ally 5 and starts full cooldown.
        let _ = rt.tick(20.0, [0.0; 3], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Ready);
        assert_eq!(rt.try_res_ally(5), Some(MayaCombatEvent::ResReviveAlly { ally_id: 5 }));
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!(rt.scorn_cooldown_remaining_sec() == 0.0);
    }

    #[test]
    fn wb2_phaselock_standard_lift_suspension_vs_unliftable_boss_instant_damage_and_shorter_cooldown() {
        // 1. Target classification separates standard enemies from early-campaign & raid bosses.
        for standard in [
            "Bandit_Marauder",
            "Psycho_Melee",
            "Bullymong_Adult",
            "Bullymong_Monglet",
            "Skag_Pup",
            "Loader_Gun",
        ] {
            assert_eq!(
                classify_phaselock_target(false, standard),
                PhaselockTargetKind::StandardLiftable,
                "expected liftable target for {standard:?}"
            );
        }
        for boss in [
            "Boss_KnuckleDragger",
            "Knuckle Dragger",
            "Captain Flynt",
            "boss_flynt",
            "Boom Bewm",
            "PopDef_Boom",
            "Badass_Constructor",
        ] {
            assert_eq!(
                classify_phaselock_target(false, boss),
                PhaselockTargetKind::UnliftableBoss,
                "expected unliftable boss for {boss:?}"
            );
        }
        assert_eq!(
            classify_phaselock_target(true, "Synthetic_Heavy"),
            PhaselockTargetKind::UnliftableBoss
        );

        let build = LiveMayaSkillModifiers::from_maya_ranks(
            true,
            &[
                (MayaSkillId::Suspension, 5), // +2.5 s -> 7.5 s hold
                (MayaSkillId::Quicken, 5),    // +30% cooldown rate -> 13 / 1.3 = 10.0 s
                (MayaSkillId::Converge, 1),
                (MayaSkillId::Wreck, 5),
                (MayaSkillId::Elated, 5),
                (MayaSkillId::Helios, 5),
                (MayaSkillId::ChainReaction, 5),
                (MayaSkillId::Ruin, 1),
            ],
        );

        let bandit = PhaselockEnemySample::new(
            101,
            [350.0, 0.0, 10.0],
            true,
            PhaselockTargetKind::StandardLiftable,
        );
        let neighbor = PhaselockEnemySample::new(
            102,
            [550.0, 100.0, 10.0],
            true,
            PhaselockTargetKind::StandardLiftable,
        );
        let knuckledragger = PhaselockEnemySample::new(
            201,
            [400.0, 0.0, 10.0],
            true,
            PhaselockTargetKind::UnliftableBoss,
        );

        // 2. Standard enemy: full lift + Suspension extension (7.5 s), Wreck/Chain Reaction active, 0 instant boss damage.
        let lift_plan = eval_phaselock_cast(&build, bandit, 12, 5.0, 13.0, &[bandit, neighbor]);
        assert!(lift_plan.lifts_target);
        assert!(!lift_plan.charms_target);
        assert!(lift_plan.is_active_hold());
        assert!((lift_plan.hold_duration_sec - 7.5).abs() < 1e-4);
        assert!((lift_plan.cooldown_sec - 10.0).abs() < 1e-4);
        assert_eq!(lift_plan.refunded_cooldown_frac, 0.0);
        assert_eq!(lift_plan.direct_burst_damage, 0.0);
        assert!((lift_plan.orb_position[2] - (10.0 + PHASELOCK_LIFT_HEIGHT_UU)).abs() < 1e-4);
        assert!(lift_plan.wreck_bonuses.0 > 0.0 && lift_plan.wreck_bonuses.1 > 0.0);
        assert!((lift_plan.chain_reaction_chance - 0.40).abs() < 1e-5);
        assert!(lift_plan.elated_health_regen_pct > 0.0);
        assert!(lift_plan.converge.is_some());
        assert!(lift_plan.helios.is_some());
        assert!(lift_plan.ruin.is_some());
        let all_elems: Vec<DamageElement> = lift_plan
            .all_elemental_applications()
            .into_iter()
            .map(|a| a.element)
            .collect();
        assert_eq!(
            all_elems,
            vec![
                DamageElement::Fire,
                DamageElement::Slag,
                DamageElement::Shock,
                DamageElement::Corrosive,
            ]
        );

        // 3. Unliftable boss (Knuckle Dragger / Flynt / Boom Bewm): instant direct burst + immediate Converge/Helios/Ruin + shorter cooldown!
        let boss_plan = eval_phaselock_cast(
            &build,
            knuckledragger,
            12,
            5.0,
            13.0,
            &[knuckledragger, neighbor],
        );
        assert!(!boss_plan.lifts_target);
        assert!(!boss_plan.charms_target);
        assert!(!boss_plan.is_active_hold());
        assert_eq!(boss_plan.hold_duration_sec, 0.0);
        assert_eq!(boss_plan.orb_position, knuckledragger.position);
        assert!(
            (boss_plan.direct_burst_damage - phaselock_boss_direct_damage(12)).abs() < 1e-3,
            "unexpected boss burst: {:?}",
            boss_plan.direct_burst_damage
        );
        assert!(boss_plan.direct_burst_damage > PHASELOCK_BOSS_BASE_DAMAGE_LV1);
        assert!((boss_plan.cooldown_sec - 5.0).abs() < 1e-4);
        assert!(boss_plan.cooldown_sec < lift_plan.cooldown_sec);
        assert!((boss_plan.refunded_cooldown_frac - 0.50).abs() < 1e-5);
        assert_eq!(boss_plan.wreck_bonuses, (0.0, 0.0));
        assert_eq!(boss_plan.chain_reaction_chance, 0.0);
        assert_eq!(boss_plan.converge.as_ref().expect("boss converge").delay_sec, 0.0);
        assert_eq!(boss_plan.helios.as_ref().expect("boss helios").delay_sec, 0.0);
        assert_eq!(boss_plan.ruin.as_ref().expect("boss ruin").delay_sec, 0.0);
        assert!(boss_plan
            .all_elemental_applications()
            .iter()
            .all(|a| a.delay_sec == 0.0));

        // 4. Thoughtlock charms liftable targets (no Z lift) but never charms unliftable bosses.
        let tl_build = LiveMayaSkillModifiers::from_maya_ranks(true, &[(MayaSkillId::Thoughtlock, 1)]);
        let tl_bandit = eval_phaselock_cast(&tl_build, bandit, 10, 5.0, 13.0, &[bandit]);
        assert!(!tl_bandit.lifts_target && tl_bandit.charms_target && tl_bandit.is_active_hold());
        assert!((tl_bandit.hold_duration_sec - 9.0).abs() < 1e-4);
        let tl_boss = eval_phaselock_cast(&tl_build, knuckledragger, 10, 5.0, 13.0, &[knuckledragger]);
        assert!(!tl_boss.charms_target && !tl_boss.lifts_target && tl_boss.direct_burst_damage > 0.0);

        // 5. ActionSkillRuntime::activate_phaselock_classified end-to-end (liftable -> Active, boss -> shorter Cooldown, whiff -> 3s).
        let mut rt = ActionSkillRuntime::for_class(VaultHunterClass::Siren);
        rt.set_player_level(12);
        rt.set_maya_modifiers(build);

        // Standard enemy enters Active for 7.5 s.
        let act_std = rt
            .activate_phaselock_classified([0.0; 3], &[bandit, neighbor], None)
            .expect("standard phaselock");
        assert_eq!(act_std.target_id, 101);
        assert_eq!(rt.phase(), ActionSkillPhase::Active);
        assert!((rt.active_remaining_sec() - 7.5).abs() < 1e-4);
        assert_eq!(rt.phaselock_target_id(), Some(101));
        let _ = rt.drain_maya_events();

        // Advance past 7.5 s hold + 10.0 s cooldown -> Ready.
        let _ = rt.tick(7.5, [0.0; 3], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!((rt.cooldown_remaining_sec() - 10.0).abs() < 1e-4);
        let _ = rt.tick(10.0, [0.0; 3], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Ready);

        // Boss enemy enters Cooldown immediately with 5.0 s shorter cooldown & queues Converge/Helios/Ruin.
        let act_boss = rt
            .activate_phaselock_classified([0.0; 3], &[knuckledragger, neighbor], None)
            .expect("boss phaselock fallback");
        assert_eq!(act_boss.target_id, 201);
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert_eq!(rt.phaselock_target_id(), None);
        assert!((rt.cooldown_remaining_sec() - 5.0).abs() < 1e-4);
        let boss_evs = rt.drain_maya_events();
        assert!(boss_evs.iter().any(|e| matches!(e, MayaCombatEvent::ConvergeSingularity { target_id: 201, .. })));
        assert!(boss_evs.iter().any(|e| matches!(e, MayaCombatEvent::HeliosFireNova { target_id: 201, .. })));
        assert!(boss_evs.iter().any(|e| matches!(e, MayaCombatEvent::RuinElementalCombo { target_id: 201, .. })));

        // Advance 5.0 s -> Ready again (faster than standard 10.0 s!).
        let _ = rt.tick(5.0, [0.0; 3], &[], None);
        assert_eq!(rt.phase(), ActionSkillPhase::Ready);

        // Whiff with empty enemy slice -> returns None and enters 3.0 s partial cooldown.
        assert!(rt.activate_phaselock_classified([0.0; 3], &[], None).is_none());
        assert_eq!(rt.phase(), ActionSkillPhase::Cooldown);
        assert!((rt.cooldown_remaining_sec() - PHASELOCK_WHIFF_COOLDOWN_SEC).abs() < 1e-4);
    }

    #[test]
    fn wb2_converge_helios_ruin_cloud_kill_and_sweet_release_scale_across_ranks_0_to_5_and_levels_1_to_50() {
        let center = [100.0, 200.0, 20.0];
        let enemies = [
            PhaselockEnemySample::new(1, center, true, PhaselockTargetKind::StandardLiftable), // primary locked
            PhaselockEnemySample::new(2, [300.0, 200.0, 20.0], true, PhaselockTargetKind::StandardLiftable), // 200 uu
            PhaselockEnemySample::new(3, [100.0, 500.0, 20.0], true, PhaselockTargetKind::UnliftableBoss), // 300 uu boss
            PhaselockEnemySample::new(4, [950.0, 200.0, 20.0], true, PhaselockTargetKind::StandardLiftable), // 850 uu out of range
            PhaselockEnemySample::new(5, [200.0, 200.0, 20.0], false, PhaselockTargetKind::StandardLiftable), // dead
        ];

        // Rank 0 returns None for all evaluators.
        let neutral = LiveMayaSkillModifiers::default();
        assert!(eval_converge_pull(&neutral, Some(1), center, 10, &enemies, false).is_none());
        assert!(eval_helios_burst(&neutral, center, 10, &enemies, false).is_none());
        assert!(eval_ruin_burst(&neutral, center, 10, &enemies, false).is_none());
        assert!(eval_cloud_kill_tick(&neutral, center, 10, 0.5, &enemies).is_none());
        assert!(eval_sweet_release_orbs(&neutral, center, [0.0; 3], 100.0, 400.0).is_none());

        // Rank scaling sweep (ranks 1..=5) at fixed level 10.
        let mut prev_conv = 0.0f32;
        let mut prev_helios = 0.0f32;
        let mut prev_ruin = 0.0f32;
        let mut prev_ck = 0.0f32;
        let mut prev_sr_heal = 0.0f32;
        for rank in 1u8..=5 {
            let mods = LiveMayaSkillModifiers {
                converge_rank: rank,
                helios_rank: rank,
                ruin_rank: rank,
                cloud_kill_rank: rank,
                sweet_release_rank: rank,
                ..LiveMayaSkillModifiers::default()
            };

            let conv = eval_converge_pull(&mods, Some(1), center, 10, &enemies, false).expect("converge");
            // Includes IDs 2 and 3; excludes primary 1, out-of-range 4, and dead 5.
            assert_eq!(conv.pulls.len(), 2);
            assert_eq!(conv.pulls[0].target_id, 2);
            assert_eq!(conv.pulls[1].target_id, 3);
            // Liftable neighbor 2 pulled strictly inward (-X toward center 100 from 300) and capped.
            let v2 = conv.pulls[0].pull_velocity_uu_s;
            assert!(v2[0] < 0.0 && v2[2] > 0.0);
            let speed2 = sqrt_f64(
                f64::from(v2[0]) * f64::from(v2[0])
                    + f64::from(v2[1]) * f64::from(v2[1])
                    + f64::from(v2[2]) * f64::from(v2[2]),
            ) as f32;
            assert!(speed2.is_finite() && speed2 <= CONVERGE_MAX_PULL_SPEED_UU_S + 1e-2);
            // Unliftable boss neighbor 3 receives radial damage with zero pull displacement.
            assert_eq!(conv.pulls[1].pull_velocity_uu_s, [0.0, 0.0, 0.0]);
            assert!(conv.pulls[0].damage > prev_conv);
            prev_conv = conv.pulls[0].damage;

            let helios = eval_helios_burst(&mods, center, 10, &enemies, false).expect("helios");
            assert_eq!(helios.applications.len(), 1);
            assert_eq!(helios.applications[0].element, DamageElement::Fire);
            assert_eq!(helios.hits.len(), 3); // IDs 1, 2, 3 within 650 uu
            assert!(helios.applications[0].burst_damage > prev_helios);
            prev_helios = helios.applications[0].burst_damage;

            let ruin = eval_ruin_burst(&mods, center, 10, &enemies, false).expect("ruin");
            let elems: Vec<DamageElement> = ruin.applications.iter().map(|a| a.element).collect();
            assert_eq!(
                elems,
                vec![
                    DamageElement::Fire,
                    DamageElement::Slag,
                    DamageElement::Shock,
                    DamageElement::Corrosive,
                ]
            );
            let shock_dmg = ruin.applications[2].burst_damage;
            assert!(shock_dmg > prev_ruin);
            prev_ruin = shock_dmg;

            let ck = eval_cloud_kill_tick(&mods, center, 10, 0.5, &enemies).expect("cloud kill");
            assert_eq!(ck.applications[0].element, DamageElement::Corrosive);
            assert_eq!(ck.hits.len(), 2); // IDs 1 (0 uu) & 2 (200 uu) inside 250 uu; boss 3 at 300 uu excluded
            assert!(ck.applications[0].burst_damage > prev_ck);
            prev_ck = ck.applications[0].burst_damage;

            let sr = eval_sweet_release_orbs(&mods, center, [0.0; 3], 100.0, 500.0).expect("sweet release");
            assert_eq!(sr.orb_count, rank);
            assert!((sr.heal_per_orb - 60.0).abs() < 1e-4);
            assert!(sr.total_heal > prev_sr_heal && sr.total_heal <= 400.0);
            prev_sr_heal = sr.total_heal;
        }

        // Level scaling sweep (levels 1..=50) follows exact 1.13^(level - 1) curve.
        let mods_l = LiveMayaSkillModifiers::from_maya_ranks(
            true,
            &[
                (MayaSkillId::Converge, 1),
                (MayaSkillId::Helios, 3),
                (MayaSkillId::Ruin, 1),
                (MayaSkillId::CloudKill, 1),
            ],
        );
        let levels = [1u8, 5, 10, 20, 35, 50];
        let conv_l1 = eval_converge_pull(&mods_l, Some(1), center, 1, &enemies, false)
            .unwrap()
            .pulls[0]
            .damage;
        let helios_l1 = eval_helios_burst(&mods_l, center, 1, &enemies, false)
            .unwrap()
            .applications[0]
            .burst_damage;
        let ruin_l1 = eval_ruin_burst(&mods_l, center, 1, &enemies, false)
            .unwrap()
            .applications[1]
            .burst_damage;
        let ck_l1 = eval_cloud_kill_tick(&mods_l, center, 1, 0.5, &enemies)
            .unwrap()
            .applications[0]
            .burst_damage;
        let boss_l1 = phaselock_boss_direct_damage(1);

        let mut last_ruin = 0.0f32;
        for lvl in levels {
            let expected_scale = pow_f64(LEVEL_SCALING_BASE, f64::from(lvl - 1)) as f32;
            let conv_dmg = eval_converge_pull(&mods_l, Some(1), center, lvl, &enemies, false)
                .unwrap()
                .pulls[0]
                .damage;
            let helios_dmg = eval_helios_burst(&mods_l, center, lvl, &enemies, false)
                .unwrap()
                .applications[0]
                .burst_damage;
            let ruin_dmg = eval_ruin_burst(&mods_l, center, lvl, &enemies, false)
                .unwrap()
                .applications[1]
                .burst_damage;
            let ck_dmg = eval_cloud_kill_tick(&mods_l, center, lvl, 0.5, &enemies)
                .unwrap()
                .applications[0]
                .burst_damage;
            let boss_dmg = phaselock_boss_direct_damage(lvl);

            assert!(((conv_dmg / conv_l1) - expected_scale).abs() / expected_scale < 1e-4);
            assert!(((helios_dmg / helios_l1) - expected_scale).abs() / expected_scale < 1e-4);
            assert!(((ruin_dmg / ruin_l1) - expected_scale).abs() / expected_scale < 1e-4);
            assert!(((ck_dmg / ck_l1) - expected_scale).abs() / expected_scale < 1e-4);
            assert!(((boss_dmg / boss_l1) - expected_scale).abs() / expected_scale < 1e-4);
            assert!(ruin_dmg > last_ruin);
            last_ruin = ruin_dmg;
        }
    }

    #[test]
    fn wb2_bl2_full_elemental_defense_matrix_slag_and_type_a_b_crit_multipliers() {
        // Complete 6 x 3 Normal Mode (NVHM) matrix.
        let normal_expected = [
            (DamageElement::Normal, TargetSurface::Flesh, 1.0),
            (DamageElement::Normal, TargetSurface::Shield, 1.0),
            (DamageElement::Normal, TargetSurface::Armor, 0.8),
            (DamageElement::Fire, TargetSurface::Flesh, 1.5),
            (DamageElement::Fire, TargetSurface::Shield, 0.75),
            (DamageElement::Fire, TargetSurface::Armor, 0.75),
            (DamageElement::Shock, TargetSurface::Flesh, 1.0),
            (DamageElement::Shock, TargetSurface::Shield, 2.0),
            (DamageElement::Shock, TargetSurface::Armor, 1.0),
            (DamageElement::Corrosive, TargetSurface::Flesh, 0.9),
            (DamageElement::Corrosive, TargetSurface::Shield, 0.75),
            (DamageElement::Corrosive, TargetSurface::Armor, 1.5),
            (DamageElement::Slag, TargetSurface::Flesh, 1.0),
            (DamageElement::Slag, TargetSurface::Shield, 1.0),
            (DamageElement::Slag, TargetSurface::Armor, 1.0),
            (DamageElement::Explosive, TargetSurface::Flesh, 1.0),
            (DamageElement::Explosive, TargetSurface::Shield, 0.8),
            (DamageElement::Explosive, TargetSurface::Armor, 1.0),
        ];
        for (elem, surf, want) in normal_expected {
            let got = bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, elem, surf);
            assert!(
                (got - want).abs() < 1e-6,
                "Normal {elem:?} vs {surf:?}: got {got:?}, want {want:?}"
            );
        }

        // Complete 6 x 3 TVHM / UVHM matrix.
        let tvhm_expected = [
            (DamageElement::Normal, TargetSurface::Flesh, 1.0),
            (DamageElement::Normal, TargetSurface::Shield, 1.0),
            (DamageElement::Normal, TargetSurface::Armor, 0.8),
            (DamageElement::Fire, TargetSurface::Flesh, 1.75),
            (DamageElement::Fire, TargetSurface::Shield, 0.4),
            (DamageElement::Fire, TargetSurface::Armor, 0.4),
            (DamageElement::Shock, TargetSurface::Flesh, 1.0),
            (DamageElement::Shock, TargetSurface::Shield, 2.5),
            (DamageElement::Shock, TargetSurface::Armor, 1.0),
            (DamageElement::Corrosive, TargetSurface::Flesh, 0.6),
            (DamageElement::Corrosive, TargetSurface::Shield, 0.4),
            (DamageElement::Corrosive, TargetSurface::Armor, 1.75),
            (DamageElement::Slag, TargetSurface::Flesh, 1.0),
            (DamageElement::Slag, TargetSurface::Shield, 1.0),
            (DamageElement::Slag, TargetSurface::Armor, 1.0),
            (DamageElement::Explosive, TargetSurface::Flesh, 1.0),
            (DamageElement::Explosive, TargetSurface::Shield, 0.8),
            (DamageElement::Explosive, TargetSurface::Armor, 1.0),
        ];
        for mode in [Bl2PlaythroughMode::Tvhm, Bl2PlaythroughMode::Uvhm] {
            for (elem, surf, want) in tvhm_expected {
                let got = bl2_element_surface_multiplier(mode, elem, surf);
                assert!(
                    (got - want).abs() < 1e-6,
                    "{mode:?} {elem:?} vs {surf:?}: got {got:?}, want {want:?}"
                );
            }
        }

        // Key tactical inequalities: Fire > Flesh, Shock > Shield, Corrosive > Armor, Explosive > Normal vs Armor.
        assert!(
            bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Fire, TargetSurface::Flesh)
                > bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Normal, TargetSurface::Flesh)
        );
        assert!(
            bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Shock, TargetSurface::Shield)
                > bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Fire, TargetSurface::Shield)
        );
        assert!(
            bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Corrosive, TargetSurface::Armor)
                > bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Explosive, TargetSurface::Armor)
        );
        assert!(
            bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Explosive, TargetSurface::Armor)
                > bl2_element_surface_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Normal, TargetSurface::Armor)
        );

        // Slag amplification: 2.0x non-Slag / 1.0x Slag-vs-Slag in Normal & TVHM; 3.0x / 1.5x in UVHM.
        for elem in [
            DamageElement::Normal,
            DamageElement::Fire,
            DamageElement::Shock,
            DamageElement::Corrosive,
            DamageElement::Explosive,
        ] {
            assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Normal, elem, false, None), 1.0);
            assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Normal, elem, true, None), 2.0);
            assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Tvhm, elem, true, None), 2.0);
            assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Uvhm, elem, true, None), 3.0);
        }
        assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Slag, true, None), 1.0);
        assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Tvhm, DamageElement::Slag, true, None), 1.0);
        assert_eq!(bl2_slag_multiplier(Bl2PlaythroughMode::Uvhm, DamageElement::Slag, true, None), 1.5);
        // Parameterized custom override.
        let custom_slag = Bl2SlagConfig {
            non_slag_mult: 2.5,
            slag_vs_slag_mult: 1.25,
        };
        assert_eq!(
            bl2_slag_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Fire, true, Some(custom_slag)),
            2.5
        );
        assert_eq!(
            bl2_slag_multiplier(Bl2PlaythroughMode::Normal, DamageElement::Slag, true, Some(custom_slag)),
            1.25
        );

        // Type A (additive) vs Type B (multiplicative) critical hit math + DoT non-crit rule.
        assert_eq!(bl2_crit_multiplier(Bl2CritParams::non_crit(), false), 1.0);
        assert_eq!(bl2_crit_multiplier(Bl2CritParams::crit(1.0, 0.25, 0.15), true), 1.0);
        assert!((bl2_crit_multiplier(Bl2CritParams::crit(0.0, 0.0, 0.0), false) - 2.0).abs() < 1e-6);
        // Sniper (+100% Type A) + Mind's Eye g5 (+25% Type A) + Jakobs (+15% Type B) = 2 * 2.25 * 1.15 = 5.175.
        let sniper_crit = Bl2CritParams::crit(1.0, 0.25, 0.15);
        assert!((bl2_crit_multiplier(sniper_crit, false) - 5.175).abs() < 1e-5);
        // AR -20% crit penalty divisor (1.2): 2.0 / 1.2 = 1.6666667.
        let ar_crit = Bl2CritParams {
            is_crit: true,
            crit_penalty_divisor: 1.2,
            ..Bl2CritParams::default()
        };
        assert!((bl2_crit_multiplier(ar_crit, false) - (2.0 / 1.2)).abs() < 1e-5);

        // Full eval_bl2_damage_multiplier: Slagged Fire crit on Flesh in Normal = 1.5 * 2.0 * 5.175 = 15.525.
        let breakdown = eval_bl2_damage_multiplier(Bl2DamageMultiplierInput {
            mode: Bl2PlaythroughMode::Normal,
            element: DamageElement::Fire,
            surface: TargetSurface::Flesh,
            target_slagged: true,
            slag_override: None,
            crit: sniper_crit,
            is_status_dot: false,
        });
        assert!((breakdown.surface_mult - 1.5).abs() < 1e-6);
        assert!((breakdown.slag_mult - 2.0).abs() < 1e-6);
        assert!((breakdown.crit_mult - 5.175).abs() < 1e-5);
        assert!((breakdown.total_mult - 15.525).abs() < 1e-4);

        // NaN/Inf crit parameters sanitize cleanly without producing non-finite output.
        let bad_crit = Bl2CritParams {
            is_crit: true,
            base_crit_mult: f32::NAN,
            weapon_crit_bonus_type_a: f32::INFINITY,
            skill_crit_bonus_type_a: f32::NEG_INFINITY,
            multiplicative_crit_bonus_type_b: f32::NAN,
            crit_penalty_divisor: 0.0,
        };
        let sanitized = bl2_crit_multiplier(bad_crit, false);
        assert!(sanitized.is_finite() && (sanitized - 2.0).abs() < 1e-5);
    }

    #[test]
    fn wb2_shield_overflow_splitter_carries_only_unconsumed_damage_into_flesh_and_armor() {
        // 1. Shock shot breaks shield (2.0x) and carries ONLY unconsumed raw fraction into Flesh (1.0x).
        // Raw 100 -> 200 effective shield dmg vs 120 shield -> 60% consumed, 40% (raw 40) overflows to Flesh -> 40 health dmg!
        let shock_split = apply_damage_through_shield_and_armor(
            100.0,
            DamageElement::Shock,
            Bl2PlaythroughMode::Normal,
            120.0,
            200.0,
            TargetSurface::Flesh,
            false,
            Bl2CritParams::non_crit(),
            false,
            false,
        );
        assert!(shock_split.shield_broken);
        assert!(!shock_split.killed);
        assert!((shock_split.shield_damage - 120.0).abs() < 1e-4);
        assert!((shock_split.overflow_fraction - 0.40).abs() < 1e-5);
        assert!((shock_split.health_damage - 40.0).abs() < 1e-4);
        assert!((shock_split.remaining_shield - 0.0).abs() < 1e-6);
        assert!((shock_split.remaining_health - 160.0).abs() < 1e-4);
        assert!((shock_split.total_damage - 160.0).abs() < 1e-4);

        // 2. Fire shot breaks small shield (0.75x) and overflows remaining 60% raw into Flesh (1.50x).
        // Raw 100 -> 75 effective shield dmg vs 30 shield -> 45 / 0.75 = 60 raw left -> 60 * 1.50 = 90 Flesh dmg!
        let fire_split = apply_damage_through_shield_and_armor(
            100.0,
            DamageElement::Fire,
            Bl2PlaythroughMode::Normal,
            30.0,
            200.0,
            TargetSurface::Flesh,
            false,
            Bl2CritParams::non_crit(),
            false,
            false,
        );
        assert!(fire_split.shield_broken);
        assert!((fire_split.shield_damage - 30.0).abs() < 1e-4);
        assert!((fire_split.overflow_fraction - 0.60).abs() < 1e-5);
        assert!((fire_split.health_damage - 90.0).abs() < 1e-4);
        assert!((fire_split.remaining_health - 110.0).abs() < 1e-4);

        // 3. Corrosive shot breaks shield (0.75x) and overflows into Armor (1.50x).
        // Raw 100 -> 75 effective shield dmg vs 60 shield -> 15 / 0.75 = 20 raw left -> 20 * 1.50 = 30 Armor dmg!
        let corr_split = apply_damage_through_shield_and_armor(
            100.0,
            DamageElement::Corrosive,
            Bl2PlaythroughMode::Normal,
            60.0,
            200.0,
            TargetSurface::Armor,
            false,
            Bl2CritParams::non_crit(),
            false,
            false,
        );
        assert!(corr_split.shield_broken);
        assert!((corr_split.shield_damage - 60.0).abs() < 1e-4);
        assert!((corr_split.overflow_fraction - 0.20).abs() < 1e-5);
        assert!((corr_split.health_damage - 30.0).abs() < 1e-4);
        assert!((corr_split.remaining_health - 170.0).abs() < 1e-4);

        // 4. TVHM Shock + Slag + Crit overflow into Armor: raw 100 * 2.0 (slag) * 2.0 (crit) = 400 pre-surface.
        // Effective shield dmg = 400 * 2.5 = 1000 vs 250 shield -> 750 / 2.5 = 300 pre-surface left -> 300 * 1.0 = 300 Armor dmg!
        let tvhm_split = apply_damage_through_shield_and_armor(
            100.0,
            DamageElement::Shock,
            Bl2PlaythroughMode::Tvhm,
            250.0,
            500.0,
            TargetSurface::Armor,
            true,
            Bl2CritParams::crit(0.0, 0.0, 0.0),
            false,
            false,
        );
        assert!(tvhm_split.shield_broken);
        assert!((tvhm_split.shield_damage - 250.0).abs() < 1e-4);
        assert!((tvhm_split.overflow_fraction - 0.75).abs() < 1e-5);
        assert!((tvhm_split.health_damage - 300.0).abs() < 1e-3);
        assert!((tvhm_split.remaining_health - 200.0).abs() < 1e-3);

        // 5. Partial shield hit (no overflow) and shield-bypassing hit (Trespasser).
        let partial = apply_damage_through_shield_and_armor(
            40.0,
            DamageElement::Shock,
            Bl2PlaythroughMode::Normal,
            100.0,
            200.0,
            TargetSurface::Flesh,
            false,
            Bl2CritParams::non_crit(),
            false,
            false,
        );
        assert!(!partial.shield_broken);
        assert_eq!(partial.overflow_fraction, 0.0);
        assert_eq!(partial.health_damage, 0.0);
        assert!((partial.remaining_shield - 20.0).abs() < 1e-4);

        let bypass = apply_damage_through_shield_and_armor(
            100.0,
            DamageElement::Fire,
            Bl2PlaythroughMode::Normal,
            500.0,
            100.0,
            TargetSurface::Flesh,
            false,
            Bl2CritParams::non_crit(),
            false,
            true,
        );
        assert!(!bypass.shield_broken);
        assert!(bypass.killed);
        assert_eq!(bypass.shield_damage, 0.0);
        assert!((bypass.remaining_shield - 500.0).abs() < 1e-4);
        assert!((bypass.health_damage - 150.0).abs() < 1e-4);
        assert!((bypass.applied_health_damage - 100.0).abs() < 1e-4);
        assert_eq!(bypass.remaining_health, 0.0);

        // 6. Non-finite / zero damage leaves pools intact.
        for bad in [0.0, -50.0, f32::NAN, f32::INFINITY] {
            let safe = apply_damage_through_shield_and_armor(
                bad,
                DamageElement::Normal,
                Bl2PlaythroughMode::Normal,
                80.0,
                120.0,
                TargetSurface::Flesh,
                false,
                Bl2CritParams::non_crit(),
                false,
                false,
            );
            assert_eq!(safe.total_damage, 0.0);
            assert_eq!(safe.remaining_shield, 80.0);
            assert_eq!(safe.remaining_health, 120.0);
            assert!(!safe.shield_broken && !safe.killed);
        }
    }

    #[test]
    fn wb2_melee_lunge_cone_selection_and_knockback_velocity_clamping() {
        let player_pos = [0.0, 0.0, 0.0];
        let look_dir = [1.0, 0.0, 0.0];

        // 1. Ignores behind, outside-cone, too-far, too-high, and dead targets.
        let invalid_targets = [
            MeleeLungeTarget::new(1, [-120.0, 0.0, 0.0], true),   // behind player
            MeleeLungeTarget::new(2, [80.0, 140.0, 0.0], true),   // > 60 deg off-axis
            MeleeLungeTarget::new(3, [250.0, 0.0, 0.0], true),    // beyond 200 uu range
            MeleeLungeTarget::new(4, [120.0, 0.0, 180.0], true),  // > 140 uu vertical delta
            MeleeLungeTarget::new(5, [120.0, 0.0, 0.0], false),   // dead
        ];
        assert!(compute_melee_lunge_step(
            player_pos,
            look_dir,
            &invalid_targets,
            MELEE_LUNGE_DEFAULT_RANGE_UU,
        )
        .is_none());

        // 2. Picks centered enemy over closer off-center enemy inside the aiming cone.
        let mixed_targets = [
            MeleeLungeTarget::new(10, [110.0, 65.0, 0.0], true),  // ~30.6 deg off-axis, ~128 uu
            MeleeLungeTarget::new(20, [160.0, 0.0, 0.0], true),   // 0 deg centered, 160 uu -> winner!
            MeleeLungeTarget::new(30, [-50.0, 0.0, 0.0], true),   // behind
            MeleeLungeTarget::new(40, [260.0, 0.0, 0.0], true),   // too far
        ];
        let step = compute_melee_lunge_step(
            player_pos,
            look_dir,
            &mixed_targets,
            MELEE_LUNGE_DEFAULT_RANGE_UU,
        )
        .expect("centered lunge target");
        assert_eq!(step.target_id, 20);
        // Standoff = 36 + 36 = 72 uu -> lunge forward by 160 - 72 = 88 uu on +X.
        assert!((step.delta_uu[0] - 88.0).abs() < 1e-4);
        assert!(step.delta_uu[1].abs() < 1e-5);
        assert_eq!(step.delta_uu[2], 0.0);
        assert!((step.aim_dot - 1.0).abs() < 1e-5);
        assert!((step.velocity_uu_s[0] - (88.0 / MELEE_LUNGE_DURATION_SEC)).abs() < 1e-2);

        // 3. Point-blank enemy within standoff returns zero displacement without clipping inside target.
        let point_blank = [MeleeLungeTarget::new(50, [50.0, 0.0, 0.0], true)];
        let pb_step = compute_melee_lunge_step(
            player_pos,
            look_dir,
            &point_blank,
            MELEE_LUNGE_DEFAULT_RANGE_UU,
        )
        .expect("point-blank lunge target");
        assert_eq!(pb_step.target_id, 50);
        assert_eq!(pb_step.delta_uu, [0.0, 0.0, 0.0]);

        // 4. NaN / zero look_dir / non-positive range return None safely.
        assert!(compute_melee_lunge_step(player_pos, [0.0, 0.0, 0.0], &mixed_targets, 200.0).is_none());
        assert!(compute_melee_lunge_step(player_pos, [f32::NAN, 0.0, 0.0], &mixed_targets, 200.0).is_none());
        assert!(compute_melee_lunge_step([f32::INFINITY, 0.0, 0.0], look_dir, &mixed_targets, 200.0).is_none());
        assert!(compute_melee_lunge_step(player_pos, look_dir, &mixed_targets, 0.0).is_none());
        assert!(compute_melee_lunge_step(player_pos, look_dir, &mixed_targets, f32::NAN).is_none());

        // 5. Knockback velocity pushes away from origin with lift and caps total 3D speed safely.
        let kb = compute_knockback_velocity([0.0, 0.0, 0.0], [30.0, 40.0, 0.0], 500.0, 220.0);
        assert!((kb[0] - 300.0).abs() < 1e-3);
        assert!((kb[1] - 400.0).abs() < 1e-3);
        assert!((kb[2] - 220.0).abs() < 1e-3);

        // Huge force + lift gets clamped cleanly to MAX_KNOCKBACK_SPEED_UU_S.
        let clamped = compute_knockback_velocity([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 50_000.0, 20_000.0);
        let speed = sqrt_f64(
            f64::from(clamped[0]) * f64::from(clamped[0])
                + f64::from(clamped[1]) * f64::from(clamped[1])
                + f64::from(clamped[2]) * f64::from(clamped[2]),
        ) as f32;
        assert!(clamped.iter().all(|c| c.is_finite()));
        assert!(speed <= MAX_KNOCKBACK_SPEED_UU_S + 1e-2, "speed exceeded cap: {speed:?}");
        assert!(clamped[0] > 0.0 && clamped[2] > 0.0);

        // Coincident origin == target yields pure vertical lift (no NaN, no horizontal bias).
        let same_pt = compute_knockback_velocity([10.0, 20.0, 5.0], [10.0, 20.0, 5.0], 400.0, 250.0);
        assert_eq!(same_pt, [0.0, 0.0, 250.0]);

        // Non-finite inputs return finite zeroed/sanitized vectors.
        assert_eq!(
            compute_knockback_velocity([f32::NAN, 0.0, 0.0], [10.0, 0.0, 0.0], 500.0, 200.0),
            [0.0, 0.0, 0.0]
        );
        assert_eq!(
            compute_knockback_velocity([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], 500.0, 200.0),
            [0.0, 0.0, 0.0]
        );
        let nan_force = compute_knockback_velocity([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], f32::NAN, f32::NEG_INFINITY);
        assert_eq!(nan_force, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn eval_status_dot_tick_damage_applies_slag_surface_and_guards_non_finite() {
        let normal = Bl2PlaythroughMode::Normal;
        // NVHM Fire vs Flesh = 1.5x, Slag = 2.0x -> 3.0x total.
        let slagged_fire = eval_status_dot_tick_damage(20.0, DamageElement::Fire, TargetSurface::Flesh, true, normal);
        assert!((slagged_fire - 60.0).abs() < 1e-6, "got {slagged_fire}");

        // UVHM Fire vs Flesh = 1.75x, Slag = 3.0x -> 5.25x total.
        let uvhm_slagged_fire =
            eval_status_dot_tick_damage(20.0, DamageElement::Fire, TargetSurface::Flesh, true, Bl2PlaythroughMode::Uvhm);
        assert!((uvhm_slagged_fire - 105.0).abs() < 1e-6, "got {uvhm_slagged_fire}");

        // Shock vs Shield = 2.0x (unslagged), 4.0x (slagged).
        let shock_shield = eval_status_dot_tick_damage(15.0, DamageElement::Shock, TargetSurface::Shield, false, normal);
        assert!((shock_shield - 30.0).abs() < 1e-6, "got {shock_shield}");
        let slagged_shock_shield =
            eval_status_dot_tick_damage(15.0, DamageElement::Shock, TargetSurface::Shield, true, normal);
        assert!((slagged_shock_shield - 60.0).abs() < 1e-6, "got {slagged_shock_shield}");

        // Corrosive vs Armor = 1.5x (unslagged), 3.0x (slagged).
        let corr_armor = eval_status_dot_tick_damage(18.0, DamageElement::Corrosive, TargetSurface::Armor, false, normal);
        assert!((corr_armor - 27.0).abs() < 1e-6, "got {corr_armor}");

        // Slag vs Slagged target in Normal stays 1.0x (no self-amplification).
        let slag_on_slag = eval_status_dot_tick_damage(10.0, DamageElement::Slag, TargetSurface::Flesh, true, normal);
        assert!((slag_on_slag - 10.0).abs() < 1e-6, "got {slag_on_slag}");

        // Non-finite, zero, and negative inputs clamp safely to 0.0; extreme values cap cleanly.
        for bad in [f64::NAN, f64::INFINITY, -25.0, 0.0] {
            let clamped = eval_status_dot_tick_damage(bad, DamageElement::Fire, TargetSurface::Flesh, true, normal);
            assert_eq!(clamped, 0.0);
        }
        let capped = eval_status_dot_tick_damage(1e12, DamageElement::Fire, TargetSurface::Flesh, true, normal);
        assert_eq!(capped, MAX_STATUS_DOT_TICK_DAMAGE);
    }

    #[test]
    fn elemental_dot_fx_throttler_prevents_audio_spam_across_five_bandits_and_stops_on_death() {
        let mut throttler = ElementalDotFxThrottler::new();
        assert!(throttler.audio_cooldown_sec() >= 0.35);

        // 5 burning bandits tick simultaneously at t = 0.33 s:
        // all 5 get VFX at their own positions, but ONLY 1 Fire crackle audio cue fires!
        let mut fire_audio_count = 0usize;
        let mut fire_vfx_count = 0usize;
        for bandit_id in 1..=5u64 {
            let pos = [bandit_id as f32 * 100.0, 0.0, 80.0];
            let out = throttler
                .evaluate_tick(bandit_id, DamageElement::Fire, pos, 12.0, true, 0.33, true)
                .expect("alive burning bandit tick");
            assert_eq!(out.kind, ElementalDotFxKind::Burn);
            assert_eq!(out.position_uu, pos);
            if out.emit_vfx {
                fire_vfx_count += 1;
            }
            if out.emit_audio {
                fire_audio_count += 1;
            }
        }
        assert_eq!(fire_vfx_count, 5, "each burning bandit must emit its own flame-ember VFX");
        assert_eq!(fire_audio_count, 1, "5 simultaneous burning bandits must emit only 1 Fire audio cue");

        // Independent element (Shock) at the exact same timestamp t = 0.33 s still plays its own cue!
        let shock_out = throttler
            .evaluate_tick(99, DamageElement::Shock, [50.0, 50.0, 80.0], 10.0, true, 0.33, true)
            .expect("shock tick");
        assert_eq!(shock_out.kind, ElementalDotFxKind::Shock);
        assert!(shock_out.emit_vfx);
        assert!(shock_out.emit_audio);

        // Next Fire tick at t = 0.66 s (delta = 0.33 s < 0.35 s) still suppresses Fire audio,
        // while allowing per-target VFX (0.33 s >= 0.25 s).
        let second_fire = throttler
            .evaluate_tick(1, DamageElement::Fire, [100.0, 0.0, 80.0], 12.0, true, 0.66, true)
            .expect("second fire tick");
        assert!(second_fire.emit_vfx);
        assert!(!second_fire.emit_audio, "Fire audio must remain on cooldown at +0.33 s");

        // At t = 0.70 s (delta = 0.37 s >= 0.35 s), Fire audio is allowed once again.
        let third_fire = throttler
            .evaluate_tick(2, DamageElement::Fire, [200.0, 0.0, 80.0], 12.0, true, 0.70, true)
            .expect("third fire tick");
        assert!(third_fire.emit_audio, "Fire audio must fire again after >= 0.35 s cooldown");

        // Dead enemy returns None immediately and clears tracked state.
        assert!(
            throttler
                .evaluate_tick(1, DamageElement::Fire, [100.0, 0.0, 80.0], 12.0, false, 1.20, true)
                .is_none()
        );

        // Non-finite position/damage/time and non-elemental Normal/Explosive return None safely.
        assert!(
            throttler
                .evaluate_tick(2, DamageElement::Fire, [f32::NAN, 0.0, 80.0], 12.0, true, 1.50, true)
                .is_none()
        );
        assert!(
            throttler
                .evaluate_tick(2, DamageElement::Fire, [200.0, 0.0, 80.0], f32::NAN, true, 1.50, true)
                .is_none()
        );
        assert!(
            throttler
                .evaluate_tick(2, DamageElement::Fire, [200.0, 0.0, 80.0], 12.0, true, -0.1, true)
                .is_none()
        );
        assert!(
            throttler
                .evaluate_tick(2, DamageElement::Normal, [200.0, 0.0, 80.0], 12.0, true, 1.50, true)
                .is_none()
        );
    }
}
