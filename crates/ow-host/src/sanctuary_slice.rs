//! Owner: lane SL1-SANCTUARY-MISSION-LOOP (`lane/sl1-sanctuary-fire-mission-interactive`),
//! lane WA1-COMBAT-AI-AND-ELEMENTAL-DOTS (`lane/wa1-combat-elemental-dots-crit-and-ai`),
//! lane WD5-OUTDOOR-ENCOUNTERS-AND-6CLASS-ACTION-SKILLS (`lane/wd5-outdoor-encounters-and-6class-action-skills`),
//! lane WG2 (`lane/wg2-live-play-14link-phase4-gate`, interactive `--play` 14-link vertical-slice gate evaluator),
//! lane PHASE-B3-MULTI-MISSION (`lane/phase-b3-data-driven-multi-mission`, data-driven
//! `CampaignMissionRunner` with NPC `!`/`?` markers, objective waypoints, and turn-in payouts),
//! and lane W1-SANCTUARY-SLICE-FT (`lane/w1-sanctuary-slice-and-fast-travel`, multi-elemental
//! Rock, Paper, Genocide firing-range trials, range target respawn/ray-hit registration, and live
//! slice-link telemetry).
//! Self-contained interactive Sanctuary Fire Mission lifecycle, firing-range & outdoor multi-map
//! enemy encounter spawner (`MapEncounterPack`), and 6-Vault-Hunter action skill runtime
//! (`ActionSkillRuntime`) for `ow-host --play` (extended with elemental damage/DoTs, shields,
//! critical headshots/stagger, bounded patrol/strafe/chase locomotion, floating damage events,
//! and overhead enemy health-bar snapshots).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room host controller built from:
//! - `ow_assets::mission_log::ExtractedMissionDef` (runtime extraction of mission text, rewards,
//!   and objectives from the player's own installed Borderlands 2 packages; zero game prose is
//!   hardcoded in this module, `AGENTS.md` rule 1)
//! - `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`)
//! - `crate::inventory_movie::status_tabs::{MissionLogTabView, MissionEntryView, MissionObjectiveView, MapLandmarkView}`
//! - `crate::hud_movie::{MissionTrackerState, MissionTrackerLine}`
//! - `crate::anim::pawns::{EnemyAnimClipKind, WorldPawnSnapshot, PawnRole, PawnPoseState}`
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Every host stand-in rule in this module is **UNVERIFIED** in the running game:
//!   - Default fallback giver/range coordinates and firing-range sphere radius (`260 uu`).
//!   - Giver aim cone cosine threshold (`GIVER_AIM_CONE_COS = 0.88`, ~28.4 deg half-angle).
//!   - Neutral own-words fallback labels used only when no `ExtractedMissionDef` is supplied.
//!   - `require_fire` defaulting to `false` (softlock-safe fallback with fire-bonus tracking).
//!   - Reward loot-drop offset (`60 uu` toward Maya from the mission giver).
//!   - Range target dummy and hostile skirmisher HP, shield capacity/recharge delay/rate, attack
//!     interval, damage, range, and strict combatant cap (`MAX_SANCTUARY_RANGE_COMBATANTS = 16`).
//!   - Elemental effectiveness multipliers (Fire 1.5x Flesh / 0.75x Shield / 0.75x Armor; Shock
//!     2.0x Shield; Corrosive 1.5x Armor / 0.75x Shield; Explosive 0.8x Shield; Slag 2.0x amp on
//!     non-Slag hits), DoT tick cadence (`0.333 s`), durations, and RGB UI colors.
//!   - Critical headshot zone (top 25% of pawn capsule height above `location[2]`), 2.0x critical
//!     multiplier, and `0.22 s` headshot stagger hit-react pausing enemy windup/locomotion.
//!   - Bounded enemy patrol/strafe/chase locomotion speed, tether radius, and floating damage
//!     event lifetime (`1.1 s`) / cap (`64`).
//!   - Outdoor multi-map enemy encounter packs (`MapEncounterPack` for `Ice_P`, `Glacial_P`,
//!     `SouthernShelf_P`, generic Pandora fallback, and `Sanctuary_P`), spawn distances, and
//!     `1.13^(level - 1)` level scaling.
//!   - 6-Vault-Hunter `ActionSkillRuntime` durations, cooldowns, Sabre Turret range/cadence/reclaim
//!     refund (`remaining / duration * 0.70`), Gunzerking buff multipliers/regen/heal, Decepti0n
//!     damage ramp (`1.0..3.0x` gun / `1.0..6.5x` melee) and stealth break, Deathtrap orbit/chase
//!     and Shock attack cadence, Buzz Axe Rampage melee/speed buffs, kill-heal, and damage-driven
//!     cooldown reduction, and Phaselock active/cooldown HUD fractions.
//!   - `WorldPawnSnapshot` class/archetype mapping (`WillowGame.WillowAIPawn`, `PawnRole::Enemy`).
//!   - `CampaignMissionRunner` opening-campaign fallback titles, summaries, dialog toasts, waypoint
//!     coordinates, NPC giver/turn-in coordinates, reward XP/money/eridium/weapon-query stand-ins,
//!     and sequential objective tags (`UNVERIFIED` in the running game; real `MissionDefinition`
//!     titles/summaries/rewards are hydrated at runtime from the player's installed `.upk`/`.int`
//!     data via `CampaignMissionRunner::hydrate_from_cooked`).
//!   - Multi-elemental Rock, Paper, Genocide firing-range trial states (`RockPaperGenocideState`:
//!     Fire, Shock, Corrosive, Slag), discovered Marcus/TargetDummy anchors (`SanctuaryMissionAnchors`),
//!     strictly non-hostile target dummies (`can_attack = false`), borrowed elemental pistol descriptors
//!     (`BorrowedMissionWeaponSpec`, `BorrowedWeaponAction`), `1/4`..`4/4` checklist & waypoint switching
//!     (`RockPaperGenocideWaypoint`), default dummy HP/shield capacities, respawn timer
//!     (`DEFAULT_RANGE_DUMMY_RESPAWN_SEC = 8.0 s`), invulnerable range-test mode, ray-vs-capsule
//!     hit registration, fallback XP/credit rewards, save persistence records, and live slice-link
//!     telemetry snapshots (`PlaySliceTelemetrySnapshot`, `PlaySliceMilestoneEvent`; all `UNVERIFIED`
//!     host stand-ins; extended in lane WD-8).
//!   - **Wave 5B (lane P5-18) Sanctuary Hub Parity & Firing-Range Calibration:**
//!     - **CONFIRMED LIVE** via `bl-sdk`:
//!       - `MARCUS_LIVE_WALK_SPEED_UU_PER_SEC = 150.0` (`SLICE_WORLD_PLACEMENT.md` 1b, 2026-11-12
//!         session 1, two runs on Level 8 Maya).
//!       - `LIVE_PLAYER_INTERACT_DISTANCE_UU = 512.0` (`WAVE_DE_REALGAME_PARITY.md` §3, 2026-12-13
//!         `bl-sdk` session on `Sanctuary_P`).
//!       - Sanctuary live interactive counts (`162` `WillowInteractiveObject`s, `1` Golden Chest,
//!         `2` Slot Machines, `1` Quick Change, `1` Bank, `1` Bounty Board, `1` Moxxi Tip Jar;
//!         `WAVE_DE_REALGAME_PARITY.md` §3).
//!     - **Cooked-read from installed `Startup.upk` / `Sanctuary_P.upk` / `Sanctuary_Dynamic.upk`
//!       (still `UNVERIFIED` in the running game per `AGENTS.md` rule 7):**
//!       - All four `GD_Z1_RockPaperGenocideData.MW_RockPaper_{Fire,Shock,Corrosive,Slag}` mission
//!         weapon balance paths and `Pawn_TargetDummy` / `Pawn_TargetDummy_Shield` / `Pawn_TargetDummyBot`
//!         archetypes with `Behavior_CompareObject` elemental damage type checks.
//!       - `WillowWaypoint_9` firing-range cylinder (`357.81` radius, `145.31` half-height;
//!         `SLICE_WORLD_PLACEMENT.md` 1a).
//!       - Named Sanctuary hub NPC `AIClassDefinition` display names & `GroundSpeed` values
//!         (`Roland`, `Lilith`, `Scooter`, `Marcus Kincaid`, `Moxxi`, `Dr. Zed`, `Dr. Patricia Tannis`,
//!         `Claptrap`, `Sir Hammerlock`) and `InteractiveObj_CrazyEarl_BlackMarket`.
//!       - Hub station usability costs & milestone thresholds: `MO_Ep5_MoxxiTipJar` (`$100` primary /
//!         `$1000` secondary, `$10,000` and `$12,000` tip milestones), `InteractiveObj_TreasureChest_Golden`
//!         (`1` Golden Key, `CURRENCY_Reserved_A`), `gd_slotmachine.SlotMachine` (`$463` base cost),
//!         `SanctuaryGate` (`Closed`/`Open`/`Hidden`), and `MO_Ep3_PowerSupply` (`Invisible`/`Ghost`/
//!         `Installed`/`Ep8_ReplacePowerCore`/`Ep8_Installed`).
//!     - **Host stand-ins (`UNVERIFIED`):** `SanctuaryHubDirector` greeting/routing prose,
//!       deterministic slot-machine reel table, automatic low-ammo top-up threshold, and
//!       `elemental_immunity_mode` damage zeroing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use ow_assets::mission_log::{
    ExtractedMissionDef, extract_mission_definition, extract_mission_definition_from_package,
};
use ow_core::PackageName;
use ow_core::fmt::fmt_f;
use ow_core::num::{
    atan2_f64, cos_f64, pow_f64, round_half_even, sin_f64, sqrt_f64, trunc_i64_wrap_i32,
};
use ow_core::units::Rotator;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_package::store::PackageStore;
use ow_save::model::{HOST_SESSION_VERSION, PlayerSaveGame, SaveMissionRecord, SaveMissionStatus};

use crate::anim::arms::ArmsAction;
use crate::anim::pawns::{EnemyAnimClipKind, PawnPoseState, PawnRole, WorldPawnSnapshot};
use crate::audio::cues::PlayAudioCue;
use crate::down::{DownPhase, RespawnStage};
use crate::frame::{HALF_TURN, normalize_axis, rotator_axes};
use crate::hud_movie::{MissionTrackerLine, MissionTrackerState};
use crate::inventory_movie::status_tabs::{
    MapLandmarkView, MissionEntryView, MissionLogTabView, MissionObjectiveView,
};
use crate::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
use crate::play::PlayWorld;
use crate::sim::{Snapshot, WorldAudioCue};
use crate::weapon::WeaponStats;
use crate::weapon_firing_data::{DamageElement as FiringDamageElement, StatusEffectSpec};
use crate::world::PawnActor;

/// Map landmark view consumed by `MapTabView::landmarks` and `Bl2MapDriver` (supports `"eligible"`,
/// `"objective"`, and `"turnin"` frame kinds).
pub type MapLandmark = MapLandmarkView;

/// Object path of Sanctuary's Fire Mission in `Startup.upk` (`GD_Z1_RockPaperGenocide`).
pub const SANCTUARY_FIRE_MISSION_PATH: &str = "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire";

/// Object path of Sanctuary's Shock Mission in `Startup.upk` (`GD_Z1_RockPaperGenocide`).
pub const SANCTUARY_SHOCK_MISSION_PATH: &str = "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Shock";

/// Object path of Sanctuary's Corrosive Mission in `Startup.upk` (`GD_Z1_RockPaperGenocide`).
pub const SANCTUARY_CORROSIVE_MISSION_PATH: &str =
    "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Corrosive";

/// Object path of Sanctuary's Slag Mission in `Startup.upk` (`GD_Z1_RockPaperGenocide`).
pub const SANCTUARY_SLAG_MISSION_PATH: &str = "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Slag";

/// Alternate stock `Startup.upk` object path for the Slag trial (`BEHAVIOR_DATA_DECODE.md`;
/// accepted alongside [`SANCTUARY_SLAG_MISSION_PATH`] during save restore).
pub const SANCTUARY_SLAG_MISSION_AMP_ALIAS: &str =
    "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Amp";

/// Confirmed `MissionWeaponBalanceDefinition` object path for Marcus's lent Fire training pistol
/// (`SANCTUARY_RPG_MISSION.md`, `Startup.upk`; object name only, `AGENTS.md` rule 1).
pub const SANCTUARY_FIRE_MISSION_WEAPON_PATH: &str =
    "GD_Z1_RockPaperGenocideData.MW_RockPaper_Fire";

/// Cooked `MissionWeaponBalanceDefinition` object path for Marcus's lent Shock training pistol
/// (read from `Startup.upk` `GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Shock.MissionWeapon`;
/// `UNVERIFIED` in live game, object name only, `AGENTS.md` rules 1 & 7).
pub const SANCTUARY_SHOCK_MISSION_WEAPON_PATH: &str =
    "GD_Z1_RockPaperGenocideData.MW_RockPaper_Shock";

/// Cooked `MissionWeaponBalanceDefinition` object path for Marcus's lent Corrosive training pistol
/// (read from `Startup.upk` `GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Corrosive.MissionWeapon`;
/// `UNVERIFIED` in live game, object name only, `AGENTS.md` rules 1 & 7).
pub const SANCTUARY_CORROSIVE_MISSION_WEAPON_PATH: &str =
    "GD_Z1_RockPaperGenocideData.MW_RockPaper_Corrosive";

/// Cooked `MissionWeaponBalanceDefinition` object path for Marcus's lent Slag training pistol
/// (read from `Startup.upk` `GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Amp.MissionWeapon`;
/// `UNVERIFIED` in live game, object name only, `AGENTS.md` rules 1 & 7).
pub const SANCTUARY_SLAG_MISSION_WEAPON_PATH: &str =
    "GD_Z1_RockPaperGenocideData.MW_RockPaper_Slag";

/// Cooked firing-range trigger cylinder radius (`Sanctuary_Dynamic.upk` `WillowWaypoint_9`,
/// `CylinderComponent_3166`, `SLICE_WORLD_PLACEMENT.md` 1a; `UNVERIFIED` in live game).
pub const COOKED_RANGE_TRIGGER_RADIUS_UU: f64 = 357.81;

/// Cooked firing-range trigger cylinder half-height (`Sanctuary_Dynamic.upk` `WillowWaypoint_9`,
/// `CylinderComponent_3166`, `SLICE_WORLD_PLACEMENT.md` 1a; `UNVERIFIED` in live game).
pub const COOKED_RANGE_TRIGGER_HALF_HEIGHT_UU: f64 = 145.31;

/// Live-observed Sanctuary walk plateau for Marcus (`SLICE_WORLD_PLACEMENT.md` 1b, **CONFIRMED LIVE**
/// 2026-11-12 `bl-sdk` session 1, two runs on Level 8 Maya; `CharClass_Marcus.GroundSpeed = 294`).
pub const MARCUS_LIVE_WALK_SPEED_UU_PER_SEC: f64 = 150.0;

/// Live-observed `WillowPlayerController.InteractDistance` on `Sanctuary_P`
/// (`WAVE_DE_REALGAME_PARITY.md` §3, **CONFIRMED LIVE** 2026-12-13 `bl-sdk` session).
pub const LIVE_PLAYER_INTERACT_DISTANCE_UU: f64 = 512.0;

/// Cooked primary tip cost on Moxxi's Sanctuary tip jar (`Sanctuary_Dynamic.upk`
/// `MO_Ep5_MoxxiTipJar.Behavior_SetUsabilityCost_20`, `CostAmount = 100`; `UNVERIFIED` in live game).
pub const MOXXI_TIP_PRIMARY_AMOUNT: u32 = 100;

/// Cooked secondary tip cost on Moxxi's Sanctuary tip jar (`Sanctuary_Dynamic.upk`
/// `MO_Ep5_MoxxiTipJar.Behavior_SetUsabilityCost_21`, `UT_Secondary`, `CostAmount = 1000`;
/// `UNVERIFIED` in live game).
pub const MOXXI_TIP_SECONDARY_AMOUNT: u32 = 1000;

/// Cooked first cumulative tip milestone checked on `STAT_PLAYER_AMOUNT_TIPPED_MOXXI`
/// (`Sanctuary_Dynamic.upk` `MO_Ep5_MoxxiTipJar.Behavior_CompareInt_40`, `B = 10000`;
/// `UNVERIFIED` in live game).
pub const MOXXI_TIP_MILESTONE_PRIMARY: u32 = 10_000;

/// Cooked second cumulative tip milestone checked on `STAT_PLAYER_AMOUNT_TIPPED_MOXXI`
/// (`Sanctuary_Dynamic.upk` `MO_Ep5_MoxxiTipJar.Behavior_CompareInt_41`, `B = 12000`;
/// `UNVERIFIED` in live game).
pub const MOXXI_TIP_MILESTONE_SECONDARY: u32 = 12_000;

/// Cooked Golden Chest usability key cost (`Sanctuary_P.upk`
/// `InteractiveObj_TreasureChest_Golden.Behavior_SetUsabilityCost_10`,
/// `CostCurrencyType = CURRENCY_Reserved_A`, `CostAmount = 1`; `UNVERIFIED` in live game).
pub const GOLDEN_CHEST_KEY_COST: u32 = 1;

/// Cooked base spin cost on Sanctuary's Slot Machines (`Sanctuary_Dynamic.upk`
/// `gd_slotmachine.SlotMachine.Behavior_SetUsabilityCost_0`, `CostAmount = 463`;
/// `UNVERIFIED` in live game).
pub const SLOT_MACHINE_BASE_COST: u32 = 463;

/// Stable host item ID for Marcus's borrowed Stage 1 Fire training pistol (`UNVERIFIED`).
pub const BORROWED_WEAPON_FIRE_ID: &str = "SanctuarySlice.BorrowedWeapon_FirePistol";

/// Stable host item ID for Marcus's borrowed Stage 2 Shock training pistol (`UNVERIFIED`).
pub const BORROWED_WEAPON_SHOCK_ID: &str = "SanctuarySlice.BorrowedWeapon_ShockPistol";

/// Stable host item ID for Marcus's borrowed Stage 3 Corrosive training pistol (`UNVERIFIED`).
pub const BORROWED_WEAPON_CORROSIVE_ID: &str = "SanctuarySlice.BorrowedWeapon_CorrosivePistol";

/// Stable host item ID for Marcus's borrowed Stage 4 Slag training pistol (`UNVERIFIED`).
pub const BORROWED_WEAPON_SLAG_ID: &str = "SanctuarySlice.BorrowedWeapon_SlagPistol";

/// Default mission giver name used in aim prompts and map markers (NPC name only; `AGENTS.md` rule 1).
pub const DEFAULT_GIVER_NAME: &str = "Marcus";

/// Neutral own-words fallback title used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_MISSION_TITLE: &str = "Training Mission";

/// Neutral own-words fallback summary used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_MISSION_SUMMARY: &str =
    "Complete the weapon dealer's firing-range training exercise.";

/// Neutral own-words fallback description used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_MISSION_DESCRIPTION: &str =
    "Speak with the weapon dealer, enter the firing range, defeat the range target, and report back.";

/// Neutral own-words fallback turn-in description used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_TURN_IN_DESCRIPTION: &str =
    "Return to the weapon dealer to turn in the training mission.";

/// Neutral own-words fallback objective 1 label (`UNVERIFIED`).
pub const FALLBACK_GO_TO_RANGE_LABEL: &str = "Enter Firing Range";

/// Neutral own-words fallback objective 2 label (`UNVERIFIED`).
pub const FALLBACK_KILL_TARGET_LABEL: &str = "Defeat Range Target";

/// Interaction range against the mission giver in Unreal units (`ow_mission::interactive::PLAYER_INTERACTION_DISTANCE`).
pub const GIVER_INTERACTION_DISTANCE_UU: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Narrow aim-cone cosine threshold (~28.4 deg half-angle) toward the mission giver (`UNVERIFIED` host stand-in).
pub const GIVER_AIM_CONE_COS: f64 = 0.88;

/// Default firing-range trigger sphere radius in Unreal units (`UNVERIFIED` host stand-in).
pub const DEFAULT_RANGE_RADIUS_UU: f64 = 260.0;

/// Default reward loot-drop offset in front of the mission giver in Unreal units (`UNVERIFIED` host stand-in).
pub const REWARD_DROP_FORWARD_OFFSET_UU: f64 = 60.0;

/// Default fallback mission giver position (`[0, 0, 0]`; real `Sanctuary_P` coordinates are supplied
/// by `main.rs` via [`SanctuaryFireMissionState::set_giver_location`]; `UNVERIFIED`).
pub const DEFAULT_GIVER_LOCATION: [f64; 3] = [0.0, 0.0, 0.0];

/// Default fallback firing-range zone center (`UNVERIFIED`; supplied at runtime via
/// [`SanctuaryFireMissionState::set_range_zone`]).
pub const DEFAULT_RANGE_CENTER: [f64; 3] = [600.0, 0.0, 0.0];

/// Strict upper bound on simultaneous Sanctuary firing-range combatants (`UNVERIFIED` host guard).
pub const MAX_SANCTUARY_RANGE_COMBATANTS: usize = 16;

/// Default actor path for the Sanctuary firing-range target dummy (`UNVERIFIED` host stand-in).
pub const RANGE_TARGET_DUMMY_ID: &str = "SanctuarySlice.RangeTargetDummy";

/// Default display name for the Sanctuary firing-range target dummy (`UNVERIFIED` host stand-in).
pub const RANGE_TARGET_DUMMY_NAME: &str = "Range Target Dummy";

/// Default actor path for the optional hostile firing-range skirmisher (`UNVERIFIED` host stand-in).
pub const RANGE_SKIRMISHER_ID: &str = "SanctuarySlice.RangeSkirmisher";

/// Default display name for the optional hostile firing-range skirmisher (`UNVERIFIED` host stand-in).
pub const RANGE_SKIRMISHER_NAME: &str = "Range Skirmisher";

/// Default HP for [`RANGE_TARGET_DUMMY_ID`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_RANGE_DUMMY_HP: f64 = 120.0;

/// Default shield capacity for the Shock trial range target dummy (`UNVERIFIED` host stand-in).
pub const DEFAULT_SHOCK_DUMMY_SHIELD: f64 = 100.0;

/// Default HP for the Corrosive armored range target dummy (`UNVERIFIED` host stand-in).
pub const DEFAULT_ARMORED_DUMMY_HP: f64 = 140.0;

/// Default HP for the Slag trial range target dummy (`UNVERIFIED` host stand-in).
pub const DEFAULT_SLAG_DUMMY_HP: f64 = 160.0;

/// Default respawn delay in seconds for firing-range target dummies (`COMBAT_RANGE.md`: `8 s`,
/// `UNVERIFIED` host choice).
pub const DEFAULT_RANGE_DUMMY_RESPAWN_SEC: f32 = 8.0;

/// Upper bound on combatant respawn delay in seconds (`UNVERIFIED` host guard).
pub const MAX_RANGE_DUMMY_RESPAWN_SEC: f32 = 300.0;

/// Actor path for the Fire trial firing-range dummy (`UNVERIFIED` host stand-in).
pub const RANGE_DUMMY_FIRE_ID: &str = "SanctuarySlice.RangeDummy_Fire";

/// Actor path for the Shock trial firing-range dummy (`UNVERIFIED` host stand-in).
pub const RANGE_DUMMY_SHOCK_ID: &str = "SanctuarySlice.RangeDummy_Shock";

/// Actor path for the Corrosive trial firing-range dummy (`UNVERIFIED` host stand-in).
pub const RANGE_DUMMY_CORROSIVE_ID: &str = "SanctuarySlice.RangeDummy_Corrosive";

/// Actor path for the Slag trial firing-range dummy (`UNVERIFIED` host stand-in).
pub const RANGE_DUMMY_SLAG_ID: &str = "SanctuarySlice.RangeDummy_Slag";

/// Default HP for [`RANGE_SKIRMISHER_ID`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_RANGE_SKIRMISHER_HP: f64 = 150.0;

/// Default hostile skirmisher attack cadence in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC: f32 = 1.6;

/// Default hostile skirmisher damage per shot (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKIRMISHER_ATTACK_DAMAGE: f32 = 18.0;

/// Default hostile skirmisher engagement range in Unreal units (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKIRMISHER_ATTACK_RANGE_UU: f64 = 1400.0;

/// Maximum per-step delta clamped inside [`SanctuaryRangeCombatState::step`] (`UNVERIFIED` host guard).
const MAX_COMBAT_STEP_DT_SEC: f32 = 0.25;

/// Periodic elemental DoT tick interval in seconds (`UNVERIFIED` host stand-in).
pub const DOT_TICK_INTERVAL_SEC: f32 = 0.333;

/// Maximum permitted elemental DoT / Slag duration in seconds (`UNVERIFIED` host guard).
pub const MAX_DOT_DURATION_SEC: f32 = 12.0;

/// Maximum permitted elemental DoT DPS (`UNVERIFIED` host guard against non-finite / runaway inputs).
const MAX_DOT_DPS: f64 = 1.0e6;

/// Default Burn DoT duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_BURN_DURATION_SEC: f32 = 5.0;

/// Default Electrocute DoT duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_ELECTROCUTE_DURATION_SEC: f32 = 2.5;

/// Default Corrode DoT duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_CORRODE_DURATION_SEC: f32 = 8.0;

/// Default Slag debuff duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_SLAG_DURATION_SEC: f32 = 8.0;

/// Damage multiplier applied to non-Slag hits against slagged targets (`UNVERIFIED` host stand-in).
pub const SLAG_DAMAGE_MULTIPLIER: f64 = 2.0;

/// Damage multiplier applied on critical / headshot hits (`UNVERIFIED` host stand-in).
pub const CRITICAL_HIT_MULTIPLIER: f64 = 2.0;

/// Duration of the hit-react stagger triggered by a critical headshot (`UNVERIFIED` host stand-in).
pub const DEFAULT_HEADSHOT_STAGGER_SEC: f32 = 0.22;

/// Default enemy shield recharge delay in seconds after taking damage (`UNVERIFIED` host stand-in).
pub const DEFAULT_SHIELD_RECHARGE_DELAY_SEC: f32 = 4.0;

/// Default enemy shield recharge rate in shield points per second (`UNVERIFIED` host stand-in).
pub const DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC: f64 = 20.0;

/// Default combatant capsule half-height in Unreal units matching `HostTargetRegistry` (`UNVERIFIED` host stand-in).
pub const DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU: f64 = 82.0;

/// Default combatant capsule radius in Unreal units matching `HostTargetRegistry` (`UNVERIFIED` host stand-in).
pub const DEFAULT_COMBATANT_CAPSULE_RADIUS_UU: f64 = 42.0;

/// Top fraction of total pawn capsule height treated as the headshot/critical band (`UNVERIFIED` host stand-in).
pub const HEADSHOT_TOP_FRACTION: f64 = 0.25;

/// Vertical Z offset above the top of the pawn capsule for overhead health bars (`UNVERIFIED` host stand-in).
pub const OVERHEAD_BAR_Z_OFFSET_UU: f64 = 24.0;

/// Default combatant level reported in [`EnemyHealthBarSnapshot`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_COMBATANT_LEVEL: u32 = 8;

/// Default finite tether radius around `spawn_location` for moving AI combatants (`UNVERIFIED` host stand-in).
pub const DEFAULT_AI_TETHER_RADIUS_UU: f64 = 180.0;

/// Default lateral strafe / chase speed in Unreal units per second (`UNVERIFIED` host stand-in).
pub const DEFAULT_AI_MOVE_SPEED_UU_PER_SEC: f64 = 110.0;

/// Angular frequency (rad/s) for [`EnemyAiBehavior::SkirmisherStrafe`] oscillation (`UNVERIFIED` host stand-in).
const STRAFE_OSCILLATION_RAD_PER_SEC: f64 = 2.2;

/// Angular frequency (rad/s) for [`EnemyAiBehavior::Patrol`] loop motion (`UNVERIFIED` host stand-in).
const PATROL_OSCILLATION_RAD_PER_SEC: f64 = 1.1;

/// Minimum standoff distance in XY for [`EnemyAiBehavior::RusherChase`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_RUSHER_STANDOFF_UU: f64 = 90.0;

/// Default horizontal aggro radius in Unreal units for dynamic combat AI (`UNVERIFIED` host stand-in;
/// `COMBAT_RANGE.md` records `768 uu` proximity notice and `4665.625 uu` den threat radius).
pub const DEFAULT_AI_AGGRO_RADIUS_UU: f64 = 1800.0;

/// Default close-melee start distance in Unreal units (`UNVERIFIED` host stand-in;
/// `NATIVE_AI_LEAP_THROW.md` 2.1 lists `0..320 uu` for regular Bullymongs, `0..384 uu` for adults/slingers).
pub const DEFAULT_MELEE_RANGE_UU: f64 = 320.0;

/// Default melee windup duration in seconds before the strike hit window opens (`UNVERIFIED` host stand-in;
/// `COMBAT_RANGE.md` notes damage `0.41 s` after swing start).
pub const DEFAULT_MELEE_WINDUP_SEC: f32 = 0.41;

/// Default melee strike active/follow-through window duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_MELEE_STRIKE_SEC: f32 = 0.35;

/// Default Bullymong run chase speed in Unreal units per second (`UNVERIFIED` host stand-in;
/// `COMBAT_RANGE.md` acceptance row 10: regular/psycho `400 uu/s` stand-in, adult/slinger `500 uu/s`, baby `300 uu/s`).
pub const DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC: f64 = 400.0;

/// Minimum horizontal distance in Unreal units for a Bullymong leap (`NATIVE_AI_LEAP_THROW.md` 2.1:
/// `1024..2048 uu` band for adult/regular; `UNVERIFIED` in game).
pub const BULLYMONG_LEAP_MIN_RANGE_UU: f64 = 1024.0;

/// Maximum horizontal distance in Unreal units for a Bullymong leap (`NATIVE_AI_LEAP_THROW.md` 2.1;
/// `UNVERIFIED` in game).
pub const BULLYMONG_LEAP_MAX_RANGE_UU: f64 = 2048.0;

/// Default total leap duration (launch + flight) in seconds (`UNVERIFIED` host stand-in;
/// `NATIVE_AI_LEAP_THROW.md` 3.1: `0.833 s` launch + ~`0.8 s` flight).
pub const DEFAULT_LEAP_DURATION_SEC: f32 = 1.65;

/// Default cooldown in seconds between Bullymong leaps (`UNVERIFIED` host stand-in; stock AI data has
/// no `TimedReset` cooldown and spaces leaps via weighted draw + `AIResource_Leap`).
pub const DEFAULT_LEAP_COOLDOWN_SEC: f32 = 6.0;

/// Minimum horizontal distance in Unreal units for a Bullymong rock throw (`NATIVE_AI_LEAP_THROW.md` 2.1:
/// adult `512..3072 uu`; `UNVERIFIED` in game).
pub const BULLYMONG_THROW_MIN_RANGE_UU: f64 = 512.0;

/// Maximum horizontal distance in Unreal units for a Bullymong rock throw (`NATIVE_AI_LEAP_THROW.md` 2.1;
/// `UNVERIFIED` in game).
pub const BULLYMONG_THROW_MAX_RANGE_UU: f64 = 3072.0;

/// Clip time in seconds when a thrown rock releases (`NATIVE_AI_LEAP_THROW.md` 4.1: `1.064 s` on
/// `Attack_ThrowRock_var1` at 1.25 play rate; `UNVERIFIED` in game).
pub const DEFAULT_THROW_ROCK_RELEASE_SEC: f32 = 1.064;

/// Total duration in seconds of a rock-throw attack (`NATIVE_AI_LEAP_THROW.md` 4.1: `1.733 s` clip end;
/// `UNVERIFIED` in game).
pub const DEFAULT_THROW_ROCK_DURATION_SEC: f32 = 1.733;

/// Default cooldown in seconds between Bullymong rock throws (`UNVERIFIED` host stand-in; stock AI data
/// spaces throws via weighted draw + `AIResource_Throw`).
pub const DEFAULT_THROW_ROCK_COOLDOWN_SEC: f32 = 5.0;

/// Default death animation duration in seconds before transitioning from [`EnemyBehaviorPhase::Dying`]
/// to [`EnemyBehaviorPhase::Dead`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_DEATH_ANIM_DURATION_SEC: f32 = 1.4;

/// Maximum per-level scaling exponent used by [`SanctuaryRangeCombatState::spawn_map_encounters`] (`UNVERIFIED`).
const MAX_ENCOUNTER_SCALE_LEVEL: u8 = 80;

/// Exponential per-level stat scaling factor used by outdoor map encounters (`UNVERIFIED` host stand-in).
const ENCOUNTER_LEVEL_SCALE_BASE: f64 = 1.13;

/// Maximum step delta accepted by [`ActionSkillRuntime::step`] in one call (`UNVERIFIED` host guard).
const MAX_ACTION_SKILL_STEP_DT_SEC: f32 = 10.0;

/// Sabre Turret deploy distance ahead of the player in Unreal units (`UNVERIFIED` host stand-in).
pub const SABRE_TURRET_DEPLOY_DISTANCE_UU: f32 = 220.0;
/// Sabre Turret active duration in seconds (`UNVERIFIED` host stand-in).
pub const SABRE_TURRET_DURATION_SEC: f32 = 20.0;
/// Sabre Turret base cooldown in seconds (`UNVERIFIED` host stand-in).
pub const SABRE_TURRET_COOLDOWN_SEC: f32 = 42.0;
/// Sabre Turret auto-fire engagement range in Unreal units (`UNVERIFIED` host stand-in).
pub const SABRE_TURRET_RANGE_UU: f64 = 1600.0;
/// Sabre Turret burst fire cadence in seconds (`UNVERIFIED` host stand-in).
pub const SABRE_TURRET_FIRE_INTERVAL_SEC: f32 = 0.35;
/// Sabre Turret default kinetic damage per burst (`UNVERIFIED` host stand-in).
pub const SABRE_TURRET_BURST_DAMAGE: f64 = 24.0;
/// Sabre Turret early-reclaim maximum cooldown refund fraction (`remaining / duration * 0.70`, `UNVERIFIED`).
pub const SABRE_TURRET_RECLAIM_REFUND_MAX: f32 = 0.70;

/// Gunzerking active duration in seconds (`UNVERIFIED` host stand-in).
pub const GUNZERKING_DURATION_SEC: f32 = 20.0;
/// Gunzerking base cooldown in seconds (`UNVERIFIED` host stand-in).
pub const GUNZERKING_COOLDOWN_SEC: f32 = 42.0;
/// Gunzerking fire rate multiplier (`+45%`, `UNVERIFIED` host stand-in).
pub const GUNZERKING_FIRE_RATE_MULT: f32 = 1.45;
/// Gunzerking gun damage multiplier (`+25%`, `UNVERIFIED` host stand-in).
pub const GUNZERKING_DAMAGE_MULT: f32 = 1.25;
/// Gunzerking ammo regeneration rate in rounds per second (`UNVERIFIED` host stand-in).
pub const GUNZERKING_AMMO_REGEN_PER_SEC: f32 = 1.5;
/// Gunzerking health regeneration rate in max-health fraction per second (`3.5%/s`, `UNVERIFIED`).
pub const GUNZERKING_HEALTH_REGEN_FRAC_PER_SEC: f32 = 0.035;
/// Gunzerking instant heal fraction on activation (`+50%`, `UNVERIFIED` host stand-in).
pub const GUNZERKING_INSTANT_HEAL_FRACTION: f32 = 0.50;

/// Decepti0n active duration in seconds (`UNVERIFIED` host stand-in).
pub const DECEPTION_DURATION_SEC: f32 = 5.0;
/// Decepti0n base cooldown in seconds (`UNVERIFIED` host stand-in).
pub const DECEPTION_COOLDOWN_SEC: f32 = 15.0;
/// Decepti0n maximum ramped gun damage multiplier at end of cloak (`1.0 -> 3.0x`, `UNVERIFIED`).
pub const DECEPTION_MAX_GUN_DAMAGE_MULT: f32 = 3.0;
/// Decepti0n maximum ramped melee damage multiplier at end of cloak (`1.0 -> 6.5x`, `UNVERIFIED`).
pub const DECEPTION_MAX_MELEE_DAMAGE_MULT: f32 = 6.5;

/// Deathtrap deploy distance ahead of the player in Unreal units (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_DEPLOY_DISTANCE_UU: f32 = 180.0;
/// Deathtrap active duration in seconds (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_DURATION_SEC: f32 = 40.0;
/// Deathtrap base cooldown in seconds (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_COOLDOWN_SEC: f32 = 60.0;
/// Deathtrap Shock attack cadence in seconds (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_ATTACK_INTERVAL_SEC: f32 = 0.9;
/// Deathtrap default Shock damage per strike (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_SHOCK_DAMAGE: f64 = 55.0;
/// Deathtrap Shock DoT DPS applied on strike (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_SHOCK_DOT_DPS: f64 = 18.0;
/// Deathtrap target engagement radius in Unreal units (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_ENGAGE_RANGE_UU: f64 = 2200.0;
/// Deathtrap strike reach in Unreal units (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_STRIKE_RANGE_UU: f64 = 1400.0;
/// Deathtrap chase/orbit travel speed in Unreal units per second (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_MOVE_SPEED_UU_PER_SEC: f64 = 420.0;
/// Deathtrap orbit radius around active target or player (`UNVERIFIED` host stand-in).
pub const DEATHTRAP_ORBIT_RADIUS_UU: f64 = 120.0;
/// Deathtrap orbit angular speed in radians per second (`UNVERIFIED` host stand-in).
const DEATHTRAP_ORBIT_RAD_PER_SEC: f64 = 1.8;

/// Buzz Axe Rampage active duration in seconds (`UNVERIFIED` host stand-in).
pub const BUZZ_AXE_RAMPAGE_DURATION_SEC: f32 = 15.0;
/// Buzz Axe Rampage base cooldown in seconds (`UNVERIFIED` host stand-in).
pub const BUZZ_AXE_RAMPAGE_COOLDOWN_SEC: f32 = 120.0;
/// Buzz Axe Rampage melee damage multiplier (`+250%` = `3.5x`, `UNVERIFIED` host stand-in).
pub const BUZZ_AXE_RAMPAGE_MELEE_MULT: f32 = 3.5;
/// Buzz Axe Rampage movement speed multiplier (`+33%` = `1.33x`, `UNVERIFIED` host stand-in).
pub const BUZZ_AXE_RAMPAGE_MOVE_SPEED_MULT: f32 = 1.33;
/// Buzz Axe Rampage cooldown reduction in seconds per point of damage taken (`UNVERIFIED`).
pub const BUZZ_AXE_DAMAGE_COOLDOWN_SEC_PER_HP: f32 = 0.15;
/// Maximum cooldown reduction credited from a single damage event (`UNVERIFIED` host guard).
const BUZZ_AXE_MAX_COOLDOWN_REDUCTION_PER_HIT_SEC: f32 = 20.0;

/// Phaselock active duration in seconds (`UNVERIFIED` host stand-in).
pub const PHASELOCK_DURATION_SEC: f32 = 5.0;
/// Phaselock base cooldown in seconds (`UNVERIFIED` host stand-in).
pub const PHASELOCK_COOLDOWN_SEC: f32 = 13.0;

/// Maximum live floating [`CombatDamageEvent`] entries retained by [`SanctuaryRangeCombatState`] (`UNVERIFIED` host guard).
pub const MAX_RECENT_DAMAGE_EVENTS: usize = 64;

/// Maximum lifetime in seconds for floating [`CombatDamageEvent`] entries (`UNVERIFIED` host stand-in).
pub const DAMAGE_EVENT_LIFETIME_SEC: f32 = 1.1;

/// Upward Z drift velocity (uu/s) applied to floating [`CombatDamageEvent`] positions (`UNVERIFIED` host stand-in).
pub const DAMAGE_EVENT_RISE_SPEED_UU_PER_SEC: f32 = 42.0;

/// Maximum queued [`RangeKillEvent`] entries retained from DoT / elemental kills (`UNVERIFIED` host guard).
const MAX_PENDING_KILL_EVENTS: usize = 64;

/// Fixed deterministic PRNG seed for status-effect proc rolls (`UNVERIFIED` host stand-in).
const DEFAULT_COMBAT_RNG_SEED: u64 = 0x5A17_C0B4_7D07_19E3;

// ------------------------------------------------------------------------------------------------ Geometry & float helpers

fn all_finite_v3(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn all_finite_v3_f32(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn sanitize_v3(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    if all_finite_v3(v) { v } else { fallback }
}

fn sanitize_positive_f64(v: f64, fallback: f64) -> f64 {
    if v.is_finite() && v > 0.0 { v } else { fallback }
}

fn sanitize_non_negative_f64(v: f64, fallback: f64) -> f64 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        fallback
    }
}

fn sanitize_positive_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { fallback }
}

fn sanitize_non_negative_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        fallback
    }
}

fn clamp_f64_to_non_negative_f32(v: f64) -> f32 {
    if !v.is_finite() || v <= 0.0 {
        return 0.0;
    }
    let clamped = v.min(f64::from(f32::MAX)) as f32;
    if clamped.is_finite() && clamped > 0.0 {
        clamped
    } else {
        0.0
    }
}

/// Deterministic xorshift64* PRNG step producing a uniform `f32` in `[0.0, 1.0)`.
fn next_unit_f32(state: &mut u64) -> f32 {
    let mut x = if *state == 0 {
        DEFAULT_COMBAT_RNG_SEED
    } else {
        *state
    };
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    let mixed = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    ((mixed >> 40) as u32) as f32 / ((1u32 << 24) as f32)
}

fn v3_to_f32(v: [f64; 3]) -> [f32; 3] {
    let f = [v[0] as f32, v[1] as f32, v[2] as f32];
    if f[0].is_finite() && f[1].is_finite() && f[2].is_finite() {
        f
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn distance_v3(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    if !all_finite_v3(a) || !all_finite_v3(b) {
        return None;
    }
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    let sq = dx * dx + dy * dy + dz * dz;
    if !sq.is_finite() {
        return None;
    }
    Some(sqrt_f64(sq))
}

fn yaw_rad_to_rotator(yaw_rad: f32) -> Rotator {
    if !yaw_rad.is_finite() {
        return Rotator::default();
    }
    let units = round_half_even(f64::from(yaw_rad) * (HALF_TURN / std::f64::consts::PI));
    let yaw = normalize_axis(trunc_i64_wrap_i32(units));
    Rotator::new(0, yaw, 0)
}

// ------------------------------------------------------------------------------------------------ Part 1: Mission Lifecycle

/// Discrete lifecycle stages for Sanctuary's interactive Fire Mission vertical slice (`UNVERIFIED`
/// host state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SanctuaryFireMissionStage {
    /// Available from the mission giver (`eligible` map marker, `"Accept Mission"` aim prompt).
    #[default]
    NotStarted,
    /// Accepted; player must enter the firing range zone (`objective` map marker).
    GoToRange,
    /// Player reached the range; defeat the range target (`objective` map marker).
    KillTargetWithFire,
    /// Range target defeated; return to the mission giver (`turnin` map marker, `"Turn In Mission"`).
    ReadyToTurnIn,
    /// Turned in and rewarded.
    Complete,
}

/// Outcome returned by [`SanctuaryFireMissionState::try_interact`] when the player interacts with
/// the mission giver within [`GIVER_INTERACTION_DISTANCE_UU`] and [`GIVER_AIM_CONE_COS`].
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryMissionInteraction {
    pub accepted: bool,
    pub completed: bool,
    pub reward_xp: u32,
    pub reward_credits: u32,
    pub reward_drop_pos: Option<[f64; 3]>,
    pub status_toast: String,
}

/// Interactive Sanctuary Fire Mission state controller (`UNVERIFIED` host stand-in).
///
/// Consumes an optional [`ExtractedMissionDef`] extracted at runtime from the player's installed
/// Borderlands 2 packages, falling back to neutral own-words host labels when absent so zero game
/// prose is hardcoded in tracked code (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryFireMissionState {
    definition: Option<ExtractedMissionDef>,
    stage: SanctuaryFireMissionStage,
    giver_name: String,
    giver_location: [f64; 3],
    range_center: [f64; 3],
    range_radius: f64,
    tracked: bool,
    /// When `false` (default), both incendiary and non-elemental kills advance `KillTargetWithFire`
    /// so the player is never softlocked without a fire weapon; fire kills still record
    /// [`Self::fire_bonus_achieved`]. When `true`, only `was_fire == true` kills advance the stage.
    require_fire: bool,
    fire_bonus_achieved: bool,
    player_level: u32,
    player_xp_percent: u8,
    turn_in_claimed: bool,
    claimed_xp: u32,
    claimed_credits: u32,
    revision: u64,
}

impl Default for SanctuaryFireMissionState {
    fn default() -> Self {
        Self::from_definition(None)
    }
}

impl SanctuaryFireMissionState {
    /// Constructs a new mission controller with explicit world coordinates for the mission giver
    /// and firing range zone.
    pub fn new(
        definition: Option<ExtractedMissionDef>,
        giver_location: [f64; 3],
        range_center: [f64; 3],
        range_radius: f64,
    ) -> Self {
        Self {
            definition,
            stage: SanctuaryFireMissionStage::NotStarted,
            giver_name: DEFAULT_GIVER_NAME.to_string(),
            giver_location: sanitize_v3(giver_location, DEFAULT_GIVER_LOCATION),
            range_center: sanitize_v3(range_center, DEFAULT_RANGE_CENTER),
            range_radius: sanitize_positive_f64(range_radius, DEFAULT_RANGE_RADIUS_UU),
            tracked: true,
            require_fire: false,
            fire_bonus_achieved: false,
            player_level: 8,
            player_xp_percent: 0,
            turn_in_claimed: false,
            claimed_xp: 0,
            claimed_credits: 0,
            revision: 1,
        }
    }

    /// Constructs a new mission controller from an optional [`ExtractedMissionDef`] using neutral
    /// fallback coordinates (overridable via [`Self::set_giver_location`] and
    /// [`Self::set_range_zone`]).
    pub fn from_definition(definition: Option<ExtractedMissionDef>) -> Self {
        Self::new(
            definition,
            DEFAULT_GIVER_LOCATION,
            DEFAULT_RANGE_CENTER,
            DEFAULT_RANGE_RADIUS_UU,
        )
    }

    /// Sets the mission giver's world location `[X, Y, Z]` (uu), ignoring non-finite inputs.
    pub fn set_giver_location(&mut self, location: [f64; 3]) -> &mut Self {
        if all_finite_v3(location) && self.giver_location != location {
            self.giver_location = location;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_giver_location`].
    pub fn with_giver_location(mut self, location: [f64; 3]) -> Self {
        self.set_giver_location(location);
        self
    }

    /// Sets the firing range trigger zone (`center` uu, positive `radius` uu), ignoring non-finite
    /// or non-positive inputs.
    pub fn set_range_zone(&mut self, center: [f64; 3], radius: f64) -> &mut Self {
        if all_finite_v3(center) && radius.is_finite() && radius > 0.0 {
            if self.range_center != center || self.range_radius != radius {
                self.range_center = center;
                self.range_radius = radius;
                self.bump_revision();
            }
        }
        self
    }

    /// Builder variant of [`Self::set_range_zone`].
    pub fn with_range_zone(mut self, center: [f64; 3], radius: f64) -> Self {
        self.set_range_zone(center, radius);
        self
    }

    /// Overrides the mission giver display name (default `"Marcus"`).
    pub fn set_giver_name(&mut self, name: impl Into<String>) -> &mut Self {
        let next = name.into();
        if !next.trim().is_empty() && self.giver_name != next {
            self.giver_name = next;
            self.bump_revision();
        }
        self
    }

    /// Sets whether the mission is currently tracked on the HUD and Mission Log.
    pub fn set_tracked(&mut self, tracked: bool) -> &mut Self {
        if self.tracked != tracked {
            self.tracked = tracked;
            self.bump_revision();
        }
        self
    }

    /// Whether [`Self::on_range_target_killed`] strictly requires an incendiary (`was_fire`) kill.
    pub const fn require_fire(&self) -> bool {
        self.require_fire
    }

    /// Sets whether [`Self::on_range_target_killed`] strictly requires an incendiary (`was_fire`) kill.
    pub fn set_require_fire(&mut self, require_fire: bool) -> &mut Self {
        if self.require_fire != require_fire {
            self.require_fire = require_fire;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_require_fire`].
    pub fn with_require_fire(mut self, require_fire: bool) -> Self {
        self.set_require_fire(require_fire);
        self
    }

    /// Updates player level and XP bar percentage (`0..=100`) mirrored into [`Self::to_mission_log_view`].
    pub fn set_player_progression(&mut self, level: u32, xp_percent: u8) -> &mut Self {
        let lvl = level.max(1);
        let pct = xp_percent.min(100);
        if self.player_level != lvl || self.player_xp_percent != pct {
            self.player_level = lvl;
            self.player_xp_percent = pct;
            self.bump_revision();
        }
        self
    }

    /// Current mission lifecycle stage.
    pub const fn stage(&self) -> SanctuaryFireMissionStage {
        self.stage
    }

    /// Monotonically increasing revision bumped on every state mutation (for 0-render idle UI caching).
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// True if the mission is currently tracked.
    pub const fn tracked(&self) -> bool {
        self.tracked
    }

    /// Mission giver world coordinates `[X, Y, Z]` (uu).
    pub const fn giver_location(&self) -> [f64; 3] {
        self.giver_location
    }

    /// Firing range zone center `[X, Y, Z]` (uu).
    pub const fn range_center(&self) -> [f64; 3] {
        self.range_center
    }

    /// Firing range zone radius (uu).
    pub const fn range_radius(&self) -> f64 {
        self.range_radius
    }

    /// True when the range target kill used incendiary / fire damage.
    pub const fn fire_bonus_achieved(&self) -> bool {
        self.fire_bonus_achieved
    }

    /// True once Marcus turn-in payout has been claimed (guards turn-in idempotency).
    pub const fn turn_in_claimed(&self) -> bool {
        self.turn_in_claimed
    }

    /// Total `(xp, credits)` claimed on Marcus turn-in (idempotent: non-zero at most once).
    pub const fn claimed_rewards(&self) -> (u32, u32) {
        (self.claimed_xp, self.claimed_credits)
    }

    /// Underlying extracted mission definition, when supplied.
    pub fn definition(&self) -> Option<&ExtractedMissionDef> {
        self.definition.as_ref()
    }

    /// Active mission title (from [`ExtractedMissionDef::name`] or [`FALLBACK_MISSION_TITLE`]).
    pub fn mission_title(&self) -> &str {
        self.definition
            .as_ref()
            .map(|d| d.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(FALLBACK_MISSION_TITLE)
    }

    /// Mission level (from [`ExtractedMissionDef::level`], fallback `1`).
    pub fn mission_level(&self) -> u32 {
        self.definition
            .as_ref()
            .map(|d| d.level.max(1))
            .unwrap_or(1)
    }

    /// Reward XP granted on turn-in (from [`ExtractedMissionDef::xp`], fallback `0`).
    pub fn reward_xp(&self) -> u32 {
        self.definition.as_ref().map_or(0, |d| d.xp)
    }

    /// Reward credits granted on turn-in (from [`ExtractedMissionDef::credits`], fallback `0`).
    pub fn reward_credits(&self) -> u32 {
        self.definition.as_ref().map_or(0, |d| d.credits)
    }

    fn mission_summary_for_stage(&self) -> &str {
        if self.stage == SanctuaryFireMissionStage::ReadyToTurnIn {
            if let Some(turn_in) = self
                .definition
                .as_ref()
                .and_then(|d| d.turn_in_description.as_deref())
                .filter(|s| !s.is_empty())
            {
                return turn_in;
            }
            if self.definition.is_none() {
                return FALLBACK_TURN_IN_DESCRIPTION;
            }
        }
        if let Some(def) = self.definition.as_ref() {
            if !def.summary.is_empty() {
                return def.summary.as_str();
            }
            if !def.description.is_empty() {
                return def.description.as_str();
            }
        }
        FALLBACK_MISSION_SUMMARY
    }

    fn go_to_range_label(&self) -> &str {
        if let Some(def) = self.definition.as_ref()
            && def.objectives.len() >= 2
        {
            let obj = &def.objectives[0];
            if !obj.progress_message.is_empty() {
                return obj.progress_message.as_str();
            }
            if !obj.name.is_empty() {
                return obj.name.as_str();
            }
        }
        FALLBACK_GO_TO_RANGE_LABEL
    }

    fn kill_target_label(&self) -> &str {
        if let Some(def) = self.definition.as_ref() {
            let candidate = if def.objectives.len() >= 2 {
                Some(&def.objectives[1])
            } else {
                def.objectives.first()
            };
            if let Some(obj) = candidate {
                if !obj.progress_message.is_empty() {
                    return obj.progress_message.as_str();
                }
                if !obj.name.is_empty() {
                    return obj.name.as_str();
                }
            }
        }
        FALLBACK_KILL_TARGET_LABEL
    }

    fn kill_target_count(&self) -> u32 {
        if let Some(def) = self.definition.as_ref() {
            let candidate = if def.objectives.len() >= 2 {
                Some(&def.objectives[1])
            } else {
                def.objectives.first()
            };
            if let Some(obj) = candidate {
                return obj.count.max(1);
            }
        }
        1
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn is_aiming_at_giver(&self, eye: [f64; 3], rot: Rotator) -> bool {
        let Some(dist) = distance_v3(eye, self.giver_location) else {
            return false;
        };
        if dist > GIVER_INTERACTION_DISTANCE_UU {
            return false;
        }
        if dist <= 1.0e-6 {
            return true;
        }
        let fwd = rotator_axes(rot)[0];
        if !all_finite_v3(fwd) {
            return false;
        }
        let dx = (self.giver_location[0] - eye[0]) / dist;
        let dy = (self.giver_location[1] - eye[1]) / dist;
        let dz = (self.giver_location[2] - eye[2]) / dist;
        let cos_angle = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
        cos_angle.is_finite() && cos_angle >= GIVER_AIM_CONE_COS
    }

    /// Produces a read-only [`MissionLogTabView`] snapshot for `Bl2MissionsDriver` /
    /// `StatusMenuTab::MissionLog`.
    pub fn to_mission_log_view(&self) -> MissionLogTabView {
        if self.stage == SanctuaryFireMissionStage::NotStarted {
            return MissionLogTabView {
                active_mission_title: String::new(),
                active_mission_summary: String::new(),
                active_mission_level: 0,
                active_mission_reward_xp: 0,
                active_mission_reward_credits: 0,
                objectives: Vec::new(),
                tracked_missions: Vec::new(),
                player_level: self.player_level,
                xp_percent: self.player_xp_percent,
            };
        }

        let range_done = !matches!(
            self.stage,
            SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::GoToRange
        );
        let kill_done = matches!(
            self.stage,
            SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
        );
        let completed = self.stage == SanctuaryFireMissionStage::Complete;
        let kill_count = self.kill_target_count();

        let mut objectives = vec![MissionObjectiveView {
            label: self.go_to_range_label().to_string(),
            completed: range_done,
            optional: false,
            progress: Some((u32::from(range_done), 1)),
        }];
        if range_done {
            objectives.push(MissionObjectiveView {
                label: self.kill_target_label().to_string(),
                completed: kill_done,
                optional: false,
                progress: Some((if kill_done { kill_count } else { 0 }, kill_count)),
            });
        }
        if matches!(
            self.stage,
            SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
        ) {
            objectives.push(MissionObjectiveView {
                label: format!("Turn In to {}", self.giver_name),
                completed,
                optional: false,
                progress: Some((u32::from(completed), 1)),
            });
        }

        let title = self.mission_title().to_string();
        let level = self.mission_level();

        MissionLogTabView {
            active_mission_title: title.clone(),
            active_mission_summary: self.mission_summary_for_stage().to_string(),
            active_mission_level: level,
            active_mission_reward_xp: self.reward_xp(),
            active_mission_reward_credits: self.reward_credits(),
            objectives,
            tracked_missions: vec![MissionEntryView {
                title,
                level,
                completed,
                tracked: self.tracked && !completed,
            }],
            player_level: self.player_level,
            xp_percent: self.player_xp_percent,
        }
    }

    /// Produces the top-right HUD mission tracker state for `Bl2HudDriver` while the mission is
    /// active (`GoToRange`, `KillTargetWithFire`, or `ReadyToTurnIn`) and tracked.
    pub fn to_hud_tracker(&self) -> Option<MissionTrackerState> {
        if !self.tracked {
            return None;
        }
        match self.stage {
            SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::Complete => None,
            SanctuaryFireMissionStage::GoToRange => Some(MissionTrackerState::new(
                self.mission_title(),
                vec![MissionTrackerLine::new(self.go_to_range_label(), false, false)],
            )),
            SanctuaryFireMissionStage::KillTargetWithFire => {
                let mut lines = vec![
                    MissionTrackerLine::new(self.go_to_range_label(), true, false),
                    MissionTrackerLine::new(self.kill_target_label(), false, false),
                ];
                if !self.require_fire {
                    lines.push(MissionTrackerLine::new(
                        "Bonus: Use incendiary damage",
                        false,
                        true,
                    ));
                }
                Some(MissionTrackerState::new(self.mission_title(), lines))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                let mut state = MissionTrackerState::new(
                    self.mission_title(),
                    vec![
                        MissionTrackerLine::new(self.go_to_range_label(), true, false),
                        MissionTrackerLine::new(self.kill_target_label(), true, false),
                    ],
                );
                state.turn_in = true;
                Some(state)
            }
        }
    }

    /// Produces dynamic tactical-map landmarks for `Bl2MapDriver` / `MapTabView`:
    /// - `NotStarted` -> `"eligible"` at the mission giver
    /// - `GoToRange` / `KillTargetWithFire` -> `"objective"` at the firing range
    /// - `ReadyToTurnIn` -> `"turnin"` at the mission giver
    /// - `Complete` -> empty
    pub fn map_landmarks(&self) -> Vec<MapLandmark> {
        match self.stage {
            SanctuaryFireMissionStage::NotStarted => vec![MapLandmarkView {
                label: self.giver_name.clone(),
                kind: "eligible".to_string(),
                position: v3_to_f32(self.giver_location),
            }],
            SanctuaryFireMissionStage::GoToRange => vec![MapLandmarkView {
                label: self.go_to_range_label().to_string(),
                kind: "objective".to_string(),
                position: v3_to_f32(self.range_center),
            }],
            SanctuaryFireMissionStage::KillTargetWithFire => vec![MapLandmarkView {
                label: self.kill_target_label().to_string(),
                kind: "objective".to_string(),
                position: v3_to_f32(self.range_center),
            }],
            SanctuaryFireMissionStage::ReadyToTurnIn => vec![MapLandmarkView {
                label: self.giver_name.clone(),
                kind: "turnin".to_string(),
                position: v3_to_f32(self.giver_location),
            }],
            SanctuaryFireMissionStage::Complete => Vec::new(),
        }
    }

    /// Returns the contextual interaction prompt when Maya is within [`GIVER_INTERACTION_DISTANCE_UU`]
    /// (`350 uu`) and aiming within [`GIVER_AIM_CONE_COS`] of the mission giver.
    pub fn aim_prompt(&self, eye: [f64; 3], rot: Rotator) -> Option<String> {
        if self.stage == SanctuaryFireMissionStage::Complete {
            return None;
        }
        if !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        match self.stage {
            SanctuaryFireMissionStage::NotStarted => Some("Accept Mission".to_string()),
            SanctuaryFireMissionStage::GoToRange
            | SanctuaryFireMissionStage::KillTargetWithFire => {
                Some(format!("Talk to {}", self.giver_name))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => Some("Turn In Mission".to_string()),
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Attempts to interact with the mission giver (`NotStarted -> GoToRange` accept,
    /// `ReadyToTurnIn -> Complete` turn-in with rewards, or active reminder toast while in progress).
    pub fn try_interact(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> Option<SanctuaryMissionInteraction> {
        if self.stage == SanctuaryFireMissionStage::Complete {
            return None;
        }
        if !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        match self.stage {
            SanctuaryFireMissionStage::NotStarted => {
                self.stage = SanctuaryFireMissionStage::GoToRange;
                self.fire_bonus_achieved = false;
                self.bump_revision();
                Some(SanctuaryMissionInteraction {
                    accepted: true,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!("Mission Accepted: {}", self.mission_title()),
                })
            }
            SanctuaryFireMissionStage::GoToRange => Some(SanctuaryMissionInteraction {
                accepted: false,
                completed: false,
                reward_xp: 0,
                reward_credits: 0,
                reward_drop_pos: None,
                status_toast: format!("Objective: {}", self.go_to_range_label()),
            }),
            SanctuaryFireMissionStage::KillTargetWithFire => Some(SanctuaryMissionInteraction {
                accepted: false,
                completed: false,
                reward_xp: 0,
                reward_credits: 0,
                reward_drop_pos: None,
                status_toast: format!("Objective: {}", self.kill_target_label()),
            }),
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                if self.turn_in_claimed {
                    self.stage = SanctuaryFireMissionStage::Complete;
                    return None;
                }
                self.stage = SanctuaryFireMissionStage::Complete;
                self.turn_in_claimed = true;
                self.bump_revision();
                let reward_xp = self.reward_xp();
                let reward_credits = self.reward_credits();
                self.claimed_xp = reward_xp;
                self.claimed_credits = reward_credits;
                let drop_pos = self.compute_reward_drop_pos(eye);
                let bonus_note = if self.fire_bonus_achieved {
                    " [Incendiary Bonus]"
                } else {
                    ""
                };
                let status_toast = if reward_credits > 0 {
                    format!(
                        "Mission Complete: {} (+{} XP, +${}){}",
                        self.mission_title(),
                        reward_xp,
                        reward_credits,
                        bonus_note
                    )
                } else {
                    format!(
                        "Mission Complete: {} (+{} XP){}",
                        self.mission_title(),
                        reward_xp,
                        bonus_note
                    )
                };
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: true,
                    reward_xp,
                    reward_credits,
                    reward_drop_pos: Some(drop_pos),
                    status_toast,
                })
            }
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    fn compute_reward_drop_pos(&self, player_eye: [f64; 3]) -> [f64; 3] {
        let mut drop = self.giver_location;
        if all_finite_v3(player_eye) {
            let dx = player_eye[0] - self.giver_location[0];
            let dy = player_eye[1] - self.giver_location[1];
            let horiz_sq = dx * dx + dy * dy;
            if horiz_sq.is_finite() && horiz_sq > 1.0e-6 {
                let horiz = sqrt_f64(horiz_sq);
                let step = REWARD_DROP_FORWARD_OFFSET_UU.min(horiz * 0.5);
                let nx = self.giver_location[0] + (dx / horiz) * step;
                let ny = self.giver_location[1] + (dy / horiz) * step;
                if nx.is_finite() && ny.is_finite() {
                    drop[0] = nx;
                    drop[1] = ny;
                }
            }
        }
        drop
    }

    /// Updates player position and advances `GoToRange -> KillTargetWithFire` once Maya enters the
    /// firing range trigger zone. Returns `true` if the stage advanced.
    pub fn on_player_position(&mut self, loc: [f64; 3]) -> bool {
        if self.stage != SanctuaryFireMissionStage::GoToRange {
            return false;
        }
        let Some(dist) = distance_v3(loc, self.range_center) else {
            return false;
        };
        if dist <= self.range_radius {
            self.stage = SanctuaryFireMissionStage::KillTargetWithFire;
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Records a firing-range target kill and advances `KillTargetWithFire -> ReadyToTurnIn`.
    ///
    /// When [`Self::require_fire`] is `false` (default), both incendiary and non-elemental kills
    /// advance the mission so Maya is never softlocked without a fire weapon, while `was_fire`
    /// records [`Self::fire_bonus_achieved`]. When `require_fire` is `true`, non-fire kills return
    /// `false` without advancing.
    pub fn on_range_target_killed(&mut self, was_fire: bool) -> bool {
        if self.stage != SanctuaryFireMissionStage::KillTargetWithFire {
            return false;
        }
        if self.require_fire && !was_fire {
            return false;
        }
        self.fire_bonus_achieved = was_fire;
        self.stage = SanctuaryFireMissionStage::ReadyToTurnIn;
        self.bump_revision();
        true
    }

    /// Records an elemental range hit on the Sanctuary Fire Mission dummy (`UNVERIFIED` host
    /// stand-in matching `SANCTUARY_RPG_MISSION.md`, where `FireDamage.OnTakeDamage` completes the
    /// Fire objective on fire damage without strictly requiring a kill).
    ///
    /// - When `element == DamageElement::Fire` and (`dot_applied || killed`), advances
    ///   `KillTargetWithFire -> ReadyToTurnIn` with `fire_bonus_achieved = true`.
    /// - When `killed` and `!self.require_fire`, advances via [`Self::on_range_target_killed`].
    pub fn on_elemental_range_hit(
        &mut self,
        element: DamageElement,
        dot_applied: bool,
        killed: bool,
    ) -> bool {
        if self.stage != SanctuaryFireMissionStage::KillTargetWithFire {
            return false;
        }
        let is_fire = element == DamageElement::Fire;
        if is_fire && (dot_applied || killed) {
            return self.on_range_target_killed(true);
        }
        if killed {
            return self.on_range_target_killed(is_fire);
        }
        false
    }

    /// Directly forces a stage transition for scripted `--play-script` verification.
    pub fn force_stage(&mut self, stage: SanctuaryFireMissionStage) {
        if self.stage != stage {
            self.stage = stage;
            if matches!(
                stage,
                SanctuaryFireMissionStage::NotStarted
                    | SanctuaryFireMissionStage::GoToRange
                    | SanctuaryFireMissionStage::KillTargetWithFire
            ) {
                self.fire_bonus_achieved = false;
            }
            if stage != SanctuaryFireMissionStage::Complete {
                self.turn_in_claimed = false;
                self.claimed_xp = 0;
                self.claimed_credits = 0;
            }
            self.bump_revision();
        }
    }
}

// ------------------------------------------------------------------------------------------------ Part 2: Range Combatants

/// Elemental damage categories supported by [`SanctuaryRangeCombatState`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DamageElement {
    #[default]
    Kinetic,
    Fire,
    Shock,
    Corrosive,
    Explosive,
    Slag,
}

impl DamageElement {
    /// Parses a weapon-card / UI element label into a [`DamageElement`] (`UNVERIFIED` host stand-in).
    pub fn from_card_element(opt: Option<&str>) -> Self {
        let Some(raw) = opt else {
            return Self::Kinetic;
        };
        let norm = raw.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return Self::Kinetic;
        }
        if norm.contains("fire") || norm.contains("incendiary") || norm.contains("burn") {
            Self::Fire
        } else if norm.contains("shock") || norm.contains("electric") || norm.contains("lightning") {
            Self::Shock
        } else if norm.contains("corros") || norm.contains("acid") {
            Self::Corrosive
        } else if norm.contains("explos") || norm.contains("blast") {
            Self::Explosive
        } else if norm.contains("slag") {
            Self::Slag
        } else {
            Self::Kinetic
        }
    }

    /// sRGB `[0..1]` accent color used for floating damage numbers and VFX (`UNVERIFIED` host stand-in).
    pub const fn color_rgb(self) -> [f32; 3] {
        match self {
            Self::Kinetic => [0.95, 0.95, 0.95],
            Self::Fire => [1.0, 0.42, 0.12],
            Self::Shock => [0.35, 0.72, 1.0],
            Self::Corrosive => [0.42, 0.95, 0.25],
            Self::Explosive => [1.0, 0.85, 0.22],
            Self::Slag => [0.78, 0.28, 1.0],
        }
    }

    /// Elemental effectiveness multiplier against an active enemy shield (`UNVERIFIED` host stand-in).
    pub const fn multiplier_vs_shield(self) -> f64 {
        match self {
            Self::Fire => 0.75,
            Self::Shock => 2.0,
            Self::Corrosive => 0.75,
            Self::Explosive => 0.8,
            Self::Kinetic | Self::Slag => 1.0,
        }
    }

    /// Elemental effectiveness multiplier against an enemy health surface (`UNVERIFIED` host stand-in).
    pub const fn multiplier_vs_armor_kind(self, kind: EnemyArmorKind) -> f64 {
        match kind {
            EnemyArmorKind::Shielded => self.multiplier_vs_shield(),
            EnemyArmorKind::Flesh => match self {
                Self::Fire => 1.5,
                Self::Kinetic | Self::Shock | Self::Corrosive | Self::Explosive | Self::Slag => 1.0,
            },
            EnemyArmorKind::Armored => match self {
                Self::Fire => 0.75,
                Self::Corrosive => 1.5,
                Self::Kinetic | Self::Shock | Self::Explosive | Self::Slag => 1.0,
            },
        }
    }
}

/// Primary defense surface of a [`SanctuaryRangeCombatant`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyArmorKind {
    #[default]
    Flesh,
    Shielded,
    Armored,
}

/// Bounded locomotion behavior for a [`SanctuaryRangeCombatant`] during [`SanctuaryRangeCombatState::step`]
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyAiBehavior {
    /// Holds position without patrol or strafe movement (default for firing-range dummies).
    #[default]
    StationaryDummy,
    /// Oscillates laterally around the line of sight to Maya within a finite tether radius.
    SkirmisherStrafe,
    /// Closes horizontally toward Maya up to [`DEFAULT_RUSHER_STANDOFF_UU`] within a finite tether radius.
    RusherChase,
    /// Patrols smoothly along a bounded loop around `spawn_location` within its finite tether radius (`UNVERIFIED`).
    Patrol,
}

/// Dynamic enemy encounter combat AI phase (`UNVERIFIED` host stand-in for BL2's stock AI tree;
/// informed by `docs/verification/NATIVE_AI_LEAP_THROW.md` and `docs/verification/COMBAT_RANGE.md`).
///
/// AI-assisted (Antigravity / Gemini).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyBehaviorPhase {
    #[default]
    Idle,
    Chasing,
    MeleeWindup,
    MeleeStrike,
    Leaping,
    ThrowingRock,
    Staggered,
    PhaselockLifted,
    Dying,
    Dead,
}

/// Maps an [`EnemyBehaviorPhase`] onto the corresponding [`EnemyAnimClipKind`] for skeletal
/// `AnimSequence` playback (`UNVERIFIED` host mapping).
///
/// AI-assisted (Antigravity / Gemini).
pub const fn enemy_anim_clip(phase: EnemyBehaviorPhase) -> EnemyAnimClipKind {
    match phase {
        EnemyBehaviorPhase::Idle => EnemyAnimClipKind::Idle,
        EnemyBehaviorPhase::Chasing => EnemyAnimClipKind::Run,
        EnemyBehaviorPhase::MeleeWindup => EnemyAnimClipKind::MeleeWindup,
        EnemyBehaviorPhase::MeleeStrike => EnemyAnimClipKind::MeleeStrike,
        EnemyBehaviorPhase::Leaping => EnemyAnimClipKind::Leap,
        EnemyBehaviorPhase::ThrowingRock => EnemyAnimClipKind::ThrowRock,
        EnemyBehaviorPhase::Staggered => EnemyAnimClipKind::HitStagger,
        EnemyBehaviorPhase::PhaselockLifted => EnemyAnimClipKind::PhaselockLifted,
        EnemyBehaviorPhase::Dying | EnemyBehaviorPhase::Dead => EnemyAnimClipKind::Death,
    }
}

/// Active elemental damage-over-time state for one channel (Burn, Electrocute, or Corrode;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActiveElementalDot {
    pub dps: f64,
    pub remaining_sec: f32,
    pub tick_accum_sec: f32,
}

impl ActiveElementalDot {
    /// True when the DoT has positive finite DPS and positive remaining duration.
    pub fn is_active(&self) -> bool {
        self.dps.is_finite()
            && self.dps > 0.0
            && self.remaining_sec.is_finite()
            && self.remaining_sec > 0.0
    }

    /// Sanitizes DPS, remaining time, and tick accumulator to finite bounded values.
    pub fn sanitized(self) -> Self {
        if !self.dps.is_finite()
            || self.dps <= 0.0
            || !self.remaining_sec.is_finite()
            || self.remaining_sec <= 0.0
        {
            return Self::default();
        }
        let dps = self.dps.clamp(0.0, MAX_DOT_DPS);
        let remaining_sec = self.remaining_sec.clamp(0.0, MAX_DOT_DURATION_SEC);
        let tick_accum_sec = if self.tick_accum_sec.is_finite() && self.tick_accum_sec >= 0.0 {
            self.tick_accum_sec.min(DOT_TICK_INTERVAL_SEC)
        } else {
            0.0
        };
        Self {
            dps,
            remaining_sec,
            tick_accum_sec,
        }
    }

    /// Refreshes or applies a DoT channel without discarding existing tick progress.
    fn apply_or_refresh(&mut self, dps: f64, duration_sec: f32) {
        if !dps.is_finite() || dps <= 0.0 || !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        let clean_dps = dps.clamp(0.0, MAX_DOT_DPS);
        let clean_dur = duration_sec.clamp(0.0, MAX_DOT_DURATION_SEC);
        if self.is_active() {
            self.dps = self.dps.max(clean_dps);
            self.remaining_sec = self.remaining_sec.max(clean_dur).min(MAX_DOT_DURATION_SEC);
        } else {
            self.dps = clean_dps;
            self.remaining_sec = clean_dur;
            self.tick_accum_sec = 0.0;
        }
    }
}

/// Floating damage event emitted by direct hits and periodic DoT ticks for HUD / `PlayDrawer`
/// floating numbers (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct CombatDamageEvent {
    pub target_id: String,
    pub world_pos: [f32; 3],
    pub amount: f32,
    pub element: DamageElement,
    pub is_critical: bool,
    pub is_dot: bool,
    pub killed: bool,
    pub shield_broken: bool,
    pub age_sec: f32,
}

/// Overhead enemy health/shield bar and elemental status snapshot for `PlayDrawer` rendering
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyHealthBarSnapshot {
    pub actor_id: String,
    pub display_name: String,
    pub level: u32,
    pub world_head_pos: [f32; 3],
    pub health_frac: f32,
    pub shield_frac: f32,
    pub has_shield: bool,
    pub slagged: bool,
    pub burning: bool,
    pub electrocuted: bool,
    pub corroding: bool,
    pub phaselocked: bool,
}

/// One hostile attack emitted by an alive hostile [`SanctuaryRangeCombatant`] during
/// [`SanctuaryRangeCombatState::step`] for Wave 2 routing into `HostPlayDownRuntime`.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeHostileAttack {
    pub source_id: String,
    pub source_name: String,
    pub damage: f32,
}

/// Kill event returned by [`SanctuaryRangeCombatState::apply_damage_by_path`] (and queued on
/// elemental / DoT kills via [`SanctuaryRangeCombatState::drain_kill_events`]) when a combatant's
/// HP crosses `<= 0.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeKillEvent {
    pub path: String,
    pub name: String,
    pub location: [f64; 3],
    pub was_fire: bool,
    pub spawn_loot_drop: bool,
    /// Primary damage element that delivered the killing blow (`UNVERIFIED` host stand-in).
    pub killing_element: DamageElement,
    /// True when the combatant had active Slag amplification at the instant of death (`UNVERIFIED`).
    pub was_slagged_at_death: bool,
}

/// Convenience alias for [`SanctuaryRangeCombatant`].
pub type SanctuaryCombatant = SanctuaryRangeCombatant;

/// Convenience alias for [`SanctuaryRangeCombatant`] used by outdoor encounter and action-skill callers.
pub type RangeTarget = SanctuaryRangeCombatant;

/// Convenience alias for [`SanctuaryRangeCombatState`] used by outdoor encounter and action-skill callers.
pub type SanctuaryRangeState = SanctuaryRangeCombatState;

/// Returns `true` when `hit_pos` falls within the top [`HEADSHOT_TOP_FRACTION`] (~25%) of
/// `combatant`'s capsule height above `location[2]` and within its horizontal capsule radius
/// (`UNVERIFIED` host stand-in).
pub fn is_headshot_hit(combatant: &SanctuaryRangeCombatant, hit_pos: [f64; 3]) -> bool {
    if !combatant.alive || !all_finite_v3(combatant.location) || !all_finite_v3(hit_pos) {
        return false;
    }
    let half_h = sanitize_positive_f64(
        combatant.capsule_half_height_uu,
        DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
    );
    let radius = sanitize_positive_f64(
        combatant.capsule_radius_uu,
        DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
    );
    let top_z = combatant.location[2] + half_h;
    let total_height = 2.0 * half_h;
    let head_min_z = top_z - HEADSHOT_TOP_FRACTION * total_height;
    if hit_pos[2] < head_min_z || hit_pos[2] > top_z + 1.0e-3 {
        return false;
    }
    let dx = hit_pos[0] - combatant.location[0];
    let dy = hit_pos[1] - combatant.location[1];
    let horiz_sq = dx * dx + dy * dy;
    let max_r = radius + 1.0;
    horiz_sq.is_finite() && horiz_sq <= max_r * max_r
}

/// Returns `true` when `hit_pos` falls within an enemy's head/critical zone: the top
/// [`HEADSHOT_TOP_FRACTION`] (25%) of `enemy_height` above `enemy_pos[2]` and within the horizontal
/// critical radius (`max(DEFAULT_COMBATANT_CAPSULE_RADIUS_UU, 0.30 * enemy_height)`), with strict
/// NaN/Inf and non-positive height guards (`UNVERIFIED` host stand-in).
///
/// AI-assisted (Antigravity / Gemini).
pub fn is_crit_hit_position(enemy_pos: [f32; 3], enemy_height: f32, hit_pos: [f32; 3]) -> bool {
    if !all_finite_v3_f32(enemy_pos)
        || !all_finite_v3_f32(hit_pos)
        || !enemy_height.is_finite()
        || enemy_height <= 0.0
    {
        return false;
    }
    let dz = hit_pos[2] - enemy_pos[2];
    let head_min_dz = enemy_height * (1.0 - HEADSHOT_TOP_FRACTION as f32);
    if !dz.is_finite() || dz < head_min_dz || dz > enemy_height + 1.0e-3 {
        return false;
    }
    let dx = hit_pos[0] - enemy_pos[0];
    let dy = hit_pos[1] - enemy_pos[1];
    let horiz_sq = dx * dx + dy * dy;
    let max_r = (enemy_height * 0.30).max(DEFAULT_COMBATANT_CAPSULE_RADIUS_UU as f32);
    horiz_sq.is_finite() && horiz_sq <= max_r * max_r
}

/// One interactive firing-range combatant (`RangeTargetDummy` or hostile `RangeSkirmisher`;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryRangeCombatant {
    pub id: String,
    pub name: String,
    pub location: [f64; 3],
    pub yaw_rad: f32,
    pub hp: f64,
    pub max_hp: f64,
    pub alive: bool,
    pub hostile: bool,
    /// Explicit offensive-capability guard (`false` for all Sanctuary firing-range target dummies
    /// so safe-hub targets can never shoot back; `UNVERIFIED` host invariant).
    pub can_attack: bool,
    pub attack_cooldown_sec: f32,
    pub attack_interval_sec: f32,
    pub attack_damage: f32,
    pub attack_range_uu: f64,
    pub loot_dropped: bool,
    /// Optional shield pool (`0.0` by default; opt-in via [`Self::with_shield`]; `UNVERIFIED`).
    pub max_shield: f64,
    pub shield: f64,
    pub shield_recharge_delay_sec: f32,
    pub shield_recharge_rate: f64,
    pub shield_delay_remaining_sec: f32,
    /// Underlying armor surface for elemental effectiveness (`UNVERIFIED`).
    pub armor_kind: EnemyArmorKind,
    /// Display level for overhead health bars (`UNVERIFIED`).
    pub level: u32,
    /// Active elemental DoTs and Slag debuff (`UNVERIFIED`).
    pub burn_dot: ActiveElementalDot,
    pub electrocute_dot: ActiveElementalDot,
    pub corrode_dot: ActiveElementalDot,
    pub slag_remaining_sec: f32,
    /// Remaining headshot hit-react stagger pausing attack windup and locomotion (`UNVERIFIED`).
    pub stagger_sec: f32,
    /// When `true`, locomotion and hostile attacks are paused (`UNVERIFIED`).
    pub phaselocked: bool,
    /// Bounded AI locomotion profile (`UNVERIFIED`).
    pub ai_behavior: EnemyAiBehavior,
    /// Anchor position used to enforce [`Self::tether_radius_uu`] (`UNVERIFIED`).
    pub spawn_location: [f64; 3],
    /// Maximum horizontal wander radius around [`Self::spawn_location`] in Unreal units (`UNVERIFIED`).
    pub tether_radius_uu: f64,
    /// Horizontal strafe/chase speed in Unreal units per second (`UNVERIFIED`).
    pub move_speed_uu_per_sec: f64,
    /// Internal phase accumulator (seconds) for smooth strafe oscillation (`UNVERIFIED`).
    pub ai_phase_sec: f32,
    /// Pawn collision capsule half-height in Unreal units for headshot and overhead-bar math (`UNVERIFIED`).
    pub capsule_half_height_uu: f64,
    /// Pawn collision capsule radius in Unreal units for headshot math (`UNVERIFIED`).
    pub capsule_radius_uu: f64,
    /// Current dynamic combat AI behavior phase (`UNVERIFIED` host stand-in).
    pub behavior_phase: EnemyBehaviorPhase,
    /// Elapsed seconds in [`Self::behavior_phase`], used to drive skeletal combat clip time (`UNVERIFIED`).
    pub phase_elapsed_s: f32,
    /// Horizontal aggro detection radius in Unreal units (`UNVERIFIED` host stand-in).
    pub aggro_radius_uu: f64,
    /// Instantaneous chase/leap velocity vector `[vx, vy, vz]` in uu/s (`UNVERIFIED` host stand-in).
    pub chase_velocity: [f64; 3],
    /// Close-melee engagement range in Unreal units (`UNVERIFIED` host stand-in).
    pub melee_range_uu: f64,
    /// Windup duration in seconds before transitioning to [`EnemyBehaviorPhase::MeleeStrike`] (`UNVERIFIED`).
    pub melee_windup_sec: f32,
    /// Active strike window duration in seconds (`UNVERIFIED` host stand-in).
    pub melee_strike_sec: f32,
    /// Tracks whether the current strike/leap/throw phase has already delivered its hit (`UNVERIFIED`).
    pub strike_damage_delivered: bool,
    /// Enables Bullymong leap attacks in [`BULLYMONG_LEAP_MIN_RANGE_UU`]..=[`BULLYMONG_LEAP_MAX_RANGE_UU`] (`UNVERIFIED`).
    pub can_leap: bool,
    /// Enables Bullymong rock throws in [`BULLYMONG_THROW_MIN_RANGE_UU`]..=[`BULLYMONG_THROW_MAX_RANGE_UU`] (`UNVERIFIED`).
    pub can_throw_rock: bool,
    /// Remaining cooldown in seconds before the next leap (`UNVERIFIED` host stand-in).
    pub leap_cooldown_sec: f32,
    /// Cooldown duration reset after a leap finishes (`UNVERIFIED` host stand-in).
    pub leap_cooldown_interval_sec: f32,
    /// Remaining cooldown in seconds before the next rock throw (`UNVERIFIED` host stand-in).
    pub throw_rock_cooldown_sec: f32,
    /// Cooldown duration reset after a rock throw finishes (`UNVERIFIED` host stand-in).
    pub throw_rock_cooldown_interval_sec: f32,
    /// Elapsed seconds since entering [`EnemyBehaviorPhase::Dying`] (`UNVERIFIED` host stand-in).
    pub death_elapsed_s: f32,
    /// Duration of [`EnemyBehaviorPhase::Dying`] before settling in [`EnemyBehaviorPhase::Dead`] (`UNVERIFIED`).
    pub death_duration_sec: f32,
    /// When `true`, drives full aggro -> chase -> melee windup/strike + Bullymong leap/throw phase machine
    /// instead of legacy ranged skirmisher cadence (`UNVERIFIED` host stand-in).
    pub melee_combat_ai: bool,
    /// Optional automatic respawn delay in seconds after death (`None` = stay dead;
    /// `Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)` for auto-respawning firing-range dummies;
    /// `COMBAT_RANGE.md`, `UNVERIFIED` host stand-in).
    pub respawn_delay_sec: Option<f32>,
    /// Remaining seconds until automatic respawn while dead (`UNVERIFIED` host stand-in).
    pub respawn_remaining_sec: f32,
    /// Number of times this combatant has respawned cleanly (`UNVERIFIED` host telemetry).
    pub respawn_count: u32,
    /// When `true` (`COMBAT_RANGE.md` `invulnerable` mode), hits and elemental DoTs record damage
    /// numbers and feedback without reducing HP or shield (`UNVERIFIED` host stand-in).
    pub invulnerable: bool,
    /// Total direct + DoT hits registered on this combatant (`UNVERIFIED` host telemetry).
    pub hits_registered: u64,
    /// Cumulative finite damage applied to this combatant across its lifetime (`UNVERIFIED`).
    pub total_damage_taken: f64,
}

impl SanctuaryRangeCombatant {
    /// Creates a non-hostile firing-range target dummy at `location` (`UNVERIFIED` host defaults).
    pub fn new_target_dummy(location: [f64; 3]) -> Self {
        let loc = sanitize_v3(location, DEFAULT_RANGE_CENTER);
        Self {
            id: RANGE_TARGET_DUMMY_ID.to_string(),
            name: RANGE_TARGET_DUMMY_NAME.to_string(),
            location: loc,
            yaw_rad: 0.0,
            hp: DEFAULT_RANGE_DUMMY_HP,
            max_hp: DEFAULT_RANGE_DUMMY_HP,
            alive: true,
            hostile: false,
            can_attack: false,
            attack_cooldown_sec: 0.0,
            attack_interval_sec: 0.0,
            attack_damage: 0.0,
            attack_range_uu: 0.0,
            loot_dropped: false,
            max_shield: 0.0,
            shield: 0.0,
            shield_recharge_delay_sec: DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
            shield_recharge_rate: DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
            shield_delay_remaining_sec: 0.0,
            armor_kind: EnemyArmorKind::Flesh,
            level: DEFAULT_COMBATANT_LEVEL,
            burn_dot: ActiveElementalDot::default(),
            electrocute_dot: ActiveElementalDot::default(),
            corrode_dot: ActiveElementalDot::default(),
            slag_remaining_sec: 0.0,
            stagger_sec: 0.0,
            phaselocked: false,
            ai_behavior: EnemyAiBehavior::StationaryDummy,
            spawn_location: loc,
            tether_radius_uu: DEFAULT_AI_TETHER_RADIUS_UU,
            move_speed_uu_per_sec: 0.0,
            ai_phase_sec: 0.0,
            capsule_half_height_uu: DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
            capsule_radius_uu: DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
            behavior_phase: EnemyBehaviorPhase::Idle,
            phase_elapsed_s: 0.0,
            aggro_radius_uu: 0.0,
            chase_velocity: [0.0; 3],
            melee_range_uu: DEFAULT_MELEE_RANGE_UU,
            melee_windup_sec: DEFAULT_MELEE_WINDUP_SEC,
            melee_strike_sec: DEFAULT_MELEE_STRIKE_SEC,
            strike_damage_delivered: false,
            can_leap: false,
            can_throw_rock: false,
            leap_cooldown_sec: 0.0,
            leap_cooldown_interval_sec: DEFAULT_LEAP_COOLDOWN_SEC,
            throw_rock_cooldown_sec: 0.0,
            throw_rock_cooldown_interval_sec: DEFAULT_THROW_ROCK_COOLDOWN_SEC,
            death_elapsed_s: 0.0,
            death_duration_sec: DEFAULT_DEATH_ANIM_DURATION_SEC,
            melee_combat_ai: false,
            respawn_delay_sec: None,
            respawn_remaining_sec: 0.0,
            respawn_count: 0,
            invulnerable: false,
            hits_registered: 0,
            total_damage_taken: 0.0,
        }
    }

    /// Creates a hostile firing-range skirmisher at `location` (`UNVERIFIED` host defaults).
    pub fn new_hostile_skirmisher(location: [f64; 3]) -> Self {
        let loc = sanitize_v3(location, DEFAULT_RANGE_CENTER);
        Self {
            id: RANGE_SKIRMISHER_ID.to_string(),
            name: RANGE_SKIRMISHER_NAME.to_string(),
            location: loc,
            yaw_rad: 0.0,
            hp: DEFAULT_RANGE_SKIRMISHER_HP,
            max_hp: DEFAULT_RANGE_SKIRMISHER_HP,
            alive: true,
            hostile: true,
            can_attack: true,
            attack_cooldown_sec: DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            attack_interval_sec: DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            attack_damage: DEFAULT_SKIRMISHER_ATTACK_DAMAGE,
            attack_range_uu: DEFAULT_SKIRMISHER_ATTACK_RANGE_UU,
            loot_dropped: false,
            max_shield: 0.0,
            shield: 0.0,
            shield_recharge_delay_sec: DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
            shield_recharge_rate: DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
            shield_delay_remaining_sec: 0.0,
            armor_kind: EnemyArmorKind::Flesh,
            level: DEFAULT_COMBATANT_LEVEL,
            burn_dot: ActiveElementalDot::default(),
            electrocute_dot: ActiveElementalDot::default(),
            corrode_dot: ActiveElementalDot::default(),
            slag_remaining_sec: 0.0,
            stagger_sec: 0.0,
            phaselocked: false,
            ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
            spawn_location: loc,
            tether_radius_uu: DEFAULT_AI_TETHER_RADIUS_UU,
            move_speed_uu_per_sec: DEFAULT_AI_MOVE_SPEED_UU_PER_SEC,
            ai_phase_sec: 0.0,
            capsule_half_height_uu: DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
            capsule_radius_uu: DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
            behavior_phase: EnemyBehaviorPhase::Idle,
            phase_elapsed_s: 0.0,
            aggro_radius_uu: DEFAULT_AI_AGGRO_RADIUS_UU,
            chase_velocity: [0.0; 3],
            melee_range_uu: DEFAULT_MELEE_RANGE_UU,
            melee_windup_sec: DEFAULT_MELEE_WINDUP_SEC,
            melee_strike_sec: DEFAULT_MELEE_STRIKE_SEC,
            strike_damage_delivered: false,
            can_leap: false,
            can_throw_rock: false,
            leap_cooldown_sec: 0.0,
            leap_cooldown_interval_sec: DEFAULT_LEAP_COOLDOWN_SEC,
            throw_rock_cooldown_sec: 0.0,
            throw_rock_cooldown_interval_sec: DEFAULT_THROW_ROCK_COOLDOWN_SEC,
            death_elapsed_s: 0.0,
            death_duration_sec: DEFAULT_DEATH_ANIM_DURATION_SEC,
            melee_combat_ai: false,
            respawn_delay_sec: None,
            respawn_remaining_sec: 0.0,
            respawn_count: 0,
            invulnerable: false,
            hits_registered: 0,
            total_damage_taken: 0.0,
        }
    }

    /// Creates a strictly non-hostile firing-range target dummy configured for one of Marcus's four
    /// elemental Rock, Paper, Genocide trials (`Fire` = Flesh, `Shock` = Shielded, `Corrosive` =
    /// Armored, `Slag` = Flesh; `hostile = false`, `can_attack = false`, `UNVERIFIED` host stand-in).
    pub fn new_elemental_trial_dummy(
        trial: RockPaperGenocideElement,
        location: [f64; 3],
    ) -> Self {
        let mut dummy = Self::new_target_dummy(location);
        dummy.id = trial.dummy_id().to_string();
        dummy.name = trial.dummy_name().to_string();
        dummy.armor_kind = trial.dummy_armor_kind();
        dummy.hostile = false;
        dummy.can_attack = false;
        dummy.ai_behavior = EnemyAiBehavior::StationaryDummy;
        let hp = trial.dummy_hp();
        dummy.hp = hp;
        dummy.max_hp = hp;
        let shield = trial.dummy_shield_capacity();
        if shield > 0.0 {
            dummy = dummy.with_shield(shield);
        }
        dummy
    }

    /// True when this combatant is a strictly non-hostile target dummy that can never attack the
    /// player (`!self.hostile && !self.can_attack`; `UNVERIFIED` safe-hub invariant).
    pub const fn is_non_hostile_dummy(&self) -> bool {
        !self.hostile && !self.can_attack
    }

    /// Creates a dynamic melee/Bullymong enemy combatant using the full [`EnemyBehaviorPhase`] state
    /// machine (aggro -> chase -> melee windup/strike, leap, and rock throw; `UNVERIFIED` host stand-in).
    ///
    /// AI-assisted (Antigravity / Gemini).
    pub fn new_bullymong_enemy(
        id: impl Into<String>,
        name: impl Into<String>,
        location: [f64; 3],
    ) -> Self {
        let mut c = Self::new_hostile_skirmisher(location)
            .with_ai_behavior(EnemyAiBehavior::RusherChase)
            .with_move_speed(DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC)
            .with_tether_radius(0.0)
            .with_aggro_radius(2400.0)
            .with_bullymong_abilities(true, true)
            .with_dynamic_combat_ai(true);
        c.id = id.into();
        c.name = name.into();
        c.attack_cooldown_sec = 0.0;
        c.attack_interval_sec = 1.222;
        c.attack_range_uu = BULLYMONG_THROW_MAX_RANGE_UU;
        c
    }

    /// Opt-in builder setting maximum and current shield capacity (`UNVERIFIED` host stand-in).
    pub fn with_shield(mut self, max_shield: f64) -> Self {
        let clean = sanitize_non_negative_f64(max_shield, 0.0);
        self.max_shield = clean;
        self.shield = if self.alive { clean } else { 0.0 };
        self.shield_delay_remaining_sec = 0.0;
        self
    }

    /// Configures shield recharge delay (seconds) and recharge rate (points/sec; `UNVERIFIED`).
    pub fn with_shield_recharge(mut self, delay_sec: f32, rate_per_sec: f64) -> Self {
        self.shield_recharge_delay_sec =
            sanitize_non_negative_f32(delay_sec, DEFAULT_SHIELD_RECHARGE_DELAY_SEC);
        self.shield_recharge_rate =
            sanitize_non_negative_f64(rate_per_sec, DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC);
        self
    }

    /// Opt-in builder selecting the combatant's elemental armor surface (`UNVERIFIED`).
    pub fn with_armor(mut self, kind: EnemyArmorKind) -> Self {
        self.armor_kind = kind;
        self
    }

    /// Opt-in builder selecting bounded AI locomotion behavior (`UNVERIFIED`).
    pub fn with_ai_behavior(mut self, behavior: EnemyAiBehavior) -> Self {
        self.ai_behavior = behavior;
        if behavior != EnemyAiBehavior::StationaryDummy && self.move_speed_uu_per_sec <= 0.0 {
            self.move_speed_uu_per_sec = DEFAULT_AI_MOVE_SPEED_UU_PER_SEC;
        }
        self
    }

    /// Opt-in builder setting the horizontal tether radius around `spawn_location` (`UNVERIFIED`).
    pub fn with_tether_radius(mut self, radius_uu: f64) -> Self {
        self.tether_radius_uu = sanitize_non_negative_f64(radius_uu, DEFAULT_AI_TETHER_RADIUS_UU);
        self
    }

    /// Opt-in builder setting horizontal strafe/chase speed (`UNVERIFIED`).
    pub fn with_move_speed(mut self, speed_uu_per_sec: f64) -> Self {
        self.move_speed_uu_per_sec =
            sanitize_non_negative_f64(speed_uu_per_sec, DEFAULT_AI_MOVE_SPEED_UU_PER_SEC);
        self
    }

    /// Opt-in builder setting display level for overhead health bars (`UNVERIFIED`).
    pub fn with_level(mut self, level: u32) -> Self {
        self.level = level.max(1);
        self
    }

    /// Opt-in builder setting initial Phaselock state (`UNVERIFIED`).
    pub fn with_phaselocked(mut self, phaselocked: bool) -> Self {
        self.phaselocked = self.alive && phaselocked;
        if self.phaselocked {
            self.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
            self.phase_elapsed_s = 0.0;
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        }
        self
    }

    /// Opt-in builder enabling the full dynamic [`EnemyBehaviorPhase`] melee/leap/throw state machine
    /// (`UNVERIFIED` host stand-in).
    pub fn with_dynamic_combat_ai(mut self, enabled: bool) -> Self {
        self.melee_combat_ai = enabled;
        if enabled && self.move_speed_uu_per_sec <= 0.0 {
            self.move_speed_uu_per_sec = DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC;
        }
        self
    }

    /// Opt-in builder setting the horizontal aggro radius in Unreal units (`UNVERIFIED`).
    pub fn with_aggro_radius(mut self, radius_uu: f64) -> Self {
        self.aggro_radius_uu = sanitize_non_negative_f64(radius_uu, DEFAULT_AI_AGGRO_RADIUS_UU);
        self
    }

    /// Opt-in builder configuring melee start range, windup duration, and strike window (`UNVERIFIED`).
    pub fn with_melee_params(mut self, range_uu: f64, windup_sec: f32, strike_sec: f32) -> Self {
        self.melee_range_uu = sanitize_positive_f64(range_uu, DEFAULT_MELEE_RANGE_UU);
        self.melee_windup_sec = sanitize_positive_f32(windup_sec, DEFAULT_MELEE_WINDUP_SEC);
        self.melee_strike_sec = sanitize_positive_f32(strike_sec, DEFAULT_MELEE_STRIKE_SEC);
        self
    }

    /// Opt-in builder enabling Bullymong leap and/or rock-throw abilities (`UNVERIFIED`).
    pub fn with_bullymong_abilities(mut self, can_leap: bool, can_throw_rock: bool) -> Self {
        self.can_leap = can_leap;
        self.can_throw_rock = can_throw_rock;
        self
    }

    /// Opt-in builder configuring death animation duration before transitioning `Dying -> Dead` (`UNVERIFIED`).
    pub fn with_death_duration(mut self, duration_sec: f32) -> Self {
        self.death_duration_sec = sanitize_positive_f32(duration_sec, DEFAULT_DEATH_ANIM_DURATION_SEC);
        self
    }

    /// Opt-in builder enabling automatic range target respawn after `delay_sec` seconds
    /// (`COMBAT_RANGE.md`, `UNVERIFIED` host stand-in). Non-finite or non-positive values disable
    /// auto-respawn cleanly.
    pub fn with_respawn_delay(mut self, delay_sec: f32) -> Self {
        if delay_sec.is_finite() && delay_sec > 0.0 {
            self.respawn_delay_sec = Some(delay_sec.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
        } else {
            self.respawn_delay_sec = None;
            self.respawn_remaining_sec = 0.0;
        }
        self
    }

    /// Opt-in builder enabling invulnerable range-test mode (`COMBAT_RANGE.md`, `UNVERIFIED`):
    /// hits and elemental DoTs emit feedback/damage events while HP and shield stay intact.
    pub fn with_invulnerable(mut self, invulnerable: bool) -> Self {
        self.invulnerable = invulnerable;
        self
    }

    /// Returns `true` when this combatant can accept new hits (`COMBAT_RANGE.md`: dead/dying
    /// targets take no hits so explosions/shots skip corpses while waiting to respawn).
    pub const fn can_take_hits(&self) -> bool {
        self.alive
    }

    /// Cleanly revives this combatant at `spawn_location` with full HP/shield and all status
    /// effects cleared so no DoT from a previous life ticks into the next life (`COMBAT_RANGE.md`,
    /// `UNVERIFIED` host stand-in).
    pub fn reset_for_respawn(&mut self) {
        let fallback_hp = if self.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        self.spawn_location = sanitize_v3(self.spawn_location, DEFAULT_RANGE_CENTER);
        self.location = self.spawn_location;
        self.max_hp = sanitize_positive_f64(self.max_hp, fallback_hp);
        self.hp = self.max_hp;
        self.max_shield = sanitize_non_negative_f64(self.max_shield, 0.0);
        self.shield = self.max_shield;
        self.shield_delay_remaining_sec = 0.0;
        self.alive = true;
        self.loot_dropped = false;
        self.clear_active_effects();
        self.behavior_phase = EnemyBehaviorPhase::Idle;
        self.phase_elapsed_s = 0.0;
        self.death_elapsed_s = 0.0;
        self.respawn_remaining_sec = 0.0;
        self.respawn_count = self.respawn_count.saturating_add(1);
    }

    /// Resolves the current [`EnemyAnimClipKind`] for this combatant's [`Self::behavior_phase`].
    pub const fn enemy_anim_clip(&self) -> EnemyAnimClipKind {
        enemy_anim_clip(self.behavior_phase)
    }

    fn clear_active_effects(&mut self) {
        self.burn_dot = ActiveElementalDot::default();
        self.electrocute_dot = ActiveElementalDot::default();
        self.corrode_dot = ActiveElementalDot::default();
        self.slag_remaining_sec = 0.0;
        self.stagger_sec = 0.0;
        self.phaselocked = false;
        self.chase_velocity = [0.0; 3];
        self.strike_damage_delivered = false;
    }

    /// Sanitizes every numeric field in place so non-finite or out-of-range values never poison
    /// rendering, hit detection, or damage loops.
    pub fn sanitized(mut self) -> Self {
        self.location = sanitize_v3(self.location, DEFAULT_RANGE_CENTER);
        self.spawn_location = sanitize_v3(self.spawn_location, self.location);
        self.yaw_rad = if self.yaw_rad.is_finite() {
            self.yaw_rad
        } else {
            0.0
        };
        let fallback_hp = if self.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        self.max_hp = sanitize_positive_f64(self.max_hp, fallback_hp);
        self.hp = if self.hp.is_finite() {
            self.hp.clamp(0.0, self.max_hp)
        } else if self.alive {
            self.max_hp
        } else {
            0.0
        };
        if !self.alive || self.hp <= 0.0 {
            self.alive = false;
            self.hp = 0.0;
        }
        self.max_shield = sanitize_non_negative_f64(self.max_shield, 0.0);
        self.shield = if !self.alive || self.max_shield <= 0.0 {
            0.0
        } else if self.shield.is_finite() {
            self.shield.clamp(0.0, self.max_shield)
        } else {
            self.max_shield
        };
        self.shield_recharge_delay_sec = sanitize_non_negative_f32(
            self.shield_recharge_delay_sec,
            DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
        );
        self.shield_recharge_rate = sanitize_non_negative_f64(
            self.shield_recharge_rate,
            DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
        );
        self.shield_delay_remaining_sec =
            sanitize_non_negative_f32(self.shield_delay_remaining_sec, 0.0)
                .min(self.shield_recharge_delay_sec.max(MAX_DOT_DURATION_SEC));
        self.level = self.level.max(1);

        if self.alive {
            self.burn_dot = self.burn_dot.sanitized();
            self.electrocute_dot = self.electrocute_dot.sanitized();
            self.corrode_dot = self.corrode_dot.sanitized();
            self.slag_remaining_sec = sanitize_non_negative_f32(self.slag_remaining_sec, 0.0)
                .min(MAX_DOT_DURATION_SEC);
            self.stagger_sec =
                sanitize_non_negative_f32(self.stagger_sec, 0.0).min(MAX_DOT_DURATION_SEC);
        } else {
            self.clear_active_effects();
        }

        self.tether_radius_uu =
            sanitize_non_negative_f64(self.tether_radius_uu, DEFAULT_AI_TETHER_RADIUS_UU);
        self.move_speed_uu_per_sec = sanitize_non_negative_f64(
            self.move_speed_uu_per_sec,
            if self.ai_behavior == EnemyAiBehavior::StationaryDummy {
                0.0
            } else {
                DEFAULT_AI_MOVE_SPEED_UU_PER_SEC
            },
        );
        self.ai_phase_sec = if self.ai_phase_sec.is_finite() {
            self.ai_phase_sec
        } else {
            0.0
        };
        self.capsule_half_height_uu = sanitize_positive_f64(
            self.capsule_half_height_uu,
            DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
        );
        self.capsule_radius_uu = sanitize_positive_f64(
            self.capsule_radius_uu,
            DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
        );

        if self.hostile && self.can_attack {
            self.attack_interval_sec = sanitize_positive_f32(
                self.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
            self.attack_cooldown_sec = sanitize_non_negative_f32(
                self.attack_cooldown_sec,
                self.attack_interval_sec,
            );
            self.attack_damage = sanitize_positive_f32(
                self.attack_damage,
                DEFAULT_SKIRMISHER_ATTACK_DAMAGE,
            );
            self.attack_range_uu = sanitize_positive_f64(
                self.attack_range_uu,
                DEFAULT_SKIRMISHER_ATTACK_RANGE_UU,
            );
        } else {
            if !self.hostile {
                self.can_attack = false;
                self.aggro_radius_uu = 0.0;
            }
            self.attack_interval_sec = 0.0;
            self.attack_cooldown_sec = 0.0;
            self.attack_damage = 0.0;
            self.attack_range_uu = 0.0;
            self.melee_combat_ai = false;
            self.can_leap = false;
            self.can_throw_rock = false;
        }

        self.phase_elapsed_s = sanitize_non_negative_f32(self.phase_elapsed_s, 0.0);
        self.aggro_radius_uu = sanitize_non_negative_f64(
            self.aggro_radius_uu,
            if self.hostile && self.can_attack {
                DEFAULT_AI_AGGRO_RADIUS_UU
            } else {
                0.0
            },
        );
        self.chase_velocity = sanitize_v3(self.chase_velocity, [0.0; 3]);
        self.melee_range_uu = sanitize_positive_f64(self.melee_range_uu, DEFAULT_MELEE_RANGE_UU);
        self.melee_windup_sec =
            sanitize_positive_f32(self.melee_windup_sec, DEFAULT_MELEE_WINDUP_SEC);
        self.melee_strike_sec =
            sanitize_positive_f32(self.melee_strike_sec, DEFAULT_MELEE_STRIKE_SEC);
        self.leap_cooldown_interval_sec =
            sanitize_positive_f32(self.leap_cooldown_interval_sec, DEFAULT_LEAP_COOLDOWN_SEC);
        self.leap_cooldown_sec = sanitize_non_negative_f32(self.leap_cooldown_sec, 0.0);
        self.throw_rock_cooldown_interval_sec = sanitize_positive_f32(
            self.throw_rock_cooldown_interval_sec,
            DEFAULT_THROW_ROCK_COOLDOWN_SEC,
        );
        self.throw_rock_cooldown_sec = sanitize_non_negative_f32(self.throw_rock_cooldown_sec, 0.0);
        self.death_duration_sec =
            sanitize_positive_f32(self.death_duration_sec, DEFAULT_DEATH_ANIM_DURATION_SEC);
        self.death_elapsed_s = sanitize_non_negative_f32(self.death_elapsed_s, 0.0);
        self.respawn_delay_sec = self
            .respawn_delay_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
        self.respawn_remaining_sec = match self.respawn_delay_sec {
            Some(delay) if !self.alive => {
                sanitize_non_negative_f32(self.respawn_remaining_sec, delay).min(delay)
            }
            _ => 0.0,
        };
        self.total_damage_taken = sanitize_non_negative_f64(self.total_damage_taken, 0.0);
        if !self.alive {
            if !matches!(
                self.behavior_phase,
                EnemyBehaviorPhase::Dying | EnemyBehaviorPhase::Dead
            ) {
                self.behavior_phase = EnemyBehaviorPhase::Dead;
            }
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        } else if self.phaselocked {
            self.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        } else if self.stagger_sec > 0.0 {
            self.behavior_phase = EnemyBehaviorPhase::Staggered;
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        }
        self
    }

    /// Remaining health fraction in `0.0..=1.0` (`0.0` when dead or invalid).
    pub fn health_fraction(&self) -> f32 {
        if !self.alive || !self.hp.is_finite() || !self.max_hp.is_finite() || self.max_hp <= 0.0 {
            return 0.0;
        }
        (self.hp / self.max_hp).clamp(0.0, 1.0) as f32
    }

    /// Remaining shield fraction in `0.0..=1.0` (`0.0` when dead, unshielded, or invalid).
    pub fn shield_fraction(&self) -> f32 {
        if !self.alive
            || !self.shield.is_finite()
            || !self.max_shield.is_finite()
            || self.max_shield <= 0.0
        {
            return 0.0;
        }
        (self.shield / self.max_shield).clamp(0.0, 1.0) as f32
    }

    /// True while Slag amplification is active on this combatant.
    pub fn is_slagged(&self) -> bool {
        self.alive && self.slag_remaining_sec.is_finite() && self.slag_remaining_sec > 0.0
    }

    /// True while Burn DoT is active on this combatant.
    pub fn is_burning(&self) -> bool {
        self.alive && self.burn_dot.is_active()
    }

    /// True while Electrocute DoT is active on this combatant.
    pub fn is_electrocuted(&self) -> bool {
        self.alive && self.electrocute_dot.is_active()
    }

    /// True while Corrode DoT is active on this combatant.
    pub fn is_corroding(&self) -> bool {
        self.alive && self.corrode_dot.is_active()
    }

    /// True while headshot hit-react stagger is active on this combatant.
    pub fn is_staggered(&self) -> bool {
        self.alive && self.stagger_sec.is_finite() && self.stagger_sec > 0.0
    }

    /// Overhead anchor world position `[X, Y, Z]` (uu) for rendering the enemy health/shield bar.
    pub fn world_head_pos(&self) -> [f32; 3] {
        let loc = sanitize_v3(self.location, DEFAULT_RANGE_CENTER);
        let half_h = sanitize_positive_f64(
            self.capsule_half_height_uu,
            DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
        );
        v3_to_f32([loc[0], loc[1], loc[2] + half_h + OVERHEAD_BAR_Z_OFFSET_UU])
    }

    /// Emits a [`WorldPawnSnapshot`] (`PawnRole::Enemy`, `PawnPoseState::Alive` or `Dead`) suitable
    /// for `PawnLayer` rendering and `HostTargetRegistry` hit registration.
    pub fn to_pawn_snapshot(&self) -> WorldPawnSnapshot {
        let archetype = if self.hostile {
            Some("SanctuarySlice.Archetype_RangeSkirmisher".to_string())
        } else {
            Some("SanctuarySlice.Archetype_RangeTargetDummy".to_string())
        };
        let actor = PawnActor {
            path: self.id.clone(),
            class: "WillowGame.WillowAIPawn".to_string(),
            archetype,
            location: v3_to_f32(self.location),
            rotation: yaw_rad_to_rotator(self.yaw_rad),
        };
        WorldPawnSnapshot::from_actor(actor)
            .with_role(PawnRole::Enemy)
            .with_pose_state(if self.alive {
                PawnPoseState::Alive
            } else {
                PawnPoseState::Dead
            })
            .with_visible(self.alive)
    }

    /// Emits a [`WorldPawnSnapshot`] carrying the resolved [`EnemyAnimClipKind`] and playback time
    /// for this combatant's current [`Self::behavior_phase`], keeping the corpse visible while
    /// [`EnemyBehaviorPhase::Dying`] plays out (`UNVERIFIED` host mapping).
    pub fn to_animated_pawn_snapshot(&self) -> WorldPawnSnapshot {
        let mut snap = self.to_pawn_snapshot();
        let clip_time = if matches!(
            self.behavior_phase,
            EnemyBehaviorPhase::Dying | EnemyBehaviorPhase::Dead
        ) {
            self.death_elapsed_s
        } else {
            self.phase_elapsed_s
        };
        snap = snap.with_enemy_clip(self.enemy_anim_clip(), clip_time);
        snap.visible = Some(self.alive || self.behavior_phase == EnemyBehaviorPhase::Dying);
        snap
    }
}

/// Manages interactive Sanctuary firing-range targets and optional hostile skirmishers (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SanctuaryRangeCombatState {
    combatants: Vec<SanctuaryRangeCombatant>,
    recent_damage_events: Vec<CombatDamageEvent>,
    pending_kill_events: Vec<RangeKillEvent>,
    rng_state: u64,
    total_hits_registered: u64,
    total_respawns: u32,
    revision: u64,
}

impl SanctuaryRangeCombatState {
    /// Creates a new combat state populated with the default [`RANGE_TARGET_DUMMY_ID`] at
    /// `range_target_loc`.
    pub fn new(range_target_loc: [f64; 3]) -> Self {
        let mut state = Self::empty();
        state.spawn_target_dummy(range_target_loc);
        state
    }

    /// Creates an empty combat state with no initial combatants.
    pub fn empty() -> Self {
        Self {
            combatants: Vec::new(),
            recent_damage_events: Vec::new(),
            pending_kill_events: Vec::new(),
            rng_state: DEFAULT_COMBAT_RNG_SEED,
            total_hits_registered: 0,
            total_respawns: 0,
            revision: 1,
        }
    }

    /// All currently tracked combatants (alive and dead).
    pub fn combatants(&self) -> &[SanctuaryRangeCombatant] {
        &self.combatants
    }

    /// Looks up a tracked combatant by actor `id`.
    pub fn combatant_by_id(&self, id: &str) -> Option<&SanctuaryRangeCombatant> {
        self.combatants.iter().find(|c| c.id == id)
    }

    /// Total direct + DoT hits registered across all combatants in this range (`UNVERIFIED` telemetry).
    pub const fn total_hits_registered(&self) -> u64 {
        self.total_hits_registered
    }

    /// Total automatic range target respawns completed in this range (`UNVERIFIED` telemetry).
    pub const fn total_respawns(&self) -> u32 {
        self.total_respawns
    }

    /// Live floating damage events (capped at [`MAX_RECENT_DAMAGE_EVENTS`], lifetime
    /// [`DAMAGE_EVENT_LIFETIME_SEC`], rising in Z each step; `UNVERIFIED` host stand-in).
    pub fn recent_damage_events(&self) -> &[CombatDamageEvent] {
        &self.recent_damage_events
    }

    /// Convenience alias for [`Self::recent_damage_events`] (`UNVERIFIED` host stand-in).
    pub fn floating_damage_events(&self) -> &[CombatDamageEvent] {
        self.recent_damage_events()
    }

    /// Drains any [`RangeKillEvent`]s generated by elemental / DoT kills since the previous drain.
    pub fn drain_kill_events(&mut self) -> Vec<RangeKillEvent> {
        std::mem::take(&mut self.pending_kill_events)
    }

    /// Overhead HUD health/shield/status bar snapshots for every alive combatant (`UNVERIFIED`).
    pub fn enemy_health_bars(&self) -> Vec<EnemyHealthBarSnapshot> {
        self.combatants
            .iter()
            .filter(|c| c.alive)
            .map(|c| EnemyHealthBarSnapshot {
                actor_id: c.id.clone(),
                display_name: c.name.clone(),
                level: c.level.max(1),
                world_head_pos: c.world_head_pos(),
                health_frac: c.health_fraction(),
                shield_frac: c.shield_fraction(),
                has_shield: c.max_shield.is_finite() && c.max_shield > 0.0,
                slagged: c.is_slagged(),
                burning: c.is_burning(),
                electrocuted: c.is_electrocuted(),
                corroding: c.is_corroding(),
                phaselocked: c.phaselocked,
            })
            .collect()
    }

    /// Convenience alias for [`Self::enemy_health_bars`] (`UNVERIFIED` host stand-in).
    pub fn health_bar_snapshots(&self) -> Vec<EnemyHealthBarSnapshot> {
        self.enemy_health_bars()
    }

    /// Sets or clears Phaselock on an alive combatant by `actor_id`, interrupting any active attack
    /// and pausing its locomotion and attacks while active (`UNVERIFIED` host stand-in). Returns
    /// `true` if a live combatant matched.
    pub fn set_phaselocked(&mut self, actor_id: &str, phaselocked: bool) -> bool {
        let Some(target) = self
            .combatants
            .iter_mut()
            .find(|c| c.alive && c.id == actor_id)
        else {
            return false;
        };
        if target.phaselocked != phaselocked {
            target.phaselocked = phaselocked;
            if phaselocked {
                target.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
                target.phase_elapsed_s = 0.0;
                target.chase_velocity = [0.0; 3];
                target.strike_damage_delivered = false;
            } else if target.behavior_phase == EnemyBehaviorPhase::PhaselockLifted {
                target.behavior_phase = if target.is_staggered() {
                    EnemyBehaviorPhase::Staggered
                } else {
                    EnemyBehaviorPhase::Idle
                };
                target.phase_elapsed_s = 0.0;
            }
            self.bump_revision();
        }
        true
    }

    /// Triggers a hit-stagger interrupt on an alive, non-Phaselocked combatant by `actor_id`,
    /// cancelling any in-progress melee windup, strike, leap, or rock throw (`UNVERIFIED` host
    /// stand-in). Returns `true` when the combatant was staggered.
    ///
    /// AI-assisted (Antigravity / Gemini).
    pub fn notify_enemy_hit_stagger(&mut self, actor_id: &str, duration_sec: f32) -> bool {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        let Some(target) = self
            .combatants
            .iter_mut()
            .find(|c| c.alive && c.id == actor_id)
        else {
            return false;
        };
        if target.phaselocked {
            return false;
        }
        let clean_dur = duration_sec.min(MAX_DOT_DURATION_SEC);
        target.stagger_sec = target.stagger_sec.max(clean_dur).min(MAX_DOT_DURATION_SEC);
        target.behavior_phase = EnemyBehaviorPhase::Staggered;
        target.phase_elapsed_s = 0.0;
        target.chase_velocity = [0.0; 3];
        target.strike_damage_delivered = false;
        self.bump_revision();
        true
    }

    /// Monotonically increasing revision bumped on combatant spawn/damage/kill/status updates.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn push_damage_event(&mut self, ev: CombatDamageEvent) {
        if self.recent_damage_events.len() >= MAX_RECENT_DAMAGE_EVENTS {
            let overflow = self
                .recent_damage_events
                .len()
                .saturating_sub(MAX_RECENT_DAMAGE_EVENTS - 1);
            self.recent_damage_events.drain(0..overflow);
        }
        self.recent_damage_events.push(ev);
    }

    fn push_pending_kill_event(&mut self, ev: RangeKillEvent) {
        if self.pending_kill_events.len() >= MAX_PENDING_KILL_EVENTS {
            self.pending_kill_events.remove(0);
        }
        self.pending_kill_events.push(ev);
    }

    fn roll_status_proc(&mut self, status_chance: f32) -> bool {
        if !status_chance.is_finite() || status_chance <= 0.0 {
            return false;
        }
        if status_chance >= 1.0 {
            return true;
        }
        let roll = next_unit_f32(&mut self.rng_state);
        roll < status_chance
    }

    /// Spawns (or respawns if already present by `id`) a sanitized combatant, enforcing
    /// [`MAX_SANCTUARY_RANGE_COMBATANTS`]. Returns `false` if `id` is empty or the cap is reached
    /// for a new combatant.
    pub fn spawn_combatant(&mut self, combatant: SanctuaryRangeCombatant) -> bool {
        if combatant.id.trim().is_empty() {
            return false;
        }
        let clean = combatant.sanitized();
        if let Some(existing) = self.combatants.iter_mut().find(|c| c.id == clean.id) {
            *existing = clean;
            self.bump_revision();
            return true;
        }
        if self.combatants.len() >= MAX_SANCTUARY_RANGE_COMBATANTS {
            return false;
        }
        self.combatants.push(clean);
        self.bump_revision();
        true
    }

    /// Spawns or resets [`RANGE_TARGET_DUMMY_ID`] at `location`.
    pub fn spawn_target_dummy(&mut self, location: [f64; 3]) -> bool {
        self.spawn_combatant(SanctuaryRangeCombatant::new_target_dummy(location))
    }

    /// Spawns or resets a Rock, Paper, Genocide elemental trial dummy (`Fire`, `Shock`,
    /// `Corrosive`, or `Slag`) at `location` with optional auto-respawn delay (`UNVERIFIED`).
    pub fn spawn_elemental_trial_dummy(
        &mut self,
        trial: RockPaperGenocideElement,
        location: [f64; 3],
        respawn_delay_sec: Option<f32>,
    ) -> bool {
        let mut dummy = SanctuaryRangeCombatant::new_elemental_trial_dummy(trial, location);
        if let Some(delay) = respawn_delay_sec {
            dummy = dummy.with_respawn_delay(delay);
        }
        self.spawn_combatant(dummy)
    }

    /// Removes a tracked combatant by actor `id`, returning `true` when one was removed.
    pub fn remove_combatant_by_id(&mut self, id: &str) -> bool {
        let before = self.combatants.len();
        self.combatants.retain(|c| c.id != id);
        if self.combatants.len() != before {
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Removes every hostile or attack-capable combatant from this range state so Sanctuary's
    /// firing range remains a strictly safe hub (`UNVERIFIED` host guard). Returns the count removed.
    pub fn remove_hostile_combatants(&mut self) -> usize {
        let before = self.combatants.len();
        self.combatants.retain(|c| !c.hostile && !c.can_attack);
        let removed = before.saturating_sub(self.combatants.len());
        if removed > 0 {
            self.bump_revision();
        }
        removed
    }

    /// Returns `true` if any tracked combatant is hostile or can attack.
    pub fn has_hostile_combatants(&self) -> bool {
        self.combatants.iter().any(|c| c.hostile || c.can_attack)
    }

    /// Removes all Sanctuary firing-range target dummies (the four elemental trial dummies plus
    /// legacy [`RANGE_TARGET_DUMMY_ID`]), returning the count removed (`UNVERIFIED`).
    pub fn clear_elemental_trial_dummies(&mut self) -> usize {
        let before = self.combatants.len();
        self.combatants.retain(|c| {
            c.id != RANGE_TARGET_DUMMY_ID && !RockPaperGenocideElement::is_trial_dummy_id(&c.id)
        });
        let removed = before.saturating_sub(self.combatants.len());
        if removed > 0 {
            self.bump_revision();
        }
        removed
    }

    /// Immediately revives and resets a tracked combatant by `id` at its spawn anchor with full
    /// HP/shield and all status effects cleared (`UNVERIFIED` host helper for wrong-element reset).
    pub fn respawn_combatant_now(&mut self, id: &str) -> bool {
        let Some(target) = self.combatants.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        target.reset_for_respawn();
        self.total_respawns = self.total_respawns.saturating_add(1);
        self.bump_revision();
        true
    }

    /// Removes any queued [`RangeKillEvent`]s matching `id` so rejected wrong-element range-dummy
    /// kills do not leak stale kill events, XP, or loot drops (`UNVERIFIED` host guard).
    pub fn discard_pending_kills_for(&mut self, id: &str) {
        self.pending_kill_events.retain(|k| k.path != id);
    }

    /// Spawns or resets the hostile [`RANGE_SKIRMISHER_ID`] at `location`.
    pub fn spawn_hostile_skirmisher(&mut self, location: [f64; 3]) -> bool {
        self.spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(location))
    }

    /// Convenience Wave 2 hook: when `stage` enters [`SanctuaryFireMissionStage::KillTargetWithFire`],
    /// ensures [`RANGE_TARGET_DUMMY_ID`] is alive at `target_loc` and optionally spawns
    /// [`RANGE_SKIRMISHER_ID`] at `skirmisher_loc`.
    pub fn on_mission_stage_changed(
        &mut self,
        stage: SanctuaryFireMissionStage,
        target_loc: [f64; 3],
        skirmisher_loc: Option<[f64; 3]>,
    ) {
        if stage == SanctuaryFireMissionStage::KillTargetWithFire {
            let dummy_alive = self
                .combatants
                .iter()
                .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
            if !dummy_alive {
                self.spawn_target_dummy(target_loc);
            }
            if let Some(loc) = skirmisher_loc {
                let skirmisher_alive = self
                    .combatants
                    .iter()
                    .any(|c| c.id == RANGE_SKIRMISHER_ID && c.alive);
                if !skirmisher_alive {
                    self.spawn_hostile_skirmisher(loc);
                }
            }
        }
    }

    /// Applies positive finite `raw_damage` to a single combatant with elemental multipliers,
    /// shield absorption/overflow, Slag amplification, critical multiplier, and kill handling.
    fn apply_damage_to_combatant(
        target: &mut SanctuaryRangeCombatant,
        raw_damage: f64,
        element: DamageElement,
        is_critical: bool,
        is_dot: bool,
        hit_world_pos: Option<[f64; 3]>,
    ) -> Option<(CombatDamageEvent, Option<RangeKillEvent>)> {
        if !target.alive || !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let fallback_hp = if target.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        target.max_hp = sanitize_positive_f64(target.max_hp, fallback_hp);
        if !target.hp.is_finite() {
            target.hp = target.max_hp;
        }
        target.max_shield = sanitize_non_negative_f64(target.max_shield, 0.0);
        if !target.shield.is_finite() || target.max_shield <= 0.0 {
            target.shield = 0.0;
        } else {
            target.shield = target.shield.clamp(0.0, target.max_shield);
        }

        let effective_crit = !is_dot
            && (is_critical || hit_world_pos.is_some_and(|pos| is_headshot_hit(target, pos)));
        let crit_mult = if effective_crit {
            CRITICAL_HIT_MULTIPLIER
        } else {
            1.0
        };
        let slag_mult = if element != DamageElement::Slag && target.is_slagged() {
            SLAG_DAMAGE_MULTIPLIER
        } else {
            1.0
        };
        let base_damage = raw_damage * crit_mult * slag_mult;
        if !base_damage.is_finite() || base_damage <= 0.0 {
            return None;
        }

        let saved_hp = target.hp;
        let saved_shield = target.shield;

        let mut total_applied = 0.0_f64;
        let mut shield_broken = false;
        let mut remaining_base = base_damage;

        if target.max_shield > 0.0 && target.shield > 0.0 {
            let shield_mult = element.multiplier_vs_shield();
            let shield_potential = remaining_base * shield_mult;
            if !shield_potential.is_finite() || shield_potential >= target.shield {
                let absorbed = target.shield;
                if !target.invulnerable {
                    target.shield = 0.0;
                    shield_broken = true;
                }
                total_applied += absorbed;
                let consumed_base = absorbed / shield_mult;
                remaining_base = (remaining_base - consumed_base).max(0.0);
            } else {
                if !target.invulnerable {
                    target.shield = (target.shield - shield_potential).max(0.0);
                }
                total_applied += shield_potential;
                remaining_base = 0.0;
            }
        }

        if remaining_base > 0.0 {
            let hp_surface =
                if target.max_shield > 0.0 && target.armor_kind == EnemyArmorKind::Shielded {
                    EnemyArmorKind::Flesh
                } else {
                    target.armor_kind
                };
            let hp_mult = element.multiplier_vs_armor_kind(hp_surface);
            let hp_damage = remaining_base * hp_mult;
            if hp_damage.is_finite() && hp_damage > 0.0 {
                if !target.invulnerable {
                    target.hp = (target.hp - hp_damage).max(0.0);
                }
                total_applied += hp_damage;
            } else if !hp_damage.is_finite() {
                total_applied += target.hp;
                if !target.invulnerable {
                    target.hp = 0.0;
                }
            }
        }

        if target.invulnerable {
            target.hp = saved_hp;
            target.shield = saved_shield;
        } else if target.max_shield > 0.0 {
            target.shield_delay_remaining_sec = sanitize_non_negative_f32(
                target.shield_recharge_delay_sec,
                DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
            );
        }

        target.hits_registered = target.hits_registered.saturating_add(1);
        if total_applied.is_finite() && total_applied > 0.0 {
            let next_total = sanitize_non_negative_f64(target.total_damage_taken, 0.0) + total_applied;
            if next_total.is_finite() {
                target.total_damage_taken = next_total;
            }
        }

        let was_slagged_before = target.is_slagged();
        let killed = !target.invulnerable && target.hp <= 0.0;
        let kill_event = if killed {
            target.alive = false;
            target.hp = 0.0;
            target.shield = 0.0;
            target.clear_active_effects();
            target.behavior_phase = EnemyBehaviorPhase::Dying;
            target.phase_elapsed_s = 0.0;
            target.death_elapsed_s = 0.0;
            target.respawn_remaining_sec = target
                .respawn_delay_sec
                .filter(|d| d.is_finite() && *d > 0.0)
                .map_or(0.0, |d| d.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
            let spawn_loot_drop = !target.loot_dropped;
            target.loot_dropped = true;
            Some(RangeKillEvent {
                path: target.id.clone(),
                name: target.name.clone(),
                location: target.location,
                was_fire: element == DamageElement::Fire,
                spawn_loot_drop,
                killing_element: element,
                was_slagged_at_death: was_slagged_before,
            })
        } else {
            if effective_crit {
                target.stagger_sec = target
                    .stagger_sec
                    .max(DEFAULT_HEADSHOT_STAGGER_SEC)
                    .min(MAX_DOT_DURATION_SEC);
                if !target.phaselocked {
                    target.behavior_phase = EnemyBehaviorPhase::Staggered;
                    target.phase_elapsed_s = 0.0;
                    target.chase_velocity = [0.0; 3];
                    target.strike_damage_delivered = false;
                }
            }
            None
        };

        let loc = sanitize_v3(target.location, DEFAULT_RANGE_CENTER);
        let half_h = sanitize_positive_f64(
            target.capsule_half_height_uu,
            DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
        );
        let default_pos = [loc[0], loc[1], loc[2] + half_h * 0.5];
        let event_pos = match hit_world_pos {
            Some(pos) if all_finite_v3(pos) => v3_to_f32(pos),
            _ => v3_to_f32(default_pos),
        };

        let dmg_event = CombatDamageEvent {
            target_id: target.id.clone(),
            world_pos: event_pos,
            amount: clamp_f64_to_non_negative_f32(total_applied),
            element,
            is_critical: effective_crit,
            is_dot,
            killed,
            shield_broken,
            age_sec: 0.0,
        };

        Some((dmg_event, kill_event))
    }

    /// Steps active DoTs, shield recharge, stagger decay, floating damage event decay, bounded
    /// enemy locomotion, and hostile attack cadence by `dt` seconds (`UNVERIFIED` host stand-in).
    ///
    /// - Non-finite or non-positive `dt`, or non-finite `player_loc`, are ignored safely.
    /// - Existing floating [`CombatDamageEvent`]s age, rise smoothly in Z, and expire at
    ///   [`DAMAGE_EVENT_LIFETIME_SEC`] (`1.1 s`).
    /// - Active Burn / Electrocute / Corrode DoTs tick every [`DOT_TICK_INTERVAL_SEC`] (`0.333 s`),
    ///   emitting periodic [`CombatDamageEvent`]s and cleanly killing targets when HP reaches `0`.
    /// - Shield recharge delay & rate advance when `max_shield > 0.0` and no damage occurred on the
    ///   step.
    /// - Staggered or Phaselocked combatants pause locomotion and attack windup.
    /// - Alive hostile combatants face `player_loc`, move within their finite tether radius
    ///   according to [`EnemyAiBehavior`], and tick `attack_cooldown_sec` while `player_alive` and
    ///   within `attack_range_uu`, emitting finite positive [`RangeHostileAttack`] events.
    pub fn step(
        &mut self,
        dt: f32,
        player_loc: [f64; 3],
        player_alive: bool,
    ) -> Vec<RangeHostileAttack> {
        if !dt.is_finite() || dt <= 0.0 || !all_finite_v3(player_loc) {
            return Vec::new();
        }
        let step_dt = dt.min(MAX_COMBAT_STEP_DT_SEC);

        // 1. Decay & float existing damage events upward in Z.
        for ev in &mut self.recent_damage_events {
            if ev.age_sec.is_finite() {
                ev.age_sec += step_dt;
            } else {
                ev.age_sec = DAMAGE_EVENT_LIFETIME_SEC;
            }
            if ev.world_pos[2].is_finite() {
                ev.world_pos[2] += DAMAGE_EVENT_RISE_SPEED_UU_PER_SEC * step_dt;
            }
        }
        self.recent_damage_events
            .retain(|ev| ev.age_sec.is_finite() && ev.age_sec < DAMAGE_EVENT_LIFETIME_SEC);

        let mut attacks = Vec::new();
        let mut new_damage_events = Vec::new();
        let mut new_kill_events = Vec::new();
        let mut state_mutated = false;
        let mut new_respawns = 0u32;
        let mut new_dot_hits = 0u64;

        for c in &mut self.combatants {
            if !all_finite_v3(c.location) {
                continue;
            }
            if !c.alive {
                c.chase_velocity = [0.0; 3];
                if c.behavior_phase == EnemyBehaviorPhase::Dying {
                    let dur = sanitize_positive_f32(
                        c.death_duration_sec,
                        DEFAULT_DEATH_ANIM_DURATION_SEC,
                    );
                    let prev = sanitize_non_negative_f32(c.death_elapsed_s, 0.0);
                    let next = prev + step_dt;
                    c.death_elapsed_s = next;
                    c.phase_elapsed_s = next;
                    if next >= dur {
                        c.behavior_phase = EnemyBehaviorPhase::Dead;
                        state_mutated = true;
                    }
                }
                if let Some(delay) = c.respawn_delay_sec.filter(|d| d.is_finite() && *d > 0.0) {
                    let rem = if c.respawn_remaining_sec.is_finite() && c.respawn_remaining_sec > 0.0 {
                        (c.respawn_remaining_sec - step_dt).max(0.0)
                    } else if c.respawn_remaining_sec.is_finite() {
                        0.0
                    } else {
                        delay.min(MAX_RANGE_DUMMY_RESPAWN_SEC)
                    };
                    c.respawn_remaining_sec = rem;
                    if rem <= 0.0 {
                        c.reset_for_respawn();
                        new_respawns = new_respawns.saturating_add(1);
                        state_mutated = true;
                    }
                }
                continue;
            }

            // 2. Tick active elemental DoTs (Burn, Electrocute, Corrode) even while Phaselocked.
            let mut took_dot_damage = false;
            let dot_channels = [
                DamageElement::Fire,
                DamageElement::Shock,
                DamageElement::Corrosive,
            ];
            for elem in dot_channels {
                if !c.alive {
                    break;
                }
                let dot_slot = match elem {
                    DamageElement::Fire => &mut c.burn_dot,
                    DamageElement::Shock => &mut c.electrocute_dot,
                    DamageElement::Corrosive => &mut c.corrode_dot,
                    _ => continue,
                };
                if !dot_slot.is_active() {
                    *dot_slot = ActiveElementalDot::default();
                    continue;
                }
                let clean = dot_slot.sanitized();
                *dot_slot = clean;
                dot_slot.tick_accum_sec += step_dt;
                dot_slot.remaining_sec = (dot_slot.remaining_sec - step_dt).max(0.0);

                let mut ticks = 0u32;
                while dot_slot.tick_accum_sec >= DOT_TICK_INTERVAL_SEC && ticks < 4 {
                    dot_slot.tick_accum_sec -= DOT_TICK_INTERVAL_SEC;
                    ticks += 1;
                }
                let dps = dot_slot.dps;
                if dot_slot.remaining_sec <= 0.0 {
                    *dot_slot = ActiveElementalDot::default();
                }

                for _ in 0..ticks {
                    if !c.alive {
                        break;
                    }
                    let raw_tick = dps * f64::from(DOT_TICK_INTERVAL_SEC);
                    if let Some((ev, kill_ev)) =
                        Self::apply_damage_to_combatant(c, raw_tick, elem, false, true, None)
                    {
                        took_dot_damage = true;
                        state_mutated = true;
                        new_dot_hits = new_dot_hits.saturating_add(1);
                        new_damage_events.push(ev);
                        if let Some(k) = kill_ev {
                            new_kill_events.push(k);
                        }
                    }
                }
            }

            if !c.alive {
                continue;
            }

            // 3. Decay Slag debuff after DoTs on this step have benefited from it.
            if c.slag_remaining_sec.is_finite() && c.slag_remaining_sec > 0.0 {
                c.slag_remaining_sec = (c.slag_remaining_sec - step_dt).max(0.0);
            } else {
                c.slag_remaining_sec = 0.0;
            }

            // 4. Advance enemy shield recharge when not damaged on this step.
            if !took_dot_damage
                && c.max_shield.is_finite()
                && c.max_shield > 0.0
                && c.shield.is_finite()
                && c.shield < c.max_shield
            {
                let rate = sanitize_non_negative_f64(
                    c.shield_recharge_rate,
                    DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
                );
                let delay_rem = sanitize_non_negative_f32(c.shield_delay_remaining_sec, 0.0);
                if delay_rem > 0.0 {
                    let consumed = step_dt.min(delay_rem);
                    c.shield_delay_remaining_sec = (delay_rem - consumed).max(0.0);
                    let recharge_dt = step_dt - consumed;
                    if recharge_dt > 0.0 && rate > 0.0 {
                        let next_shield =
                            (c.shield + rate * f64::from(recharge_dt)).min(c.max_shield);
                        if next_shield.is_finite() && next_shield > c.shield {
                            c.shield = next_shield;
                            state_mutated = true;
                        }
                    }
                } else if rate > 0.0 {
                    let next_shield = (c.shield + rate * f64::from(step_dt)).min(c.max_shield);
                    if next_shield.is_finite() && next_shield > c.shield {
                        c.shield = next_shield;
                        state_mutated = true;
                    }
                }
            }

            // 5. Decay headshot hit-react stagger; pause locomotion and windup while staggered.
            let staggered_this_step = if c.stagger_sec.is_finite() && c.stagger_sec > 0.0 {
                c.stagger_sec = (c.stagger_sec - step_dt).max(0.0);
                true
            } else {
                c.stagger_sec = 0.0;
                false
            };

            // 6. Phaselock pauses locomotion and hostile attacks completely (and suspends combat phases).
            if c.phaselocked {
                c.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                c.chase_velocity = [0.0; 3];
                c.strike_damage_delivered = false;
                continue;
            }

            if staggered_this_step {
                c.chase_velocity = [0.0; 3];
                c.strike_damage_delivered = false;
                if c.stagger_sec > 0.0 {
                    c.behavior_phase = EnemyBehaviorPhase::Staggered;
                    c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                } else {
                    c.behavior_phase = EnemyBehaviorPhase::Idle;
                    c.phase_elapsed_s = 0.0;
                }
                continue;
            }

            if !c.hostile && c.ai_behavior == EnemyAiBehavior::StationaryDummy {
                c.behavior_phase = EnemyBehaviorPhase::Idle;
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                c.chase_velocity = [0.0; 3];
                continue;
            }

            // Decay Bullymong leap and rock-throw cooldown timers while active.
            if c.leap_cooldown_sec.is_finite() && c.leap_cooldown_sec > 0.0 {
                c.leap_cooldown_sec = (c.leap_cooldown_sec - step_dt).max(0.0);
            } else {
                c.leap_cooldown_sec = 0.0;
            }
            if c.throw_rock_cooldown_sec.is_finite() && c.throw_rock_cooldown_sec > 0.0 {
                c.throw_rock_cooldown_sec = (c.throw_rock_cooldown_sec - step_dt).max(0.0);
            } else {
                c.throw_rock_cooldown_sec = 0.0;
            }

            // 6b. Dynamic enemy combat phase state machine (aggro -> chase -> melee windup/strike,
            //     Bullymong leap & rock throw with cooldowns; UNVERIFIED host stand-in).
            if c.hostile && c.can_attack && c.melee_combat_ai {
                let Some(dist) = distance_v3(c.location, player_loc) else {
                    c.chase_velocity = [0.0; 3];
                    continue;
                };
                let dx = player_loc[0] - c.location[0];
                let dy = player_loc[1] - c.location[1];
                let horiz_sq = dx * dx + dy * dy;
                let horiz = if horiz_sq.is_finite() && horiz_sq > 0.0 {
                    sqrt_f64(horiz_sq)
                } else {
                    0.0
                };
                let aggro_radius = sanitize_non_negative_f64(
                    c.aggro_radius_uu,
                    DEFAULT_AI_AGGRO_RADIUS_UU,
                );
                if !player_alive || dist > aggro_radius {
                    if c.behavior_phase != EnemyBehaviorPhase::Idle {
                        c.behavior_phase = EnemyBehaviorPhase::Idle;
                        c.phase_elapsed_s = 0.0;
                    } else {
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                    }
                    c.chase_velocity = [0.0; 3];
                    c.strike_damage_delivered = false;
                    continue;
                }

                // Face player horizontally while aggroed.
                if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                    let yaw = atan2_f64(dy, dx) as f32;
                    if yaw.is_finite() {
                        c.yaw_rad = yaw;
                    }
                }

                let melee_range =
                    sanitize_positive_f64(c.melee_range_uu, DEFAULT_MELEE_RANGE_UU);
                let windup_dur =
                    sanitize_positive_f32(c.melee_windup_sec, DEFAULT_MELEE_WINDUP_SEC);
                let strike_dur =
                    sanitize_positive_f32(c.melee_strike_sec, DEFAULT_MELEE_STRIKE_SEC);
                let interval = sanitize_positive_f32(
                    c.attack_interval_sec,
                    DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
                );
                let leap_cd_interval = sanitize_positive_f32(
                    c.leap_cooldown_interval_sec,
                    DEFAULT_LEAP_COOLDOWN_SEC,
                );
                let throw_cd_interval = sanitize_positive_f32(
                    c.throw_rock_cooldown_interval_sec,
                    DEFAULT_THROW_ROCK_COOLDOWN_SEC,
                );

                match c.behavior_phase {
                    EnemyBehaviorPhase::MeleeWindup => {
                        c.chase_velocity = [0.0; 3];
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if c.phase_elapsed_s >= windup_dur {
                            c.behavior_phase = EnemyBehaviorPhase::MeleeStrike;
                            c.phase_elapsed_s = 0.0;
                            c.strike_damage_delivered = false;
                            state_mutated = true;
                        }
                    }
                    EnemyBehaviorPhase::MeleeStrike => {
                        c.chase_velocity = [0.0; 3];
                        if !c.strike_damage_delivered {
                            c.strike_damage_delivered = true;
                            if horiz <= melee_range * 1.25
                                && c.attack_damage.is_finite()
                                && c.attack_damage > 0.0
                            {
                                attacks.push(RangeHostileAttack {
                                    source_id: c.id.clone(),
                                    source_name: c.name.clone(),
                                    damage: c.attack_damage,
                                });
                            }
                        }
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if c.phase_elapsed_s >= strike_dur {
                            c.attack_cooldown_sec = interval;
                            c.strike_damage_delivered = false;
                            c.behavior_phase = if horiz > melee_range {
                                EnemyBehaviorPhase::Chasing
                            } else {
                                EnemyBehaviorPhase::Idle
                            };
                            c.phase_elapsed_s = 0.0;
                            state_mutated = true;
                        }
                    }
                    EnemyBehaviorPhase::Leaping => {
                        let leap_speed = sanitize_non_negative_f64(
                            c.move_speed_uu_per_sec,
                            DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC,
                        )
                        .max(DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC)
                            * 1.8;
                        let prev_x = c.location[0];
                        let prev_y = c.location[1];
                        if horiz > DEFAULT_RUSHER_STANDOFF_UU && horiz > 1.0e-6 {
                            let step_dist =
                                (leap_speed * f64::from(step_dt)).min(horiz - DEFAULT_RUSHER_STANDOFF_UU);
                            let mut nx = c.location[0] + (dx / horiz) * step_dist;
                            let mut ny = c.location[1] + (dy / horiz) * step_dist;
                            let tether = sanitize_non_negative_f64(c.tether_radius_uu, 0.0);
                            if tether > 0.0 {
                                let spawn_loc = sanitize_v3(c.spawn_location, c.location);
                                let ox = nx - spawn_loc[0];
                                let oy = ny - spawn_loc[1];
                                let off_sq = ox * ox + oy * oy;
                                if off_sq.is_finite() && off_sq > tether * tether {
                                    let off = sqrt_f64(off_sq);
                                    if off > 1.0e-9 {
                                        let scale = tether / off;
                                        nx = spawn_loc[0] + ox * scale;
                                        ny = spawn_loc[1] + oy * scale;
                                    }
                                }
                            }
                            if nx.is_finite() && ny.is_finite() {
                                c.location[0] = nx;
                                c.location[1] = ny;
                            }
                        }
                        let inv_dt = 1.0 / f64::from(step_dt);
                        c.chase_velocity = [
                            (c.location[0] - prev_x) * inv_dt,
                            (c.location[1] - prev_y) * inv_dt,
                            0.0,
                        ];
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if c.phase_elapsed_s >= DEFAULT_LEAP_DURATION_SEC {
                            let post_dx = player_loc[0] - c.location[0];
                            let post_dy = player_loc[1] - c.location[1];
                            let post_h = sqrt_f64((post_dx * post_dx + post_dy * post_dy).max(0.0));
                            if !c.strike_damage_delivered
                                && post_h <= melee_range + 200.0
                                && c.attack_damage.is_finite()
                                && c.attack_damage > 0.0
                            {
                                attacks.push(RangeHostileAttack {
                                    source_id: c.id.clone(),
                                    source_name: c.name.clone(),
                                    damage: c.attack_damage,
                                });
                            }
                            c.strike_damage_delivered = false;
                            c.leap_cooldown_sec = leap_cd_interval;
                            c.chase_velocity = [0.0; 3];
                            c.behavior_phase = EnemyBehaviorPhase::Chasing;
                            c.phase_elapsed_s = 0.0;
                            state_mutated = true;
                        }
                    }
                    EnemyBehaviorPhase::ThrowingRock => {
                        c.chase_velocity = [0.0; 3];
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if !c.strike_damage_delivered
                            && c.phase_elapsed_s >= DEFAULT_THROW_ROCK_RELEASE_SEC
                        {
                            c.strike_damage_delivered = true;
                            if dist <= BULLYMONG_THROW_MAX_RANGE_UU
                                && c.attack_damage.is_finite()
                                && c.attack_damage > 0.0
                            {
                                attacks.push(RangeHostileAttack {
                                    source_id: c.id.clone(),
                                    source_name: c.name.clone(),
                                    damage: c.attack_damage,
                                });
                            }
                        }
                        if c.phase_elapsed_s >= DEFAULT_THROW_ROCK_DURATION_SEC {
                            c.strike_damage_delivered = false;
                            c.throw_rock_cooldown_sec = throw_cd_interval;
                            c.behavior_phase = EnemyBehaviorPhase::Chasing;
                            c.phase_elapsed_s = 0.0;
                            state_mutated = true;
                        }
                    }
                    _ => {
                        if !c.attack_cooldown_sec.is_finite() {
                            c.attack_cooldown_sec = 0.0;
                        }
                        c.attack_cooldown_sec = (c.attack_cooldown_sec - step_dt).max(0.0);

                        if horiz <= melee_range {
                            c.chase_velocity = [0.0; 3];
                            if c.attack_cooldown_sec <= 0.0 {
                                c.behavior_phase = EnemyBehaviorPhase::MeleeWindup;
                                c.phase_elapsed_s = 0.0;
                                c.strike_damage_delivered = false;
                                state_mutated = true;
                            } else if c.behavior_phase != EnemyBehaviorPhase::Idle {
                                c.behavior_phase = EnemyBehaviorPhase::Idle;
                                c.phase_elapsed_s = 0.0;
                            } else {
                                c.phase_elapsed_s =
                                    sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                            }
                        } else if c.can_leap
                            && c.leap_cooldown_sec <= 0.0
                            && (BULLYMONG_LEAP_MIN_RANGE_UU..=BULLYMONG_LEAP_MAX_RANGE_UU)
                                .contains(&horiz)
                        {
                            c.behavior_phase = EnemyBehaviorPhase::Leaping;
                            c.phase_elapsed_s = 0.0;
                            c.strike_damage_delivered = false;
                            state_mutated = true;
                        } else if c.can_throw_rock
                            && c.throw_rock_cooldown_sec <= 0.0
                            && (BULLYMONG_THROW_MIN_RANGE_UU..=BULLYMONG_THROW_MAX_RANGE_UU)
                                .contains(&horiz)
                        {
                            c.behavior_phase = EnemyBehaviorPhase::ThrowingRock;
                            c.phase_elapsed_s = 0.0;
                            c.strike_damage_delivered = false;
                            c.chase_velocity = [0.0; 3];
                            state_mutated = true;
                        } else {
                            let speed = sanitize_non_negative_f64(
                                c.move_speed_uu_per_sec,
                                DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC,
                            );
                            let prev_x = c.location[0];
                            let prev_y = c.location[1];
                            if speed > 0.0 && horiz > DEFAULT_RUSHER_STANDOFF_UU && horiz > 1.0e-6 {
                                let step_dist = (speed * f64::from(step_dt))
                                    .min(horiz - DEFAULT_RUSHER_STANDOFF_UU);
                                let mut nx = c.location[0] + (dx / horiz) * step_dist;
                                let mut ny = c.location[1] + (dy / horiz) * step_dist;
                                let tether = sanitize_non_negative_f64(c.tether_radius_uu, 0.0);
                                if tether > 0.0 {
                                    let spawn_loc = sanitize_v3(c.spawn_location, c.location);
                                    let ox = nx - spawn_loc[0];
                                    let oy = ny - spawn_loc[1];
                                    let off_sq = ox * ox + oy * oy;
                                    if off_sq.is_finite() && off_sq > tether * tether {
                                        let off = sqrt_f64(off_sq);
                                        if off > 1.0e-9 {
                                            let scale = tether / off;
                                            nx = spawn_loc[0] + ox * scale;
                                            ny = spawn_loc[1] + oy * scale;
                                        }
                                    }
                                }
                                if nx.is_finite() && ny.is_finite() {
                                    c.location[0] = nx;
                                    c.location[1] = ny;
                                }
                            }
                            let inv_dt = 1.0 / f64::from(step_dt);
                            c.chase_velocity = [
                                (c.location[0] - prev_x) * inv_dt,
                                (c.location[1] - prev_y) * inv_dt,
                                0.0,
                            ];
                            if c.behavior_phase != EnemyBehaviorPhase::Chasing {
                                c.behavior_phase = EnemyBehaviorPhase::Chasing;
                                c.phase_elapsed_s = 0.0;
                            } else {
                                c.phase_elapsed_s =
                                    sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                            }
                        }
                    }
                }
                continue;
            }

            // 7. Bounded patrol / strafe / chase locomotion when engaged and not staggered (legacy ranged cadence).
            let prev_loc = c.location;
            if player_alive && c.ai_behavior != EnemyAiBehavior::StationaryDummy {
                let speed = sanitize_non_negative_f64(c.move_speed_uu_per_sec, 0.0);
                let tether = sanitize_non_negative_f64(c.tether_radius_uu, 0.0);
                let spawn_loc = sanitize_v3(c.spawn_location, c.location);
                let eng_range = if c.hostile {
                    sanitize_positive_f64(c.attack_range_uu, DEFAULT_SKIRMISHER_ATTACK_RANGE_UU)
                } else {
                    DEFAULT_SKIRMISHER_ATTACK_RANGE_UU
                };
                if speed > 0.0
                    && tether > 0.0
                    && distance_v3(c.location, player_loc).is_some_and(|d| d <= eng_range)
                {
                    let to_px = player_loc[0] - c.location[0];
                    let to_py = player_loc[1] - c.location[1];
                    let horiz_sq = to_px * to_px + to_py * to_py;
                    if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                        let horiz = sqrt_f64(horiz_sq);
                        let dir_x = to_px / horiz;
                        let dir_y = to_py / horiz;
                        let step_dist = speed * f64::from(step_dt);
                        let (move_x, move_y) = match c.ai_behavior {
                            EnemyAiBehavior::StationaryDummy => (0.0, 0.0),
                            EnemyAiBehavior::SkirmisherStrafe => {
                                let phase = if c.ai_phase_sec.is_finite() {
                                    c.ai_phase_sec
                                } else {
                                    0.0
                                };
                                let osc = cos_f64(f64::from(phase) * STRAFE_OSCILLATION_RAD_PER_SEC);
                                c.ai_phase_sec = phase + step_dt;
                                // Tangent perpendicular to line-of-sight: (-dir_y, dir_x).
                                (-dir_y * step_dist * osc, dir_x * step_dist * osc)
                            }
                            EnemyAiBehavior::RusherChase => {
                                if horiz > DEFAULT_RUSHER_STANDOFF_UU {
                                    let adv = step_dist.min(horiz - DEFAULT_RUSHER_STANDOFF_UU);
                                    (dir_x * adv, dir_y * adv)
                                } else {
                                    (0.0, 0.0)
                                }
                            }
                            EnemyAiBehavior::Patrol => {
                                let phase = if c.ai_phase_sec.is_finite() {
                                    c.ai_phase_sec
                                } else {
                                    0.0
                                };
                                let next_phase = phase + step_dt;
                                c.ai_phase_sec = next_phase;
                                let angle =
                                    f64::from(next_phase) * PATROL_OSCILLATION_RAD_PER_SEC;
                                let patrol_r = tether * 0.75;
                                let desired_x = spawn_loc[0] + cos_f64(angle) * patrol_r;
                                let desired_y = spawn_loc[1] + sin_f64(angle) * patrol_r;
                                let pdx = desired_x - c.location[0];
                                let pdy = desired_y - c.location[1];
                                let pdist_sq = pdx * pdx + pdy * pdy;
                                if pdist_sq.is_finite() && pdist_sq > 1.0e-8 {
                                    let pdist = sqrt_f64(pdist_sq);
                                    let adv = step_dist.min(pdist);
                                    (pdx / pdist * adv, pdy / pdist * adv)
                                } else {
                                    (0.0, 0.0)
                                }
                            }
                        };
                        let mut nx = c.location[0] + move_x;
                        let mut ny = c.location[1] + move_y;
                        if nx.is_finite() && ny.is_finite() {
                            let ox = nx - spawn_loc[0];
                            let oy = ny - spawn_loc[1];
                            let off_sq = ox * ox + oy * oy;
                            if off_sq.is_finite() && off_sq > tether * tether {
                                let off = sqrt_f64(off_sq);
                                if off > 1.0e-9 {
                                    let scale = tether / off;
                                    nx = spawn_loc[0] + ox * scale;
                                    ny = spawn_loc[1] + oy * scale;
                                }
                            }
                            if nx.is_finite() && ny.is_finite() {
                                c.location[0] = nx;
                                c.location[1] = ny;
                            }
                        }
                    }
                }
            }

            let inv_dt = 1.0 / f64::from(step_dt);
            let moved_vx = (c.location[0] - prev_loc[0]) * inv_dt;
            let moved_vy = (c.location[1] - prev_loc[1]) * inv_dt;
            c.chase_velocity = [moved_vx, moved_vy, 0.0];
            let next_legacy_phase = if moved_vx * moved_vx + moved_vy * moved_vy > 1.0e-4 {
                EnemyBehaviorPhase::Chasing
            } else {
                EnemyBehaviorPhase::Idle
            };
            if c.behavior_phase != next_legacy_phase {
                c.behavior_phase = next_legacy_phase;
                c.phase_elapsed_s = 0.0;
            } else {
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
            }

            if !c.hostile || !c.can_attack {
                continue;
            }

            // 8. Face player_loc horizontally.
            let dx = player_loc[0] - c.location[0];
            let dy = player_loc[1] - c.location[1];
            let horiz_sq = dx * dx + dy * dy;
            if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                let yaw = atan2_f64(dy, dx) as f32;
                if yaw.is_finite() {
                    c.yaw_rad = yaw;
                }
            }

            if !player_alive {
                continue;
            }

            let Some(dist) = distance_v3(c.location, player_loc) else {
                continue;
            };
            let range = sanitize_positive_f64(c.attack_range_uu, 0.0);
            if dist > range {
                continue;
            }

            let interval = sanitize_positive_f32(
                c.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
            if !c.attack_cooldown_sec.is_finite() {
                c.attack_cooldown_sec = interval;
            }
            c.attack_cooldown_sec -= step_dt;
            if c.attack_cooldown_sec <= 0.0 {
                c.attack_cooldown_sec = interval;
                if c.attack_damage.is_finite() && c.attack_damage > 0.0 {
                    attacks.push(RangeHostileAttack {
                        source_id: c.id.clone(),
                        source_name: c.name.clone(),
                        damage: c.attack_damage,
                    });
                }
            }
        }

        for ev in new_damage_events {
            self.push_damage_event(ev);
        }
        for k in new_kill_events {
            self.push_pending_kill_event(k);
        }
        self.total_hits_registered = self.total_hits_registered.saturating_add(new_dot_hits);
        self.total_respawns = self.total_respawns.saturating_add(new_respawns);
        if state_mutated {
            self.bump_revision();
        }

        attacks
    }

    /// Applies elemental damage with shield absorption, elemental effectiveness multipliers,
    /// Slag amplification, critical / headshot detection + stagger, and deterministic status-effect
    /// proc application (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_elemental_damage(
        &mut self,
        actor_id: &str,
        raw_damage: f64,
        element: DamageElement,
        is_critical: bool,
        status_dps: f64,
        status_chance: f32,
        hit_world_pos: Option<[f64; 3]>,
    ) -> Option<CombatDamageEvent> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let idx = self
            .combatants
            .iter()
            .position(|c| c.alive && c.id == actor_id)?;

        let (dmg_event, kill_event) = Self::apply_damage_to_combatant(
            &mut self.combatants[idx],
            raw_damage,
            element,
            is_critical,
            false,
            hit_world_pos,
        )?;

        if !dmg_event.killed && self.roll_status_proc(status_chance) {
            let target = &mut self.combatants[idx];
            match element {
                DamageElement::Fire => {
                    target
                        .burn_dot
                        .apply_or_refresh(status_dps, DEFAULT_BURN_DURATION_SEC);
                }
                DamageElement::Shock => {
                    target
                        .electrocute_dot
                        .apply_or_refresh(status_dps, DEFAULT_ELECTROCUTE_DURATION_SEC);
                }
                DamageElement::Corrosive => {
                    target
                        .corrode_dot
                        .apply_or_refresh(status_dps, DEFAULT_CORRODE_DURATION_SEC);
                }
                DamageElement::Slag => {
                    target.slag_remaining_sec = target
                        .slag_remaining_sec
                        .max(DEFAULT_SLAG_DURATION_SEC)
                        .min(MAX_DOT_DURATION_SEC);
                }
                DamageElement::Kinetic | DamageElement::Explosive => {}
            }
        }

        if let Some(kill_ev) = kill_event {
            self.push_pending_kill_event(kill_ev);
        }
        self.total_hits_registered = self.total_hits_registered.saturating_add(1);
        self.push_damage_event(dmg_event.clone());
        self.bump_revision();
        Some(dmg_event)
    }

    /// Traces a 3D firing ray `(origin, direction)` up to `max_range_uu` against all alive
    /// (`can_take_hits()`) range combatants' vertical capsules, registering the nearest hit with
    /// automatic headshot critical detection, elemental effectiveness, and status-effect procs
    /// (`UNVERIFIED` host stand-in).
    ///
    /// Rejects non-finite vectors, zero-length directions, and non-positive ranges/damage cleanly.
    #[allow(clippy::too_many_arguments)]
    pub fn register_ray_hit(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        max_range_uu: f64,
        raw_damage: f64,
        element: DamageElement,
        status_dps: f64,
        status_chance: f32,
    ) -> Option<RangeHitRegistration> {
        if !all_finite_v3(origin)
            || !all_finite_v3(direction)
            || !max_range_uu.is_finite()
            || max_range_uu <= 0.0
            || !raw_damage.is_finite()
            || raw_damage <= 0.0
        {
            return None;
        }
        let dir_sq = direction[0] * direction[0]
            + direction[1] * direction[1]
            + direction[2] * direction[2];
        if !dir_sq.is_finite() || dir_sq <= 1.0e-12 {
            return None;
        }
        let dir_len = sqrt_f64(dir_sq);
        let dir = [
            direction[0] / dir_len,
            direction[1] / dir_len,
            direction[2] / dir_len,
        ];

        let mut best: Option<(usize, f64, [f64; 3])> = None;
        for (idx, c) in self.combatants.iter().enumerate() {
            if !c.can_take_hits() || !all_finite_v3(c.location) {
                continue;
            }
            if let Some((t, hit_pos)) = ray_intersect_combatant_capsule(origin, dir, max_range_uu, c)
                && best.is_none_or(|(_, best_t, _)| t < best_t)
            {
                best = Some((idx, t, hit_pos));
            }
        }

        let (idx, distance_uu, hit_world_pos) = best?;
        let target_id = self.combatants[idx].id.clone();
        let is_headshot = is_headshot_hit(&self.combatants[idx], hit_world_pos);
        let kills_before = self.pending_kill_events.len();
        let damage_event = self.apply_elemental_damage(
            &target_id,
            raw_damage,
            element,
            is_headshot,
            status_dps,
            status_chance,
            Some(hit_world_pos),
        )?;
        let kill_event = if damage_event.killed && self.pending_kill_events.len() > kills_before {
            self.pending_kill_events
                .iter()
                .rposition(|k| k.path == target_id)
                .map(|pos| self.pending_kill_events[pos].clone())
        } else {
            None
        };

        Some(RangeHitRegistration {
            target_id,
            distance_uu,
            hit_world_pos,
            is_headshot,
            damage_event,
            kill_event,
        })
    }

    /// Applies non-critical [`DamageElement::Kinetic`] damage to an alive combatant by `actor_id`
    /// (`UNVERIFIED` host stand-in).
    pub fn apply_damage(&mut self, actor_id: &str, raw_damage: f64) -> Option<CombatDamageEvent> {
        self.apply_elemental_damage(
            actor_id,
            raw_damage,
            DamageElement::Kinetic,
            false,
            0.0,
            0.0,
            None,
        )
    }

    /// Applies positive finite `damage` to an alive combatant matching `path` (`id`).
    ///
    /// Delegates to [`Self::apply_elemental_damage`] with [`DamageElement::Kinetic`] and
    /// `is_critical = false` so existing callers preserve exact HP subtraction semantics, while
    /// preserving `was_fire` on the returned [`RangeKillEvent`] when HP crosses `<= 0.0` (setting
    /// `spawn_loot_drop = true` once per life and marking `loot_dropped = true`).
    pub fn apply_damage_by_path(
        &mut self,
        path: &str,
        damage: f64,
        was_fire: bool,
    ) -> Option<RangeKillEvent> {
        let ev = self.apply_elemental_damage(
            path,
            damage,
            DamageElement::Kinetic,
            false,
            0.0,
            0.0,
            None,
        )?;
        if !ev.killed {
            return None;
        }
        // Pop the matching pending kill event so legacy callers receive it directly without duplication.
        let mut kill_ev = self
            .pending_kill_events
            .iter()
            .rposition(|k| k.path == path)
            .map(|i| self.pending_kill_events.remove(i))?;
        kill_ev.was_fire = was_fire;
        if was_fire {
            kill_ev.killing_element = DamageElement::Fire;
        }
        Some(kill_ev)
    }

    /// Emits [`WorldPawnSnapshot`]s for every tracked combatant (`PawnRole::Enemy`,
    /// `PawnPoseState::Alive` / `Dead`) so `PawnLayer` and `HostTargetRegistry` can render and hit
    /// them cleanly in 3D.
    pub fn to_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        self.combatants
            .iter()
            .map(SanctuaryRangeCombatant::to_pawn_snapshot)
            .collect()
    }

    /// Emits [`WorldPawnSnapshot`]s carrying each combatant's resolved [`EnemyAnimClipKind`] and
    /// clip playback time for skeletal combat animation (`UNVERIFIED` host mapping).
    pub fn to_animated_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        self.combatants
            .iter()
            .map(SanctuaryRangeCombatant::to_animated_pawn_snapshot)
            .collect()
    }

    /// Emits `(path, hp, max_hp)` rows matching `HostTargetRegistry::sync_from_vm_snapshots` and
    /// HUD enemy health-bar readouts.
    pub fn pawn_health_table(&self) -> Vec<(String, f32, f32)> {
        self.combatants
            .iter()
            .map(|c| {
                let raw_max = sanitize_positive_f64(c.max_hp, 1.0) as f32;
                let max_hp = if raw_max.is_finite() && raw_max > 0.0 {
                    raw_max
                } else {
                    1.0
                };
                let hp = if c.alive && c.hp.is_finite() {
                    (c.hp.clamp(0.0, f64::from(max_hp))) as f32
                } else {
                    0.0
                };
                (c.id.clone(), hp, max_hp)
            })
            .collect()
    }

    /// Populates map-appropriate hostile outdoor enemy packs (or preserves/spawns the Sanctuary
    /// firing range for `Sanctuary_P`) positioned forward along `player_yaw_rad` with ground-relative
    /// Z and level scaling (`UNVERIFIED` host stand-in).
    ///
    /// Returns the number of combatants spawned (or live Sanctuary range combatants kept intact),
    /// or `0` if `player_pos` or `player_yaw_rad` is non-finite.
    pub fn spawn_map_encounters(
        &mut self,
        map_name: &str,
        player_pos: [f32; 3],
        player_yaw_rad: f32,
        player_level: u8,
    ) -> usize {
        if !all_finite_v3_f32(player_pos) || !player_yaw_rad.is_finite() {
            return 0;
        }
        let pack = MapEncounterPack::for_map(map_name);
        let fwd_x = cos_f64(f64::from(player_yaw_rad));
        let fwd_y = sin_f64(f64::from(player_yaw_rad));
        if !fwd_x.is_finite() || !fwd_y.is_finite() {
            return 0;
        }
        let right_x = -fwd_y;
        let right_y = fwd_x;

        if pack.is_sanctuary_range {
            if self.combatants.iter().any(|c| c.id == RANGE_TARGET_DUMMY_ID) {
                return self.combatants.iter().filter(|c| c.alive).count();
            }
            self.combatants.clear();
            self.recent_damage_events.clear();
            self.pending_kill_events.clear();
            let target_loc = [
                f64::from(player_pos[0]) + fwd_x * 600.0,
                f64::from(player_pos[1]) + fwd_y * 600.0,
                f64::from(player_pos[2]),
            ];
            return usize::from(self.spawn_target_dummy(target_loc));
        }

        self.combatants.clear();
        self.recent_damage_events.clear();
        self.pending_kill_events.clear();

        let base_lv = player_level.max(1);
        let mut spawned = 0usize;
        for spec in pack.enemies {
            let enemy_lv = if let Some((min_lv, max_lv)) = pack.level_range {
                let clamped = base_lv.clamp(min_lv, max_lv);
                clamped
                    .saturating_add_signed(spec.level_offset)
                    .clamp(min_lv, max_lv)
            } else {
                base_lv.saturating_add_signed(spec.level_offset).max(1)
            };
            let scale_lv = enemy_lv.clamp(1, MAX_ENCOUNTER_SCALE_LEVEL);
            let scale = pow_f64(
                ENCOUNTER_LEVEL_SCALE_BASE,
                f64::from(scale_lv.saturating_sub(1)),
            );
            let clean_scale = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };

            let loc = [
                f64::from(player_pos[0])
                    + fwd_x * f64::from(spec.forward_dist_uu)
                    + right_x * f64::from(spec.lateral_offset_uu),
                f64::from(player_pos[1])
                    + fwd_y * f64::from(spec.forward_dist_uu)
                    + right_y * f64::from(spec.lateral_offset_uu),
                f64::from(player_pos[2]) + f64::from(spec.z_offset_uu),
            ];
            if !all_finite_v3(loc) {
                continue;
            }
            let to_px = f64::from(player_pos[0]) - loc[0];
            let to_py = f64::from(player_pos[1]) - loc[1];
            let facing = atan2_f64(to_py, to_px) as f32;

            let scaled_hp = (spec.base_hp_lv1 * clean_scale).max(1.0);
            let scaled_shield = (spec.base_shield_lv1 * clean_scale).max(0.0);
            let scaled_dmg =
                clamp_f64_to_non_negative_f32(f64::from(spec.attack_damage_lv1) * clean_scale)
                    .max(1.0);

            let mut combatant = SanctuaryRangeCombatant::new_hostile_skirmisher(loc)
                .with_armor(spec.armor_kind)
                .with_ai_behavior(spec.ai_behavior)
                .with_tether_radius(spec.tether_radius_uu)
                .with_move_speed(spec.move_speed_uu_per_sec)
                .with_level(u32::from(enemy_lv));
            combatant.id = format!("MapEncounter.{}.{}", pack.map_key, spec.id_suffix);
            combatant.name = spec.display_name.to_string();
            combatant.yaw_rad = if facing.is_finite() { facing } else { 0.0 };
            combatant.hp = scaled_hp;
            combatant.max_hp = scaled_hp;
            combatant.attack_damage = scaled_dmg;
            combatant.attack_interval_sec = spec.attack_interval_sec;
            combatant.attack_cooldown_sec = spec.attack_interval_sec;
            combatant.attack_range_uu = spec.attack_range_uu;
            if scaled_shield > 0.0 {
                combatant = combatant.with_shield(scaled_shield);
            }
            if self.spawn_combatant(combatant) {
                spawned += 1;
            }
        }
        spawned
    }
}

/// Detailed outcome of a 3D ray hit registered against an alive firing-range combatant
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct RangeHitRegistration {
    pub target_id: String,
    pub distance_uu: f64,
    pub hit_world_pos: [f64; 3],
    pub is_headshot: bool,
    pub damage_event: CombatDamageEvent,
    pub kill_event: Option<RangeKillEvent>,
}

/// Intersects a unit ray `(origin, dir)` over `[0, max_range_uu]` against a combatant's upright
/// vertical cylinder/capsule approximation `[z - half_h, z + half_h]` with radius `r` (`UNVERIFIED`).
fn ray_intersect_combatant_capsule(
    origin: [f64; 3],
    dir: [f64; 3],
    max_range_uu: f64,
    c: &SanctuaryRangeCombatant,
) -> Option<(f64, [f64; 3])> {
    let half_h = sanitize_positive_f64(
        c.capsule_half_height_uu,
        DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
    );
    let radius = sanitize_positive_f64(c.capsule_radius_uu, DEFAULT_COMBATANT_CAPSULE_RADIUS_UU);
    let z_min = c.location[2] - half_h;
    let z_max = c.location[2] + half_h;

    let ox = origin[0] - c.location[0];
    let oy = origin[1] - c.location[1];
    let a = dir[0] * dir[0] + dir[1] * dir[1];
    let b = 2.0 * (ox * dir[0] + oy * dir[1]);
    let cc = ox * ox + oy * oy - radius * radius;

    let mut best_t: Option<f64> = None;

    // 1. Cylindrical side wall intersections.
    if a > 1.0e-12 {
        let disc = b * b - 4.0 * a * cc;
        if disc.is_finite() && disc >= 0.0 {
            let root = sqrt_f64(disc);
            for t in [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)] {
                if t.is_finite() && t >= 0.0 && t <= max_range_uu {
                    let hz = origin[2] + dir[2] * t;
                    if hz.is_finite() && hz >= z_min && hz <= z_max {
                        if best_t.is_none_or(|cur| t < cur) {
                            best_t = Some(t);
                        }
                    }
                }
            }
        }
    }

    // 2. Top & bottom horizontal cap discs (handles vertical / steep-angle shots).
    if dir[2].abs() > 1.0e-9 {
        for cap_z in [z_min, z_max] {
            let t = (cap_z - origin[2]) / dir[2];
            if t.is_finite() && t >= 0.0 && t <= max_range_uu {
                let hx = origin[0] + dir[0] * t - c.location[0];
                let hy = origin[1] + dir[1] * t - c.location[1];
                let r_sq = hx * hx + hy * hy;
                if r_sq.is_finite() && r_sq <= radius * radius {
                    if best_t.is_none_or(|cur| t < cur) {
                        best_t = Some(t);
                    }
                }
            }
        }
    }

    // 3. Ray origin already inside the capsule cylinder.
    if cc <= 0.0 && origin[2] >= z_min && origin[2] <= z_max {
        best_t = Some(0.0);
    }

    let t = best_t?;
    let hit = [
        origin[0] + dir[0] * t,
        origin[1] + dir[1] * t,
        origin[2] + dir[2] * t,
    ];
    all_finite_v3(hit).then_some((t, hit))
}

// ------------------------------------------------------------------------------------------------ Part 2b: Multi-Elemental Rock, Paper, Genocide Firing-Range Trials (lanes W1-SANCTUARY-SLICE-FT & WD-8; UNVERIFIED)

/// The four sequential elemental trials in Marcus's Sanctuary firing-range questline
/// (`GD_Z1_RockPaperGenocide`: Fire, Shock, Corrosive, Slag; `UNVERIFIED` host stand-in).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Uses neutral own-words fallback labels and object
/// paths only (`AGENTS.md` rule 1).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum RockPaperGenocideElement {
    #[default]
    Fire,
    Shock,
    Corrosive,
    Slag,
}

impl RockPaperGenocideElement {
    /// All four elemental firing-range trials in canonical Borderlands 2 progression order.
    pub const ALL: [RockPaperGenocideElement; 4] = [
        RockPaperGenocideElement::Fire,
        RockPaperGenocideElement::Shock,
        RockPaperGenocideElement::Corrosive,
        RockPaperGenocideElement::Slag,
    ];

    /// 0-based canonical index (`0..4`).
    pub const fn index(self) -> usize {
        match self {
            Self::Fire => 0,
            Self::Shock => 1,
            Self::Corrosive => 2,
            Self::Slag => 3,
        }
    }

    /// 1-based stage index (`1..=4`) used in HUD stage checklists (`1/4`..`4/4`).
    pub const fn stage_number(self) -> u8 {
        (self.index() as u8) + 1
    }

    /// Next elemental trial in sequence (`Fire -> Shock -> Corrosive -> Slag -> None`).
    pub const fn next(self) -> Option<Self> {
        match self {
            Self::Fire => Some(Self::Shock),
            Self::Shock => Some(Self::Corrosive),
            Self::Corrosive => Some(Self::Slag),
            Self::Slag => None,
        }
    }

    /// UE3 `MissionDefinition` object path in `Startup.upk` (`AGENTS.md` rule 1: object names only).
    pub const fn mission_path(self) -> &'static str {
        match self {
            Self::Fire => SANCTUARY_FIRE_MISSION_PATH,
            Self::Shock => SANCTUARY_SHOCK_MISSION_PATH,
            Self::Corrosive => SANCTUARY_CORROSIVE_MISSION_PATH,
            Self::Slag => SANCTUARY_SLAG_MISSION_PATH,
        }
    }

    /// Resolves a UE3 mission object path back to its [`RockPaperGenocideElement`], matching both
    /// [`SANCTUARY_SLAG_MISSION_PATH`] and [`SANCTUARY_SLAG_MISSION_AMP_ALIAS`] case-insensitively.
    pub fn from_mission_path(path: &str) -> Option<Self> {
        let trimmed = path.trim();
        if trimmed.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH) {
            Some(Self::Fire)
        } else if trimmed.eq_ignore_ascii_case(SANCTUARY_SHOCK_MISSION_PATH) {
            Some(Self::Shock)
        } else if trimmed.eq_ignore_ascii_case(SANCTUARY_CORROSIVE_MISSION_PATH) {
            Some(Self::Corrosive)
        } else if trimmed.eq_ignore_ascii_case(SANCTUARY_SLAG_MISSION_PATH)
            || trimmed.eq_ignore_ascii_case(SANCTUARY_SLAG_MISSION_AMP_ALIAS)
        {
            Some(Self::Slag)
        } else {
            None
        }
    }

    /// Required elemental damage type for this trial (`UNVERIFIED` host rule).
    pub const fn required_element(self) -> DamageElement {
        match self {
            Self::Fire => DamageElement::Fire,
            Self::Shock => DamageElement::Shock,
            Self::Corrosive => DamageElement::Corrosive,
            Self::Slag => DamageElement::Slag,
        }
    }

    /// Armor / defense surface of the firing-range dummy for this trial (`UNVERIFIED` host stand-in).
    pub const fn dummy_armor_kind(self) -> EnemyArmorKind {
        match self {
            Self::Fire | Self::Slag => EnemyArmorKind::Flesh,
            Self::Shock => EnemyArmorKind::Shielded,
            Self::Corrosive => EnemyArmorKind::Armored,
        }
    }

    /// Starting shield pool for the trial dummy (`UNVERIFIED` host stand-in).
    pub const fn dummy_shield_capacity(self) -> f64 {
        match self {
            Self::Shock => DEFAULT_SHOCK_DUMMY_SHIELD,
            Self::Fire | Self::Corrosive | Self::Slag => 0.0,
        }
    }

    /// Starting HP for the trial dummy (`UNVERIFIED` host stand-in).
    pub const fn dummy_hp(self) -> f64 {
        match self {
            Self::Fire => DEFAULT_RANGE_DUMMY_HP,
            Self::Shock => DEFAULT_RANGE_DUMMY_HP,
            Self::Corrosive => DEFAULT_ARMORED_DUMMY_HP,
            Self::Slag => DEFAULT_SLAG_DUMMY_HP,
        }
    }

    /// Stable actor path ID for this trial's firing-range dummy (`UNVERIFIED` host stand-in).
    pub const fn dummy_id(self) -> &'static str {
        match self {
            Self::Fire => RANGE_DUMMY_FIRE_ID,
            Self::Shock => RANGE_DUMMY_SHOCK_ID,
            Self::Corrosive => RANGE_DUMMY_CORROSIVE_ID,
            Self::Slag => RANGE_DUMMY_SLAG_ID,
        }
    }

    /// Returns `true` when `id` matches any of the four elemental trial firing-range dummy IDs.
    pub fn is_trial_dummy_id(id: &str) -> bool {
        matches!(
            id,
            RANGE_DUMMY_FIRE_ID
                | RANGE_DUMMY_SHOCK_ID
                | RANGE_DUMMY_CORROSIVE_ID
                | RANGE_DUMMY_SLAG_ID
        )
    }

    /// Neutral own-words display name for this trial's firing-range dummy (`UNVERIFIED`).
    pub const fn dummy_name(self) -> &'static str {
        match self {
            Self::Fire => "Fire Range Target Dummy",
            Self::Shock => "Shielded Range Target Dummy",
            Self::Corrosive => "Armored Range Target Dummy",
            Self::Slag => "Slag Range Target Dummy",
        }
    }

    /// Stable host item ID for Marcus's borrowed training pistol on this stage (`UNVERIFIED`).
    pub const fn borrowed_weapon_item_id(self) -> &'static str {
        match self {
            Self::Fire => BORROWED_WEAPON_FIRE_ID,
            Self::Shock => BORROWED_WEAPON_SHOCK_ID,
            Self::Corrosive => BORROWED_WEAPON_CORROSIVE_ID,
            Self::Slag => BORROWED_WEAPON_SLAG_ID,
        }
    }

    /// Borrowed elemental pistol descriptor lent by Marcus for this stage (cooked `Startup.upk`
    /// `MW_RockPaper_{Fire,Shock,Corrosive,Slag}` balance paths; damage/cadence/text stand-ins
    /// `UNVERIFIED` in live game; neutral own-words display names, `AGENTS.md` rules 1 & 7).
    pub const fn borrowed_weapon_spec(self) -> BorrowedMissionWeaponSpec {
        match self {
            Self::Fire => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_FIRE_ID,
                trial: Self::Fire,
                element: DamageElement::Fire,
                card_element_tag: "fire",
                display_name: "Borrowed Incendiary Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_FIRE_MISSION_WEAPON_PATH),
                base_damage: 42.0,
                status_dps: 18.0,
                status_duration_sec: DEFAULT_BURN_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.25,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Fire at the flesh range target with this borrowed incendiary pistol.",
                requires_non_slag_swap: false,
            },
            Self::Shock => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_SHOCK_ID,
                trial: Self::Shock,
                element: DamageElement::Shock,
                card_element_tag: "shock",
                display_name: "Borrowed Shock Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_SHOCK_MISSION_WEAPON_PATH),
                base_damage: 42.0,
                status_dps: 18.0,
                status_duration_sec: DEFAULT_ELECTROCUTE_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.25,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Strip the target's shield and defeat it with this borrowed shock pistol.",
                requires_non_slag_swap: false,
            },
            Self::Corrosive => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_CORROSIVE_ID,
                trial: Self::Corrosive,
                element: DamageElement::Corrosive,
                card_element_tag: "corrosive",
                display_name: "Borrowed Corrosive Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_CORROSIVE_MISSION_WEAPON_PATH),
                base_damage: 42.0,
                status_dps: 16.0,
                status_duration_sec: DEFAULT_CORRODE_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.25,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Melt the armored range target with this borrowed corrosive pistol.",
                requires_non_slag_swap: false,
            },
            Self::Slag => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_SLAG_ID,
                trial: Self::Slag,
                element: DamageElement::Slag,
                card_element_tag: "slag",
                display_name: "Borrowed Slag Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_SLAG_MISSION_WEAPON_PATH),
                base_damage: 24.0,
                status_dps: 0.0,
                status_duration_sec: DEFAULT_SLAG_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.28,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Coat the target with Slag, then swap to a non-Slag weapon for 2x amplified follow-up damage.",
                requires_non_slag_swap: true,
            },
        }
    }

    /// Cooked `Sanctuary_Dynamic.upk` `WillowAIPawn` archetype object path for this stage's
    /// firing-range target dummy (object names only, `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn dummy_archetype_path(self) -> &'static str {
        match self {
            Self::Fire | Self::Slag => "GD_TargetDummy.Character.Pawn_TargetDummy",
            Self::Shock => "GD_TargetDummy_Shield.Character.Pawn_TargetDummy_Shield",
            Self::Corrosive => "GD_TargetDummyBot.Character.Pawn_TargetDummyBot",
        }
    }

    /// Cooked `DamageTypeDefinition` object path compared by `Behavior_CompareObject` inside the
    /// target dummy's `OnTakeDamage` behavior sequence (`Sanctuary_Dynamic.upk`; object names only,
    /// `UNVERIFIED` in live game).
    pub const fn required_damage_type_path(self) -> &'static str {
        match self {
            Self::Fire => "GD_Incendiary.DamageType.DmgType_Incendiary_Impact",
            Self::Shock => "GD_Shock.DamageType.DmgType_Shock_Impact",
            Self::Corrosive => "GD_Corrosive.DamageType.DmgType_Corrosive_Impact",
            Self::Slag => "GD_Amp.DamageType.DmgType_Amp_Impact",
        }
    }

    /// Neutral own-words fallback title used only when no [`ExtractedMissionDef`] is supplied (`UNVERIFIED`).
    pub const fn fallback_title(self) -> &'static str {
        match self {
            Self::Fire => "Range Training: Fire",
            Self::Shock => "Range Training: Shock",
            Self::Corrosive => "Range Training: Corrosive",
            Self::Slag => "Range Training: Slag",
        }
    }

    /// Neutral own-words fallback objective label (`UNVERIFIED`).
    pub const fn fallback_objective_label(self) -> &'static str {
        match self {
            Self::Fire => "Ignite flesh range target with Fire",
            Self::Shock => "Strip shielded range target with Shock",
            Self::Corrosive => "Melt armored range target with Corrosive",
            Self::Slag => "Slag range target and deal amplified follow-up damage",
        }
    }

    /// Default fallback XP reward granted on Marcus turn-in when no [`ExtractedMissionDef`] is
    /// attached (`UNVERIFIED` host stand-in).
    pub const fn default_reward_xp(self) -> u32 {
        match self {
            Self::Fire => 225,
            Self::Shock => 250,
            Self::Corrosive => 275,
            Self::Slag => 300,
        }
    }

    /// Default fallback cash/credits reward granted on Marcus turn-in when no
    /// [`ExtractedMissionDef`] is attached (`UNVERIFIED` host stand-in).
    pub const fn default_reward_credits(self) -> u32 {
        match self {
            Self::Fire => 75,
            Self::Shock => 100,
            Self::Corrosive => 125,
            Self::Slag => 150,
        }
    }
}

/// World-space anchors for Marcus's Sanctuary firing-range mission (`UNVERIFIED` host stand-in).
///
/// Real Sanctuary coordinates are discovered at runtime from the loaded map / NPC / population
/// points and supplied via [`Self::discovered`] or [`Self::from_marcus_and_dummy`]. Synthetic
/// fallback coordinates exist solely for offline unit tests (`AGENTS.md` rule 1: zero hardcoded
/// real Sanctuary coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SanctuaryMissionAnchors {
    /// Marcus's shop counter / giver interaction anchor `[X, Y, Z]` (uu).
    pub marcus_counter: [f64; 3],
    /// Firing-range target dummy spawn anchor `[X, Y, Z]` (uu).
    pub target_dummy: [f64; 3],
    /// Firing-range trigger zone center `[X, Y, Z]` (uu) where Maya enters the firing booth.
    pub range_zone_center: [f64; 3],
    /// Firing-range trigger zone radius (uu).
    pub range_zone_radius: f64,
    /// True when populated from runtime-discovered Sanctuary world actors rather than synthetic
    /// test defaults.
    pub discovered: bool,
}

impl Default for SanctuaryMissionAnchors {
    fn default() -> Self {
        Self::synthetic_fallback()
    }
}

impl SanctuaryMissionAnchors {
    /// Constructs validated runtime-discovered Sanctuary anchors for Marcus's counter, the
    /// firing-range target dummy, and the firing-range entry trigger zone (`UNVERIFIED`).
    ///
    /// Returns `None` if any coordinate is non-finite or `range_zone_radius <= 0.0`.
    pub fn discovered(
        marcus_counter: [f64; 3],
        target_dummy: [f64; 3],
        range_zone_center: [f64; 3],
        range_zone_radius: f64,
    ) -> Option<Self> {
        if !all_finite_v3(marcus_counter)
            || !all_finite_v3(target_dummy)
            || !all_finite_v3(range_zone_center)
            || !range_zone_radius.is_finite()
            || range_zone_radius <= 0.0
        {
            return None;
        }
        Some(Self {
            marcus_counter,
            target_dummy,
            range_zone_center,
            range_zone_radius,
            discovered: true,
        })
    }

    /// Convenience constructor when runtime discovery provides Marcus's counter anchor and the
    /// firing-range target dummy anchor (setting `range_zone_center = target_dummy`).
    ///
    /// Returns `None` if either coordinate is non-finite or `range_zone_radius <= 0.0`.
    pub fn from_marcus_and_dummy(
        marcus_counter: [f64; 3],
        target_dummy: [f64; 3],
        range_zone_radius: f64,
    ) -> Option<Self> {
        Self::discovered(marcus_counter, target_dummy, target_dummy, range_zone_radius)
    }

    /// Neutral synthetic fallback anchors for offline unit tests only (zero real Sanctuary coords;
    /// `AGENTS.md` rule 1).
    pub const fn synthetic_fallback() -> Self {
        Self {
            marcus_counter: DEFAULT_GIVER_LOCATION,
            target_dummy: DEFAULT_RANGE_CENTER,
            range_zone_center: DEFAULT_RANGE_CENTER,
            range_zone_radius: DEFAULT_RANGE_RADIUS_UU,
            discovered: false,
        }
    }

    /// True when all coordinates are finite and `range_zone_radius` is finite and positive.
    pub fn is_valid(&self) -> bool {
        all_finite_v3(self.marcus_counter)
            && all_finite_v3(self.target_dummy)
            && all_finite_v3(self.range_zone_center)
            && self.range_zone_radius.is_finite()
            && self.range_zone_radius > 0.0
    }

    /// Dynamically resolves Marcus's shop counter, firing-range target dummy, and range waypoint
    /// anchors from runtime-loaded world actors without embedding any hardcoded map coordinates in
    /// tracked source (`AGENTS.md` rule 1; cooked object-name hints from `Sanctuary_Dynamic.upk`,
    /// `SLICE_WORLD_PLACEMENT.md` 1a–1c; `UNVERIFIED` in live game).
    ///
    /// Returns `None` unless at least Marcus and either a target-dummy or range-waypoint actor are
    /// present with finite coordinates.
    pub fn resolve_from_world_actors(candidates: &[SanctuaryAnchorCandidate]) -> Option<Self> {
        let mut marcus_pos: Option<[f64; 3]> = None;
        let mut dummy_pos: Option<[f64; 3]> = None;
        let mut range_pos: Option<[f64; 3]> = None;
        let mut range_radius: Option<f64> = None;

        for cand in candidates {
            if !all_finite_v3(cand.location_uu) {
                continue;
            }
            let key = cand.object_or_archetype.to_ascii_lowercase();
            if marcus_pos.is_none()
                && (key.contains("pawn_marcus")
                    || key.contains("charclass_marcus")
                    || key == "marcus")
            {
                marcus_pos = Some(cand.location_uu);
            } else if dummy_pos.is_none()
                && (key.contains("targetholder")
                    || key.contains("pawn_targetdummy")
                    || key.contains("targetdummy")
                    || key.contains("rockpapergenocide_target"))
            {
                dummy_pos = Some(cand.location_uu);
            } else if range_pos.is_none()
                && (key.contains("rockpaper_gotorange")
                    || key.contains("willowwaypoint_9")
                    || key.contains("firing_range")
                    || key.contains("range_trigger"))
            {
                range_pos = Some(cand.location_uu);
                if let Some(r) = cand.trigger_radius_uu
                    && r.is_finite()
                    && r > 0.0
                {
                    range_radius = Some(r);
                }
            }
        }

        let marcus = marcus_pos?;
        let dummy = dummy_pos.or(range_pos)?;
        let zone_center = range_pos.unwrap_or(dummy);
        let radius = range_radius.unwrap_or(COOKED_RANGE_TRIGGER_RADIUS_UU);
        Self::discovered(marcus, dummy, zone_center, radius)
    }
}

/// Runtime-discovered world actor candidate fed into [`SanctuaryMissionAnchors::resolve_from_world_actors`]
/// so no real Sanctuary coordinates are ever hardcoded in tracked source (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryAnchorCandidate {
    /// Object path, archetype path, or canonical short name (e.g. `"GD_Marcus.Character.Pawn_Marcus"`).
    pub object_or_archetype: String,
    /// Runtime-decoded UE3 world location `[X, Y, Z]` (uu).
    pub location_uu: [f64; 3],
    /// Optional cylinder/sphere trigger radius (uu) decoded from a waypoint component.
    pub trigger_radius_uu: Option<f64>,
}

/// Outcome of evaluating firing-range dummy elemental immunity rules against an incoming hit
/// (mirrors `Sanctuary_Dynamic.upk` `CharClass_TargetDummy*` `Behavior_CompareObject` checks;
/// `UNVERIFIED` in live game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DummyElementalImmunityResult {
    /// Hit matches the active stage's required element and deals full elemental damage.
    MatchingElement,
    /// Stage 4 (`Slag`): Slag hit coats/primes the target without prematurely killing it.
    SlagCoatingPrime,
    /// Stage 4 (`Slag`): Non-Slag follow-up against an already-slagged dummy deals amplified damage.
    SlagAmplifiedFollowUp,
    /// Wrong element (or unslagged non-Slag hit in Stage 4): target resists / is immune (`0` damage).
    ImmuneWrongElement,
}

/// Automatic ammo refill top-up queued by Marcus during active Rock, Paper, Genocide firing-range
/// trials so Maya never softlocks out of pistol ammo (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorrowedWeaponAmmoRefill {
    pub item_id: &'static str,
    pub trial: RockPaperGenocideElement,
    pub magazine_rounds: u32,
    pub reserve_rounds: u32,
    pub reason: &'static str,
}

/// Explicit turn-in precondition verdict returned by [`RockPaperGenocideState::evaluate_turn_in_gate`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub enum RockPaperGenocideTurnInGate {
    /// Objective complete, unclaimed, and Maya is within interact distance aiming at Marcus.
    Ready {
        element: RockPaperGenocideElement,
        pending_xp: u32,
        pending_credits: u32,
    },
    /// All four trials are already completed and persisted.
    AllTrialsComplete,
    /// Active trial was already turned in.
    AlreadyTurnedIn(RockPaperGenocideElement),
    /// Active trial's firing-range objective is not yet complete.
    ObjectiveIncomplete {
        element: RockPaperGenocideElement,
        stage: SanctuaryFireMissionStage,
    },
    /// Maya is outside Marcus's interaction distance.
    NotInRange {
        distance_uu: f64,
        max_distance_uu: f64,
    },
    /// Maya is within distance but not aiming within [`GIVER_AIM_CONE_COS`] of Marcus.
    NotAimingAtGiver,
}

/// Progression pacing mode for [`RockPaperGenocideState`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RockPaperGenocideProgressionMode {
    /// Canonical Borderlands 2 pacing: each of the four elemental trials (`Fire`, `Shock`,
    /// `Corrosive`, `Slag`) is accepted and turned in separately at Marcus.
    #[default]
    PerTrialTurnIn,
    /// Continuous 4-stage firing-range gauntlet: accept once at Marcus -> complete `Fire`, `Shock`,
    /// `Corrosive`, and `Slag` back-to-back with automatic dummy resets and borrowed-weapon swaps
    /// -> turn in once at Marcus for the combined XP/cash payout and weapon reclaim.
    ChainedFourStage,
}

/// Semantic target of the active Rock, Paper, Genocide waypoint (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RockPaperGenocideWaypointTarget {
    /// Point Maya to Marcus's counter to accept the active elemental trial.
    MarcusAccept,
    /// Point Maya to the firing range / target dummy for the active elemental stage.
    TargetDummy(RockPaperGenocideElement),
    /// Point Maya back to Marcus's counter to turn in the completed objective and reclaim gear.
    MarcusTurnIn,
}

/// World-space objective waypoint snapshot for HUD compass, minimap, and 3D markers (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct RockPaperGenocideWaypoint {
    pub target: RockPaperGenocideWaypointTarget,
    pub world_pos: [f64; 3],
    pub label: String,
    pub landmark_kind: &'static str,
}

/// Descriptor for Marcus's borrowed elemental tutorial pistol on one stage of Rock, Paper, Genocide
/// (`UNVERIFIED` host stand-in; zero game prose, `AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct BorrowedMissionWeaponSpec {
    /// Stable host item identifier used by `play.rs` to grant, swap, and reclaim the borrowed gun.
    pub item_id: &'static str,
    /// Elemental trial that lends this pistol.
    pub trial: RockPaperGenocideElement,
    /// Elemental damage type fired by this pistol.
    pub element: DamageElement,
    /// BL2 Scaleform SWF elemental card frame tag (`"fire"`, `"shock"`, `"corrosive"`, `"slag"`).
    pub card_element_tag: &'static str,
    /// Neutral own-words display name (`UNVERIFIED`).
    pub display_name: &'static str,
    /// Manufacturer label (`UNVERIFIED` host stand-in).
    pub manufacturer: &'static str,
    /// Confirmed UE3 `MissionWeaponBalanceDefinition` object path when documented (`Fire` only).
    pub balance_path: Option<&'static str>,
    /// Stand-in base impact damage per shot (`UNVERIFIED`).
    pub base_damage: f64,
    /// Stand-in elemental status DoT DPS (`0.0` for Slag; `UNVERIFIED`).
    pub status_dps: f64,
    /// Stand-in elemental status / Slag debuff duration in seconds (`UNVERIFIED`).
    pub status_duration_sec: f32,
    /// Stand-in elemental status / Slag proc chance in `0.0..=1.0` (`UNVERIFIED`).
    pub status_chance: f32,
    /// Stand-in fire interval in seconds (`UNVERIFIED`).
    pub fire_interval_sec: f32,
    /// Stand-in magazine capacity (`UNVERIFIED`).
    pub clip_size: u32,
    /// Stand-in reload duration in seconds (`UNVERIFIED`).
    pub reload_time_sec: f32,
    /// Neutral own-words HUD usage/swap instruction (`UNVERIFIED`).
    pub usage_instruction: &'static str,
    /// True for stage 4 (`Slag`): instructs the player to swap to a non-Slag weapon after coating
    /// the target dummy in Slag (`UNVERIFIED`).
    pub requires_non_slag_swap: bool,
}

impl BorrowedMissionWeaponSpec {
    /// Materializes this borrowed tutorial pistol as a ready-to-equip [`LoadoutSlot`] with
    /// `mission_weapon = true`, elemental card metadata, and matching `WeaponFiringProfile`
    /// element/status parameters (`UNVERIFIED` host stand-in for `play.rs` loadout integration).
    pub fn to_loadout_slot(&self, level: u32) -> LoadoutSlot {
        let lvl = level.clamp(1, 80);
        let clip = self.clip_size.max(1) as i32;
        let mut ws = WeaponStats::new(
            sanitize_positive_f64(self.base_damage, 30.0),
            f64::from(sanitize_positive_f32(self.fire_interval_sec, 0.25)),
            Some(1.0),
            Some(4000.0),
        );
        ws.clip_size = Some(clip);
        ws.initial_clip = Some(clip);
        ws.initial_total_ammo = Some(clip.saturating_mul(10));
        ws.reload_time = Some(f64::from(sanitize_positive_f32(self.reload_time_sec, 1.5)));
        let wf_elem = match self.element {
            DamageElement::Fire => FiringDamageElement::Fire,
            DamageElement::Shock => FiringDamageElement::Shock,
            DamageElement::Corrosive => FiringDamageElement::Corrosive,
            DamageElement::Slag => FiringDamageElement::Slag,
            DamageElement::Explosive => FiringDamageElement::Explosive,
            DamageElement::Kinetic => FiringDamageElement::Normal,
        };
        ws.firing_profile.element = wf_elem;
        ws.firing_profile.status = Some(StatusEffectSpec {
            element: wf_elem,
            dps: sanitize_non_negative_f64(self.status_dps, 0.0),
            duration_s: f64::from(sanitize_positive_f32(self.status_duration_sec, 5.0)),
            base_chance: f64::from(self.status_chance.clamp(0.0, 1.0)),
        });

        let mut slot = LoadoutSlot::new(
            self.display_name,
            self.manufacturer,
            WeaponFamily::Pistol,
            "Uncommon",
            lvl,
            ws,
            GestaltParts::default(),
        );
        slot.mission_weapon = true;
        slot.balance_path = self.balance_path.map(str::to_string);
        slot.card_element = Some(self.card_element_tag.to_string());
        slot.card_status_dps = (self.status_dps.is_finite() && self.status_dps > 0.0)
            .then_some(self.status_dps as f32);
        slot.card_status_chance = Some((self.status_chance.clamp(0.0, 1.0)) * 100.0);
        slot.card_text_lines = vec![self.usage_instruction.to_string()];
        slot
    }
}

/// Borrowed mission-weapon lifecycle action emitted by [`RockPaperGenocideState`] so `play.rs`
/// grants, swaps, and reclaims Marcus's elemental training pistols cleanly (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub enum BorrowedWeaponAction {
    /// Grant (or swap in) Marcus's borrowed training pistol for the active stage.
    Grant(BorrowedMissionWeaponSpec),
    /// Reclaim / remove Marcus's borrowed training pistol (`item_id`) on stage swap or turn-in.
    Reclaim {
        item_id: &'static str,
        trial: RockPaperGenocideElement,
    },
}

/// One row of the 4-stage Rock, Paper, Genocide HUD / Mission Log checklist (`1/4`..`4/4`;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RockPaperGenocideChecklistEntry {
    /// 1-based stage index (`1..=4`).
    pub stage_number: u8,
    /// Elemental trial for this row.
    pub element: RockPaperGenocideElement,
    /// Objective label (hydrated from `ExtractedMissionDef` or neutral own-words fallback).
    pub label: String,
    /// True once this stage's firing-range target objective has been satisfied.
    pub completed: bool,
    /// True when this stage is the currently active firing-range step.
    pub active: bool,
}

/// Firing-range dummy behavior state mirrored from `SANCTUARY_RPG_MISSION.md`
/// (`Idle`, `Targetable`, elemental trial active, `Slagged`, `ObjectiveComplete`, `ResetTarget`;
/// `UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RangeDummyTrialState {
    /// Retracted / inactive before entering the firing range.
    Idle,
    /// Deployed on the range rail and ready for hits.
    Targetable,
    /// Actively evaluating hits for the specified elemental trial.
    ElementalActive(RockPaperGenocideElement),
    /// Slagged by a Slag hit; awaiting a non-Slag amplified follow-up hit (`SLAG_DAMAGE_MULTIPLIER`).
    SlagPrimed,
    /// Current elemental objective satisfied; awaiting Marcus turn-in.
    ObjectiveComplete,
    /// Resetting / respawning on the range rail.
    Resetting { remaining_sec: f32 },
}

/// Structured feedback returned by [`RockPaperGenocideState::register_dummy_hit`] (and
/// [`RockPaperGenocideState::on_range_kill`]) when a shot or DoT lands on the active elemental
/// firing-range target dummy (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ElementalRangeHitFeedback {
    pub trial: RockPaperGenocideElement,
    pub hit_element: DamageElement,
    pub damage_dealt: f64,
    pub effectiveness_multiplier: f64,
    pub is_effective_match: bool,
    pub dot_or_slag_applied: bool,
    pub slag_amp_triggered: bool,
    pub objective_completed: bool,
    pub dummy_killed: bool,
    pub dummy_state: RangeDummyTrialState,
    pub feedback_toast: String,
    /// Corrective hint emitted when a hit/kill used the wrong element or missed Slag priming
    /// (`None` on valid elemental progress; `UNVERIFIED`).
    pub wrong_element_hint: Option<String>,
    /// Next stage element when [`RockPaperGenocideProgressionMode::ChainedFourStage`] automatically
    /// advanced to the next trial and respawned the range target (`None` otherwise).
    pub advanced_to_next_element: Option<RockPaperGenocideElement>,
    /// True when a wrong-element or unslagged lethal kill immediately reset the range dummy so the
    /// stage never stalls (`UNVERIFIED`).
    pub dummy_reset_for_retry: bool,
    /// True when this hit stripped the target dummy's active shield pool (Stage 2 Shock).
    pub shield_broken: bool,
}

/// Per-element progress and idempotent payout record inside [`RockPaperGenocideState`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RockPaperGenocideStageRecord {
    pub element: RockPaperGenocideElement,
    pub stage: SanctuaryFireMissionStage,
    pub elemental_hits: u32,
    pub dot_or_slag_procs: u32,
    pub slag_amp_hits: u32,
    pub wrong_element_hits: u32,
    pub shield_breaks: u32,
    pub objective_kills: u32,
    pub turned_in: bool,
    pub reward_xp_awarded: u32,
    pub reward_credits_awarded: u32,
}

impl RockPaperGenocideStageRecord {
    fn new(element: RockPaperGenocideElement) -> Self {
        Self {
            element,
            stage: SanctuaryFireMissionStage::NotStarted,
            elemental_hits: 0,
            dot_or_slag_procs: 0,
            slag_amp_hits: 0,
            wrong_element_hits: 0,
            shield_breaks: 0,
            objective_kills: 0,
            turned_in: false,
            reward_xp_awarded: 0,
            reward_credits_awarded: 0,
        }
    }
}

/// Idempotent Marcus turn-in reward payout for one elemental firing-range trial (or combined
/// 4-stage payout in [`RockPaperGenocideProgressionMode::ChainedFourStage`]; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct RockPaperGenocideTurnInPayout {
    pub element: RockPaperGenocideElement,
    pub reward_xp: u32,
    pub reward_credits: u32,
    pub reward_drop_pos: [f64; 3],
    pub next_element: Option<RockPaperGenocideElement>,
    pub all_trials_complete: bool,
    /// Stable host item ID of the borrowed tutorial pistol reclaimed at turn-in (`None` if no
    /// borrowed weapon was active).
    pub reclaimed_weapon_id: Option<&'static str>,
    pub status_toast: String,
}

/// Multi-elemental Sanctuary firing-range controller implementing all four Rock, Paper, Genocide
/// elemental trials (`Fire -> Shock -> Corrosive -> Slag`) with real discovered Marcus/TargetDummy
/// anchors, strictly non-hostile range dummies, borrowed elemental training pistols, wrong-element
/// corrective hints without stalling, `1/4`..`4/4` HUD/Mission Log checklists, waypoint switching,
/// idempotent XP/cash payouts, and save-persistence helpers (`UNVERIFIED` host stand-in; lanes
/// W1-SANCTUARY-SLICE-FT & WD-8, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq)]
pub struct RockPaperGenocideState {
    definitions: [Option<ExtractedMissionDef>; 4],
    records: [RockPaperGenocideStageRecord; 4],
    active_element: RockPaperGenocideElement,
    dummy_state: RangeDummyTrialState,
    giver_name: String,
    giver_location: [f64; 3],
    target_dummy_location: [f64; 3],
    range_center: [f64; 3],
    range_radius: f64,
    anchors_discovered: bool,
    tracked: bool,
    strict_elemental_match: bool,
    elemental_immunity_mode: bool,
    require_kill: bool,
    auto_reset_on_wrong_kill: bool,
    progression_mode: RockPaperGenocideProgressionMode,
    default_respawn_delay_sec: Option<f32>,
    borrowed_weapon: Option<RockPaperGenocideElement>,
    pending_weapon_actions: Vec<BorrowedWeaponAction>,
    pending_ammo_refills: Vec<BorrowedWeaponAmmoRefill>,
    last_hint: Option<String>,
    player_level: u32,
    player_xp_percent: u8,
    completion_persisted: bool,
    total_xp_awarded: u32,
    total_credits_awarded: u32,
    revision: u64,
}

impl Default for RockPaperGenocideState {
    fn default() -> Self {
        Self::new(
            DEFAULT_GIVER_LOCATION,
            DEFAULT_RANGE_CENTER,
            DEFAULT_RANGE_RADIUS_UU,
        )
    }
}

impl RockPaperGenocideState {
    /// Creates a new 4-stage multi-elemental firing-range trial controller starting at
    /// [`RockPaperGenocideElement::Fire`] in [`RockPaperGenocideProgressionMode::PerTrialTurnIn`].
    pub fn new(giver_location: [f64; 3], range_center: [f64; 3], range_radius: f64) -> Self {
        let clean_giver = sanitize_v3(giver_location, DEFAULT_GIVER_LOCATION);
        let clean_range = sanitize_v3(range_center, DEFAULT_RANGE_CENTER);
        let clean_radius = sanitize_positive_f64(range_radius, DEFAULT_RANGE_RADIUS_UU);
        Self {
            definitions: [None, None, None, None],
            records: [
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Fire),
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Shock),
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Corrosive),
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Slag),
            ],
            active_element: RockPaperGenocideElement::Fire,
            dummy_state: RangeDummyTrialState::Idle,
            giver_name: DEFAULT_GIVER_NAME.to_string(),
            giver_location: clean_giver,
            target_dummy_location: clean_range,
            range_center: clean_range,
            range_radius: clean_radius,
            anchors_discovered: false,
            tracked: true,
            strict_elemental_match: true,
            elemental_immunity_mode: false,
            require_kill: false,
            auto_reset_on_wrong_kill: true,
            progression_mode: RockPaperGenocideProgressionMode::PerTrialTurnIn,
            default_respawn_delay_sec: Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC),
            borrowed_weapon: None,
            pending_weapon_actions: Vec::new(),
            pending_ammo_refills: Vec::new(),
            last_hint: None,
            player_level: 8,
            player_xp_percent: 0,
            completion_persisted: false,
            total_xp_awarded: 0,
            total_credits_awarded: 0,
            revision: 1,
        }
    }

    /// Creates a 4-stage controller wired to explicit [`SanctuaryMissionAnchors`] (either real
    /// runtime-discovered Marcus counter + firing-range TargetDummy anchors or synthetic test
    /// fallbacks; `UNVERIFIED`).
    pub fn from_anchors(anchors: SanctuaryMissionAnchors) -> Self {
        let mut state = Self::new(
            anchors.marcus_counter,
            anchors.range_zone_center,
            anchors.range_zone_radius,
        );
        state.set_anchors(anchors);
        state
    }

    /// Creates a turnkey 4-stage firing-range gauntlet controller wired to `anchors` with:
    /// - [`RockPaperGenocideProgressionMode::ChainedFourStage`] (`Accept -> Fire kill -> Shock
    ///   shield+kill -> Corrosive armor kill -> Slag prime + non-Slag follow-up kill -> Turn In`),
    /// - strict elemental kill validation (`strict_elemental_match = true`, `require_kill = true`),
    /// - automatic zero-stall dummy reset on wrong-element kills (`auto_reset_on_wrong_kill = true`).
    pub fn new_chained_four_stage(anchors: SanctuaryMissionAnchors) -> Self {
        Self::from_anchors(anchors)
            .with_progression_mode(RockPaperGenocideProgressionMode::ChainedFourStage)
            .with_require_kill(true)
            .with_auto_reset_on_wrong_kill(true)
    }

    /// Updates Marcus's counter anchor, TargetDummy spawn anchor, and firing-range trigger zone
    /// atomically, ignoring non-finite or non-positive fields (`UNVERIFIED`).
    pub fn set_anchors(&mut self, anchors: SanctuaryMissionAnchors) -> &mut Self {
        let giver = sanitize_v3(anchors.marcus_counter, self.giver_location);
        let dummy = sanitize_v3(anchors.target_dummy, self.target_dummy_location);
        let range = sanitize_v3(anchors.range_zone_center, self.range_center);
        let radius = sanitize_positive_f64(anchors.range_zone_radius, self.range_radius);
        let discovered = anchors.discovered && anchors.is_valid();
        if self.giver_location != giver
            || self.target_dummy_location != dummy
            || self.range_center != range
            || self.range_radius != radius
            || self.anchors_discovered != discovered
        {
            self.giver_location = giver;
            self.target_dummy_location = dummy;
            self.range_center = range;
            self.range_radius = radius;
            self.anchors_discovered = discovered;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_anchors`].
    pub fn with_anchors(mut self, anchors: SanctuaryMissionAnchors) -> Self {
        self.set_anchors(anchors);
        self
    }

    /// Current mission anchors snapshot (Marcus counter, TargetDummy spawn, and firing-range zone).
    pub const fn anchors(&self) -> SanctuaryMissionAnchors {
        SanctuaryMissionAnchors {
            marcus_counter: self.giver_location,
            target_dummy: self.target_dummy_location,
            range_zone_center: self.range_center,
            range_zone_radius: self.range_radius,
            discovered: self.anchors_discovered,
        }
    }

    /// True when anchors were supplied from runtime-discovered Sanctuary world data rather than
    /// synthetic test defaults.
    pub const fn has_discovered_anchors(&self) -> bool {
        self.anchors_discovered
    }

    /// Sets Marcus's counter/giver world location `[X, Y, Z]` (uu), ignoring non-finite inputs.
    pub fn set_giver_location(&mut self, location: [f64; 3]) -> &mut Self {
        if all_finite_v3(location) && self.giver_location != location {
            self.giver_location = location;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_giver_location`].
    pub fn with_giver_location(mut self, location: [f64; 3]) -> Self {
        self.set_giver_location(location);
        self
    }

    /// Sets the firing-range target dummy world anchor `[X, Y, Z]` (uu), ignoring non-finite inputs.
    pub fn set_target_dummy_location(&mut self, location: [f64; 3]) -> &mut Self {
        if all_finite_v3(location) && self.target_dummy_location != location {
            self.target_dummy_location = location;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_target_dummy_location`].
    pub fn with_target_dummy_location(mut self, location: [f64; 3]) -> Self {
        self.set_target_dummy_location(location);
        self
    }

    /// Sets the firing-range entry trigger zone (`center` uu, positive `radius` uu), ignoring
    /// non-finite or non-positive inputs.
    pub fn set_range_zone(&mut self, center: [f64; 3], radius: f64) -> &mut Self {
        if all_finite_v3(center)
            && radius.is_finite()
            && radius > 0.0
            && (self.range_center != center || self.range_radius != radius)
        {
            self.range_center = center;
            self.range_radius = radius;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_range_zone`].
    pub fn with_range_zone(mut self, center: [f64; 3], radius: f64) -> Self {
        self.set_range_zone(center, radius);
        self
    }

    /// Overrides the mission giver display name (default `"Marcus"`).
    pub fn set_giver_name(&mut self, name: impl Into<String>) -> &mut Self {
        let next = name.into();
        if !next.trim().is_empty() && self.giver_name != next {
            self.giver_name = next;
            self.bump_revision();
        }
        self
    }

    /// Mission giver display name (default `"Marcus"`).
    pub fn giver_name(&self) -> &str {
        &self.giver_name
    }

    /// Mission giver world coordinates `[X, Y, Z]` (uu).
    pub const fn giver_location(&self) -> [f64; 3] {
        self.giver_location
    }

    /// Firing-range target dummy spawn coordinates `[X, Y, Z]` (uu).
    pub const fn target_dummy_location(&self) -> [f64; 3] {
        self.target_dummy_location
    }

    /// Firing-range entry trigger zone center `[X, Y, Z]` (uu).
    pub const fn range_center(&self) -> [f64; 3] {
        self.range_center
    }

    /// Firing-range entry trigger zone radius (uu).
    pub const fn range_radius(&self) -> f64 {
        self.range_radius
    }

    /// Attaches an [`ExtractedMissionDef`] read from the player's installed packages for one
    /// elemental trial (`Fire`, `Shock`, `Corrosive`, or `Slag`).
    pub fn set_definition(
        &mut self,
        element: RockPaperGenocideElement,
        def: ExtractedMissionDef,
    ) -> &mut Self {
        self.definitions[element.index()] = Some(def);
        self.bump_revision();
        self
    }

    /// Attaches extracted mission definitions for all four stages at once (`[Fire, Shock,
    /// Corrosive, Slag]`).
    pub fn set_definitions(&mut self, defs: [Option<ExtractedMissionDef>; 4]) -> &mut Self {
        self.definitions = defs;
        self.bump_revision();
        self
    }

    /// Underlying extracted mission definition for `element`, when supplied.
    pub fn definition_for(&self, element: RockPaperGenocideElement) -> Option<&ExtractedMissionDef> {
        self.definitions[element.index()].as_ref()
    }

    /// Sets whether the mission is currently tracked on the HUD and Mission Log.
    pub fn set_tracked(&mut self, tracked: bool) -> &mut Self {
        if self.tracked != tracked {
            self.tracked = tracked;
            self.bump_revision();
        }
        self
    }

    /// True if the mission is currently tracked on the HUD and Mission Log.
    pub const fn tracked(&self) -> bool {
        self.tracked
    }

    /// Updates player level and XP bar percentage (`0..=100`) mirrored into [`Self::to_mission_log_view`].
    pub fn set_player_progression(&mut self, level: u32, xp_percent: u8) -> &mut Self {
        let lvl = level.max(1);
        let pct = xp_percent.min(100);
        if self.player_level != lvl || self.player_xp_percent != pct {
            self.player_level = lvl;
            self.player_xp_percent = pct;
            self.bump_revision();
        }
        self
    }

    /// Configures whether elemental trials strictly require matching elemental/Slag-amp hits
    /// (default `true`; setting `false` allows any kill as a softlock-safe fallback).
    pub fn set_strict_elemental_match(&mut self, strict: bool) -> &mut Self {
        if self.strict_elemental_match != strict {
            self.strict_elemental_match = strict;
            self.bump_revision();
        }
        self
    }

    /// Whether elemental trials strictly reject wrong-element damage/kills.
    pub const fn strict_elemental_match(&self) -> bool {
        self.strict_elemental_match
    }

    /// Configures whether wrong-element hits on the firing-range dummy are treated as **IMMUNE**
    /// (`0.0` effective damage applied to HP/shield, keeping the target alive for the matching
    /// element while emitting immunity feedback; mirrors `Sanctuary_Dynamic.upk` `CharClass_TargetDummy*`
    /// `Behavior_CompareObject` gating; `UNVERIFIED` in live game). Defaults to `false` to preserve
    /// existing host behavior for callers expecting kill-and-reset retries.
    pub fn set_elemental_immunity_mode(&mut self, enabled: bool) -> &mut Self {
        if self.elemental_immunity_mode != enabled {
            self.elemental_immunity_mode = enabled;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_elemental_immunity_mode`].
    pub fn with_elemental_immunity_mode(mut self, enabled: bool) -> Self {
        self.set_elemental_immunity_mode(enabled);
        self
    }

    /// True when wrong-element hits against the active range dummy are resisted as immune (`0` dmg).
    pub const fn elemental_immunity_mode(&self) -> bool {
        self.elemental_immunity_mode
    }

    /// Evaluates whether `hit_element` bypasses or triggers elemental immunity on `trial`'s
    /// firing-range target dummy (`UNVERIFIED` in live game; mirrors `CharClass_TargetDummy*`
    /// `Behavior_CompareObject` checks in `Sanctuary_Dynamic.upk`).
    pub const fn evaluate_dummy_element_immunity(
        trial: RockPaperGenocideElement,
        hit_element: DamageElement,
        was_slagged_before: bool,
    ) -> DummyElementalImmunityResult {
        match trial {
            RockPaperGenocideElement::Fire => {
                if matches!(hit_element, DamageElement::Fire) {
                    DummyElementalImmunityResult::MatchingElement
                } else {
                    DummyElementalImmunityResult::ImmuneWrongElement
                }
            }
            RockPaperGenocideElement::Shock => {
                if matches!(hit_element, DamageElement::Shock) {
                    DummyElementalImmunityResult::MatchingElement
                } else {
                    DummyElementalImmunityResult::ImmuneWrongElement
                }
            }
            RockPaperGenocideElement::Corrosive => {
                if matches!(hit_element, DamageElement::Corrosive) {
                    DummyElementalImmunityResult::MatchingElement
                } else {
                    DummyElementalImmunityResult::ImmuneWrongElement
                }
            }
            RockPaperGenocideElement::Slag => match hit_element {
                DamageElement::Slag => DummyElementalImmunityResult::SlagCoatingPrime,
                _ if was_slagged_before => DummyElementalImmunityResult::SlagAmplifiedFollowUp,
                _ => DummyElementalImmunityResult::ImmuneWrongElement,
            },
        }
    }

    /// Peeks pending Marcus borrowed-weapon ammo refills without draining them.
    pub fn pending_ammo_refills(&self) -> &[BorrowedWeaponAmmoRefill] {
        &self.pending_ammo_refills
    }

    /// Drains queued [`BorrowedWeaponAmmoRefill`]s emitted by Marcus during active elemental trials.
    pub fn drain_ammo_refills(&mut self) -> Vec<BorrowedWeaponAmmoRefill> {
        std::mem::take(&mut self.pending_ammo_refills)
    }

    /// Queues an immediate free ammo refill (and ensures the active stage's borrowed pistol is
    /// lent) when a Rock, Paper, Genocide stage is in progress (`GoToRange` or `KillTargetWithFire`).
    /// Returns `None` outside active stages (`UNVERIFIED` host stand-in).
    pub fn request_marcus_ammo_refill(&mut self) -> Option<BorrowedWeaponAmmoRefill> {
        if self.all_trials_complete() {
            return None;
        }
        if !matches!(
            self.active_stage(),
            SanctuaryFireMissionStage::GoToRange | SanctuaryFireMissionStage::KillTargetWithFire
        ) {
            return None;
        }
        let elem = self.active_element;
        if self.borrowed_weapon != Some(elem) {
            self.grant_borrowed_weapon_for(elem);
        }
        let spec = elem.borrowed_weapon_spec();
        let refill = BorrowedWeaponAmmoRefill {
            item_id: spec.item_id,
            trial: elem,
            magazine_rounds: spec.clip_size,
            reserve_rounds: spec.clip_size.saturating_mul(10),
            reason: "marcus_range_ammo_refill",
        };
        self.pending_ammo_refills.push(refill.clone());
        self.bump_revision();
        Some(refill)
    }

    /// Automatic low-ammo safeguard during active firing-range stages: when Maya's borrowed pistol
    /// has `clip_remaining == 0` and `reserve_remaining < spec.clip_size`, automatically tops up
    /// magazine + reserve ammo so the firing-range trial can never softlock (`UNVERIFIED`).
    pub fn on_borrowed_weapon_ammo_state(
        &mut self,
        clip_remaining: u32,
        reserve_remaining: u32,
    ) -> Option<BorrowedWeaponAmmoRefill> {
        if self.all_trials_complete()
            || self.active_stage() != SanctuaryFireMissionStage::KillTargetWithFire
        {
            return None;
        }
        let elem = self.active_element;
        let spec = elem.borrowed_weapon_spec();
        if clip_remaining == 0 && reserve_remaining < spec.clip_size {
            let refill = BorrowedWeaponAmmoRefill {
                item_id: spec.item_id,
                trial: elem,
                magazine_rounds: spec.clip_size,
                reserve_rounds: spec.clip_size.saturating_mul(10),
                reason: "auto_low_ammo_top_up",
            };
            self.pending_ammo_refills.push(refill.clone());
            self.bump_revision();
            Some(refill)
        } else {
            None
        }
    }

    /// Evaluates all turn-in gate preconditions against Marcus's counter without mutating state
    /// (`UNVERIFIED` host stand-in).
    pub fn evaluate_turn_in_gate(
        &self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> RockPaperGenocideTurnInGate {
        if self.all_trials_complete() {
            return RockPaperGenocideTurnInGate::AllTrialsComplete;
        }
        let elem = self.active_element;
        let rec = &self.records[elem.index()];
        if rec.turned_in {
            return RockPaperGenocideTurnInGate::AlreadyTurnedIn(elem);
        }
        if rec.stage != SanctuaryFireMissionStage::ReadyToTurnIn {
            return RockPaperGenocideTurnInGate::ObjectiveIncomplete {
                element: elem,
                stage: rec.stage,
            };
        }
        let Some(dist) = distance_v3(eye, self.giver_location) else {
            return RockPaperGenocideTurnInGate::NotInRange {
                distance_uu: f64::INFINITY,
                max_distance_uu: GIVER_INTERACTION_DISTANCE_UU,
            };
        };
        if dist > GIVER_INTERACTION_DISTANCE_UU {
            return RockPaperGenocideTurnInGate::NotInRange {
                distance_uu: dist,
                max_distance_uu: GIVER_INTERACTION_DISTANCE_UU,
            };
        }
        if !self.is_aiming_at_giver(eye, rot) {
            return RockPaperGenocideTurnInGate::NotAimingAtGiver;
        }
        let (pending_xp, pending_credits) = self.pending_turn_in_rewards();
        RockPaperGenocideTurnInGate::Ready {
            element: elem,
            pending_xp,
            pending_credits,
        }
    }

    /// Configures whether each elemental stage requires defeating (killing) the target dummy with
    /// the required elemental mechanic (`true`) vs accepting non-lethal elemental damage/procs
    /// (`false`, default for [`Self::new`]; `true` for [`Self::new_chained_four_stage`]).
    pub fn set_require_kill(&mut self, require_kill: bool) -> &mut Self {
        if self.require_kill != require_kill {
            self.require_kill = require_kill;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_require_kill`].
    pub fn with_require_kill(mut self, require_kill: bool) -> Self {
        self.set_require_kill(require_kill);
        self
    }

    /// True when stages require killing the target dummy with the required elemental mechanic.
    pub const fn require_kill(&self) -> bool {
        self.require_kill
    }

    /// Configures whether killing the target dummy with the wrong element (or unslagged in Stage 4)
    /// immediately resets the dummy for retry without stalling (`true` by default).
    pub fn set_auto_reset_on_wrong_kill(&mut self, auto_reset: bool) -> &mut Self {
        if self.auto_reset_on_wrong_kill != auto_reset {
            self.auto_reset_on_wrong_kill = auto_reset;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_auto_reset_on_wrong_kill`].
    pub fn with_auto_reset_on_wrong_kill(mut self, auto_reset: bool) -> Self {
        self.set_auto_reset_on_wrong_kill(auto_reset);
        self
    }

    /// Configures progression pacing (`PerTrialTurnIn` vs `ChainedFourStage`).
    pub fn set_progression_mode(&mut self, mode: RockPaperGenocideProgressionMode) -> &mut Self {
        if self.progression_mode != mode {
            self.progression_mode = mode;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_progression_mode`].
    pub fn with_progression_mode(mut self, mode: RockPaperGenocideProgressionMode) -> Self {
        self.set_progression_mode(mode);
        self
    }

    /// Active progression pacing mode.
    pub const fn progression_mode(&self) -> RockPaperGenocideProgressionMode {
        self.progression_mode
    }

    /// Sets the default auto-respawn delay used by [`Self::spawn_active_dummy_at_anchor`] and
    /// stage auto-advances (`None` disables timer-based respawn; non-finite/non-positive becomes
    /// `None`).
    pub fn set_default_respawn_delay(&mut self, delay_sec: Option<f32>) -> &mut Self {
        let clean = delay_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
        if self.default_respawn_delay_sec != clean {
            self.default_respawn_delay_sec = clean;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_default_respawn_delay`].
    pub fn with_default_respawn_delay(mut self, delay_sec: Option<f32>) -> Self {
        self.set_default_respawn_delay(delay_sec);
        self
    }

    /// Currently active elemental trial (`Fire`, `Shock`, `Corrosive`, or `Slag`).
    pub const fn active_element(&self) -> RockPaperGenocideElement {
        self.active_element
    }

    /// 1-based stage number (`1..=4`) for the currently active elemental trial.
    pub const fn stage_number(&self) -> u8 {
        self.active_element.stage_number()
    }

    /// Total number of elemental trials (`4`).
    pub const fn total_stages(&self) -> u8 {
        RockPaperGenocideElement::ALL.len() as u8
    }

    /// Compact stage checklist counter (`"1/4"`..`"4/4"`).
    pub fn stage_checklist_tag(&self) -> String {
        format!("{}/{}", self.stage_number(), self.total_stages())
    }

    /// Actor path ID of the currently active elemental stage's firing-range target dummy.
    pub const fn active_dummy_id(&self) -> &'static str {
        self.active_element.dummy_id()
    }

    /// True when `actor_id` matches the currently active stage's target dummy ID.
    pub fn is_active_dummy_id(&self, actor_id: &str) -> bool {
        actor_id == self.active_element.dummy_id()
    }

    /// Current firing-range dummy state (`UNVERIFIED`).
    pub const fn dummy_state(&self) -> RangeDummyTrialState {
        self.dummy_state
    }

    /// Lifecycle stage of the currently active elemental trial.
    pub const fn active_stage(&self) -> SanctuaryFireMissionStage {
        self.records[self.active_element.index()].stage
    }

    /// Per-element progress and payout record.
    pub const fn record(&self, element: RockPaperGenocideElement) -> &RockPaperGenocideStageRecord {
        &self.records[element.index()]
    }

    /// Number of elemental stages whose firing-range objective has been satisfied (`0..=4`).
    pub fn completed_stage_count(&self) -> u8 {
        self.records
            .iter()
            .filter(|r| {
                matches!(
                    r.stage,
                    SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
                )
            })
            .count() as u8
    }

    /// Number of elemental trials turned in (`0..=4`).
    pub fn completed_trial_count(&self) -> u8 {
        self.records.iter().filter(|r| r.turned_in).count() as u8
    }

    /// True once all four elemental trials (`Fire`, `Shock`, `Corrosive`, `Slag`) have been
    /// completed and turned in.
    pub fn all_trials_complete(&self) -> bool {
        self.records.iter().all(|r| r.turned_in)
    }

    /// Completion persistence flag: `true` once all four stages are turned in (or restored as
    /// complete from an `OWSV` / `.sav` mission record) so Sanctuary never re-offers the finished
    /// questline.
    pub const fn completion_persisted(&self) -> bool {
        self.completion_persisted
    }

    /// Drop-in compatibility alias for [`Self::completion_persisted`].
    pub const fn turn_in_claimed(&self) -> bool {
        self.completion_persisted
    }

    /// Cumulative XP granted across all turned-in elemental trials.
    pub const fn total_xp_awarded(&self) -> u32 {
        self.total_xp_awarded
    }

    /// Cumulative cash/credits granted across all turned-in elemental trials.
    pub const fn total_credits_awarded(&self) -> u32 {
        self.total_credits_awarded
    }

    /// Cumulative `(xp, credits)` claimed across all turn-ins.
    pub const fn claimed_rewards(&self) -> (u32, u32) {
        (self.total_xp_awarded, self.total_credits_awarded)
    }

    /// Most recent corrective wrong-element or Slag-swap hint, if any (`UNVERIFIED`).
    pub fn last_hint(&self) -> Option<&str> {
        self.last_hint.as_deref()
    }

    /// Clears any transient wrong-element or Slag-swap hint.
    pub fn clear_hint(&mut self) {
        if self.last_hint.take().is_some() {
            self.bump_revision();
        }
    }

    /// Borrowed tutorial pistol descriptor for any specified stage (`Fire`, `Shock`, `Corrosive`,
    /// or `Slag`).
    pub const fn borrowed_weapon_for_stage(
        element: RockPaperGenocideElement,
    ) -> BorrowedMissionWeaponSpec {
        element.borrowed_weapon_spec()
    }

    /// Currently lent borrowed tutorial pistol (`None` before accept and after final turn-in).
    pub fn active_borrowed_weapon(&self) -> Option<BorrowedMissionWeaponSpec> {
        self.borrowed_weapon.map(RockPaperGenocideElement::borrowed_weapon_spec)
    }

    /// Peeks pending borrowed-weapon grant/reclaim actions without draining them.
    pub fn pending_borrowed_weapon_actions(&self) -> &[BorrowedWeaponAction] {
        &self.pending_weapon_actions
    }

    /// Drains queued [`BorrowedWeaponAction`]s (`Grant` / `Reclaim`) emitted since the last drain
    /// so `play.rs` can synchronize Maya's loadout cleanly without leaking mission weapons.
    pub fn drain_borrowed_weapon_actions(&mut self) -> Vec<BorrowedWeaponAction> {
        std::mem::take(&mut self.pending_weapon_actions)
    }

    /// Monotonic revision counter bumped on every state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Active mission title for the current stage (from [`ExtractedMissionDef`] or neutral fallback).
    pub fn active_mission_title(&self) -> &str {
        self.title_for(self.active_element)
    }

    /// Active objective title carrying the `[1/4]`..`[4/4]` stage progress tag (`UNVERIFIED`).
    pub fn active_objective_title(&self) -> String {
        format!(
            "{} [{}]",
            self.title_for(self.active_element),
            self.stage_checklist_tag()
        )
    }

    /// Full 4-stage checklist (`1/4` Fire, `2/4` Shock, `3/4` Corrosive, `4/4` Slag) for HUD and
    /// Mission Log rendering (`UNVERIFIED`).
    pub fn stage_checklist(&self) -> Vec<RockPaperGenocideChecklistEntry> {
        let all_done = self.all_trials_complete();
        RockPaperGenocideElement::ALL
            .iter()
            .map(|&elem| {
                let rec = &self.records[elem.index()];
                let completed = matches!(
                    rec.stage,
                    SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
                );
                let active = !all_done
                    && elem == self.active_element
                    && matches!(
                        rec.stage,
                        SanctuaryFireMissionStage::GoToRange
                            | SanctuaryFireMissionStage::KillTargetWithFire
                    );
                RockPaperGenocideChecklistEntry {
                    stage_number: elem.stage_number(),
                    element: elem,
                    label: format!(
                        "{}/4: {}",
                        elem.stage_number(),
                        self.objective_label_for(elem)
                    ),
                    completed,
                    active,
                }
            })
            .collect()
    }

    /// Title for `element` (from [`ExtractedMissionDef`] when supplied, else neutral fallback).
    pub fn title_for(&self, element: RockPaperGenocideElement) -> &str {
        self.definitions[element.index()]
            .as_ref()
            .map(|d| d.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| element.fallback_title())
    }

    /// Objective label for `element` (from [`ExtractedMissionDef`] when supplied, else neutral fallback).
    pub fn objective_label_for(&self, element: RockPaperGenocideElement) -> &str {
        if let Some(def) = self.definitions[element.index()].as_ref() {
            let obj = if def.objectives.len() >= 2 {
                Some(&def.objectives[1])
            } else {
                def.objectives.first()
            };
            if let Some(o) = obj {
                if !o.progress_message.is_empty() {
                    return o.progress_message.as_str();
                }
                if !o.name.is_empty() {
                    return o.name.as_str();
                }
            }
        }
        element.fallback_objective_label()
    }

    /// Reward XP for `element` (from [`ExtractedMissionDef`] if `> 0`, else clean-room fallback).
    pub fn reward_xp_for(&self, element: RockPaperGenocideElement) -> u32 {
        self.definitions[element.index()]
            .as_ref()
            .map(|d| d.xp)
            .filter(|&xp| xp > 0)
            .unwrap_or_else(|| element.default_reward_xp())
    }

    /// Reward credits for `element` (from [`ExtractedMissionDef`] if `> 0`, else clean-room fallback).
    pub fn reward_credits_for(&self, element: RockPaperGenocideElement) -> u32 {
        self.definitions[element.index()]
            .as_ref()
            .map(|d| d.credits)
            .filter(|&c| c > 0)
            .unwrap_or_else(|| element.default_reward_credits())
    }

    /// Pending `(xp, credits)` payable on the next Marcus turn-in (`PerTrialTurnIn`: active trial's
    /// payout; `ChainedFourStage`: sum of all 4 unclaimed trials' payouts).
    pub fn pending_turn_in_rewards(&self) -> (u32, u32) {
        if self.all_trials_complete() {
            return (0, 0);
        }
        match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => {
                let elem = self.active_element;
                if self.records[elem.index()].turned_in {
                    return (0, 0);
                }
                (self.reward_xp_for(elem), self.reward_credits_for(elem))
            }
            RockPaperGenocideProgressionMode::ChainedFourStage => {
                let mut xp = 0u32;
                let mut credits = 0u32;
                for elem in RockPaperGenocideElement::ALL {
                    if !self.records[elem.index()].turned_in {
                        xp = xp.saturating_add(self.reward_xp_for(elem));
                        credits = credits.saturating_add(self.reward_credits_for(elem));
                    }
                }
                (xp, credits)
            }
        }
    }

    /// Active world-space waypoint switching deterministically between Marcus's counter (for
    /// accept/turn-in) and the firing-range / TargetDummy anchor (during active elemental stages),
    /// returning `None` once all 4 trials are turned in (`UNVERIFIED`).
    pub fn active_waypoint(&self) -> Option<RockPaperGenocideWaypoint> {
        if self.all_trials_complete() {
            return None;
        }
        let elem = self.active_element;
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::MarcusAccept,
                world_pos: self.giver_location,
                label: self.giver_name.clone(),
                landmark_kind: "eligible",
            }),
            SanctuaryFireMissionStage::GoToRange => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::TargetDummy(elem),
                world_pos: self.range_center,
                label: FALLBACK_GO_TO_RANGE_LABEL.to_string(),
                landmark_kind: "objective",
            }),
            SanctuaryFireMissionStage::KillTargetWithFire => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::TargetDummy(elem),
                world_pos: self.target_dummy_location,
                label: format!(
                    "{}/4: {}",
                    elem.stage_number(),
                    self.objective_label_for(elem)
                ),
                landmark_kind: "objective",
            }),
            SanctuaryFireMissionStage::ReadyToTurnIn => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::MarcusTurnIn,
                world_pos: self.giver_location,
                label: format!("Turn In to {}", self.giver_name),
                landmark_kind: "turnin",
            }),
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Convenience `[f32; 3]` active waypoint world coordinates for drop-in use in
    /// `PlayWorld::active_waypoint_world_uu`.
    pub fn active_waypoint_world_uu(&self) -> Option<[f32; 3]> {
        let wp = self.active_waypoint()?;
        if !all_finite_v3(wp.world_pos) {
            return None;
        }
        Some(v3_to_f32(wp.world_pos))
    }

    fn is_aiming_at_giver(&self, eye: [f64; 3], rot: Rotator) -> bool {
        let Some(dist) = distance_v3(eye, self.giver_location) else {
            return false;
        };
        if dist > GIVER_INTERACTION_DISTANCE_UU {
            return false;
        }
        if dist <= 1.0e-6 {
            return true;
        }
        let fwd = rotator_axes(rot)[0];
        if !all_finite_v3(fwd) {
            return false;
        }
        let dx = (self.giver_location[0] - eye[0]) / dist;
        let dy = (self.giver_location[1] - eye[1]) / dist;
        let dz = (self.giver_location[2] - eye[2]) / dist;
        let cos_angle = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
        cos_angle.is_finite() && cos_angle >= GIVER_AIM_CONE_COS
    }

    fn compute_reward_drop_pos(&self, player_eye: [f64; 3]) -> [f64; 3] {
        let mut drop = self.giver_location;
        if all_finite_v3(player_eye) {
            let dx = player_eye[0] - self.giver_location[0];
            let dy = player_eye[1] - self.giver_location[1];
            let horiz_sq = dx * dx + dy * dy;
            if horiz_sq.is_finite() && horiz_sq > 1.0e-6 {
                let horiz = sqrt_f64(horiz_sq);
                let step = REWARD_DROP_FORWARD_OFFSET_UU.min(horiz * 0.5);
                let nx = self.giver_location[0] + (dx / horiz) * step;
                let ny = self.giver_location[1] + (dy / horiz) * step;
                if nx.is_finite() && ny.is_finite() {
                    drop[0] = nx;
                    drop[1] = ny;
                }
            }
        }
        drop
    }

    fn grant_borrowed_weapon_for(&mut self, element: RockPaperGenocideElement) {
        if let Some(prev) = self.borrowed_weapon.take() {
            if prev == element {
                self.borrowed_weapon = Some(element);
                return;
            }
            self.pending_weapon_actions.push(BorrowedWeaponAction::Reclaim {
                item_id: prev.borrowed_weapon_item_id(),
                trial: prev,
            });
        }
        self.borrowed_weapon = Some(element);
        self.pending_weapon_actions
            .push(BorrowedWeaponAction::Grant(element.borrowed_weapon_spec()));
    }

    fn reclaim_active_borrowed_weapon(&mut self) -> Option<&'static str> {
        let prev = self.borrowed_weapon.take()?;
        let item_id = prev.borrowed_weapon_item_id();
        self.pending_weapon_actions.push(BorrowedWeaponAction::Reclaim {
            item_id,
            trial: prev,
        });
        Some(item_id)
    }

    /// Returns the contextual Marcus interaction prompt when Maya is within
    /// [`GIVER_INTERACTION_DISTANCE_UU`] (`350 uu`) and aiming within [`GIVER_AIM_CONE_COS`].
    pub fn aim_prompt(&self, eye: [f64; 3], rot: Rotator) -> Option<String> {
        if self.all_trials_complete() || !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => Some("Accept Mission".to_string()),
            SanctuaryFireMissionStage::GoToRange
            | SanctuaryFireMissionStage::KillTargetWithFire => {
                Some(format!("Talk to {}", self.giver_name))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => Some("Turn In Mission".to_string()),
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Accepts the currently active elemental trial (`NotStarted -> GoToRange`), queuing Marcus's
    /// borrowed training pistol grant for this stage. Returns `false` if already started or all
    /// trials are already complete.
    pub fn accept_active_trial(&mut self) -> bool {
        if self.all_trials_complete() {
            return false;
        }
        let elem = self.active_element;
        let idx = elem.index();
        if self.records[idx].stage != SanctuaryFireMissionStage::NotStarted {
            return false;
        }
        self.records[idx].stage = SanctuaryFireMissionStage::GoToRange;
        self.dummy_state = RangeDummyTrialState::Idle;
        self.last_hint = None;
        self.grant_borrowed_weapon_for(elem);
        self.bump_revision();
        true
    }

    /// Advances `GoToRange -> KillTargetWithFire` once Maya steps inside the firing-range zone and
    /// transitions the dummy into [`RangeDummyTrialState::ElementalActive`].
    pub fn on_player_position(&mut self, loc: [f64; 3]) -> bool {
        let elem = self.active_element;
        let idx = elem.index();
        if self.records[idx].stage != SanctuaryFireMissionStage::GoToRange {
            return false;
        }
        let Some(dist) = distance_v3(loc, self.range_center) else {
            return false;
        };
        if dist <= self.range_radius {
            self.records[idx].stage = SanctuaryFireMissionStage::KillTargetWithFire;
            self.dummy_state = RangeDummyTrialState::ElementalActive(elem);
            if self.borrowed_weapon != Some(elem) {
                self.grant_borrowed_weapon_for(elem);
            }
            if elem == RockPaperGenocideElement::Slag {
                self.last_hint = Some(elem.borrowed_weapon_spec().usage_instruction.to_string());
            }
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Drop-in range-entry helper: advances `GoToRange -> KillTargetWithFire` when Maya enters the
    /// firing range AND spawns the active stage's strictly non-hostile TargetDummy at
    /// [`Self::target_dummy_location`] (stripping any hostile skirmishers from Sanctuary's range).
    pub fn on_player_position_with_range(
        &mut self,
        loc: [f64; 3],
        range: &mut SanctuaryRangeCombatState,
    ) -> bool {
        let entered = self.on_player_position(loc);
        if entered {
            let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
        }
        entered
    }

    /// Spawns (or resets) the strictly non-hostile range target dummy (`hostile = false`,
    /// `can_attack = false`) configured for [`Self::active_element`] inside `range` at `location`
    /// with optional auto-respawn delay, clearing any stale prior-stage dummies and hostile
    /// combatants so Sanctuary remains a safe hub (`UNVERIFIED`).
    pub fn spawn_active_dummy(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        location: [f64; 3],
        respawn_delay_sec: Option<f32>,
    ) -> bool {
        let elem = self.active_element;
        let loc = sanitize_v3(location, self.target_dummy_location);
        range.remove_hostile_combatants();
        range.clear_elemental_trial_dummies();
        let spawned = range.spawn_elemental_trial_dummy(elem, loc, respawn_delay_sec);
        if spawned {
            self.dummy_state = if self.active_stage() == SanctuaryFireMissionStage::KillTargetWithFire
            {
                RangeDummyTrialState::ElementalActive(elem)
            } else {
                RangeDummyTrialState::Targetable
            };
            self.bump_revision();
        }
        spawned
    }

    /// Convenience variant of [`Self::spawn_active_dummy`] using [`Self::target_dummy_location`].
    pub fn spawn_active_dummy_at_anchor(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        respawn_delay_sec: Option<f32>,
    ) -> bool {
        self.spawn_active_dummy(range, self.target_dummy_location, respawn_delay_sec)
    }

    /// Synchronizes [`Self::dummy_state`] and Sanctuary range safety with `range` after each
    /// `SanctuaryRangeCombatState::step` (`UNVERIFIED`):
    /// - strips any hostile combatants from Sanctuary's safe firing range,
    /// - ensures the active stage's non-hostile TargetDummy exists while `KillTargetWithFire`,
    /// - transitions `Resetting -> ElementalActive` once a respawn completes,
    /// - clears `SlagPrimed` back to `ElementalActive(Slag)` if the Slag debuff timed out.
    pub fn sync_with_range(&mut self, range: &mut SanctuaryRangeCombatState) {
        range.remove_hostile_combatants();
        if self.active_stage() != SanctuaryFireMissionStage::KillTargetWithFire {
            return;
        }
        let elem = self.active_element;
        let dummy_id = elem.dummy_id();
        match range.combatant_by_id(dummy_id) {
            None => {
                let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
            }
            Some(d) if !d.alive => {
                if d.respawn_delay_sec.is_none() {
                    if range.respawn_combatant_now(dummy_id) {
                        self.dummy_state = RangeDummyTrialState::ElementalActive(elem);
                        self.bump_revision();
                    }
                } else {
                    let rem = sanitize_non_negative_f32(d.respawn_remaining_sec, 0.0);
                    let next_state = RangeDummyTrialState::Resetting { remaining_sec: rem };
                    if self.dummy_state != next_state {
                        self.dummy_state = next_state;
                        self.bump_revision();
                    }
                }
            }
            Some(d) => {
                let slagged = d.is_slagged();
                let next_state = if elem == RockPaperGenocideElement::Slag && slagged {
                    RangeDummyTrialState::SlagPrimed
                } else {
                    RangeDummyTrialState::ElementalActive(elem)
                };
                if self.dummy_state != next_state {
                    self.dummy_state = next_state;
                    self.bump_revision();
                }
            }
        }
    }

    fn complete_active_objective(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        trial: RockPaperGenocideElement,
        was_kill: bool,
    ) -> Option<RockPaperGenocideElement> {
        let idx = trial.index();
        if was_kill {
            self.records[idx].objective_kills = self.records[idx].objective_kills.saturating_add(1);
        }
        self.last_hint = None;
        match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => {
                self.records[idx].stage = SanctuaryFireMissionStage::ReadyToTurnIn;
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                None
            }
            RockPaperGenocideProgressionMode::ChainedFourStage => {
                if let Some(next_elem) = trial.next() {
                    self.records[idx].stage = SanctuaryFireMissionStage::Complete;
                    self.active_element = next_elem;
                    self.records[next_elem.index()].stage =
                        SanctuaryFireMissionStage::KillTargetWithFire;
                    self.grant_borrowed_weapon_for(next_elem);
                    let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
                    self.dummy_state = RangeDummyTrialState::ElementalActive(next_elem);
                    if next_elem == RockPaperGenocideElement::Slag {
                        self.last_hint =
                            Some(next_elem.borrowed_weapon_spec().usage_instruction.to_string());
                    }
                    Some(next_elem)
                } else {
                    self.records[idx].stage = SanctuaryFireMissionStage::ReadyToTurnIn;
                    self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                    None
                }
            }
        }
    }

    /// Applies an elemental shot against the active trial's firing-range dummy in `range`, returning
    /// structured vulnerability, DoT/Slag proc, wrong-element hint, and objective-progression
    /// feedback (`UNVERIFIED`).
    ///
    /// - **Fire** (`1/4`): Flesh dummy (`1.5x` Fire multiplier).
    /// - **Shock** (`2/4`): Shielded dummy (`2.0x` Shock vs shield).
    /// - **Corrosive** (`3/4`): Armored dummy (`1.5x` Corrosive vs armor).
    /// - **Slag** (`4/4`): Flesh dummy; first a `Slag` hit primes [`RangeDummyTrialState::SlagPrimed`],
    ///   then a non-Slag follow-up benefits from [`SLAG_DAMAGE_MULTIPLIER`] (`2.0x`).
    ///
    /// When [`Self::require_kill`] is `true` (e.g. [`Self::new_chained_four_stage`]), each stage
    /// completes only upon killing the dummy with its required elemental mechanic. Wrong-element
    /// hits/kills never advance the stage, emit a crisp `wrong_element_hint`, and cleanly reset
    /// the dummy on lethal mistakes so the firing range never stalls.
    #[allow(clippy::too_many_arguments)]
    pub fn register_dummy_hit(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        raw_damage: f64,
        element: DamageElement,
        is_critical: bool,
        status_dps: f64,
        status_chance: f32,
        hit_world_pos: Option<[f64; 3]>,
    ) -> Option<ElementalRangeHitFeedback> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let trial = self.active_element;
        let dummy_id = trial.dummy_id();
        let (was_slagged_before, had_shield_before, armor_before) = {
            let d = range.combatant_by_id(dummy_id)?;
            if !d.can_take_hits() {
                return None;
            }
            (
                d.is_slagged(),
                d.max_shield > 0.0 && d.shield > 0.0,
                d.armor_kind,
            )
        };

        if matches!(self.dummy_state, RangeDummyTrialState::Resetting { .. }) {
            self.dummy_state = RangeDummyTrialState::ElementalActive(trial);
        }

        let idx = trial.index();
        let active_for_objective =
            self.records[idx].stage == SanctuaryFireMissionStage::KillTargetWithFire;

        // Opt-in elemental immunity gate (`CharClass_TargetDummy*` `Behavior_CompareObject` parity;
        // `UNVERIFIED` in live game): wrong-element shots (or unslagged non-Slag shots on Stage 4)
        // deal 0 damage and emit crisp IMMUNE feedback without ever killing or stalling the dummy.
        if self.elemental_immunity_mode && active_for_objective && self.strict_elemental_match {
            match Self::evaluate_dummy_element_immunity(trial, element, was_slagged_before) {
                DummyElementalImmunityResult::ImmuneWrongElement => {
                    self.records[idx].wrong_element_hits =
                        self.records[idx].wrong_element_hits.saturating_add(1);
                    let hint = if trial == RockPaperGenocideElement::Slag {
                        "IMMUNE: Target is not slagged — coat with Marcus's Slag pistol first, then swap to a non-Slag weapon!"
                            .to_string()
                    } else {
                        format!(
                            "IMMUNE ({element:?}): Only {:?} damages this range target.",
                            trial.required_element()
                        )
                    };
                    self.last_hint = Some(hint.clone());
                    self.bump_revision();
                    return Some(ElementalRangeHitFeedback {
                        trial,
                        hit_element: element,
                        damage_dealt: 0.0,
                        effectiveness_multiplier: 0.0,
                        is_effective_match: false,
                        dot_or_slag_applied: false,
                        slag_amp_triggered: false,
                        objective_completed: false,
                        dummy_killed: false,
                        dummy_state: self.dummy_state,
                        feedback_toast: hint.clone(),
                        wrong_element_hint: Some(hint),
                        advanced_to_next_element: None,
                        dummy_reset_for_retry: false,
                        shield_broken: false,
                    });
                }
                DummyElementalImmunityResult::SlagCoatingPrime => {
                    // Prevent a high-damage Slag shot from prematurely killing the Stage 4 dummy
                    // before the player swaps to a non-Slag weapon.
                    let hp_headroom = range.combatant_by_id(dummy_id).map_or(1.0, |d| {
                        let gap = d.hp - 1.0;
                        if gap > 0.05 {
                            gap
                        } else {
                            (d.hp * 0.25).max(0.01)
                        }
                    });
                    let safe_slag_dmg = raw_damage.min(hp_headroom).max(0.01);
                    let dmg_ev = range.apply_elemental_damage(
                        dummy_id,
                        safe_slag_dmg,
                        DamageElement::Slag,
                        is_critical,
                        0.0,
                        status_chance.max(1.0),
                        hit_world_pos,
                    )?;
                    self.records[idx].elemental_hits =
                        self.records[idx].elemental_hits.saturating_add(1);
                    self.records[idx].dot_or_slag_procs =
                        self.records[idx].dot_or_slag_procs.saturating_add(1);
                    self.dummy_state = RangeDummyTrialState::SlagPrimed;
                    let toast =
                        "Target slagged — switch to a non-Slag weapon for 2x damage".to_string();
                    self.last_hint = Some(toast.clone());
                    self.bump_revision();
                    return Some(ElementalRangeHitFeedback {
                        trial,
                        hit_element: DamageElement::Slag,
                        damage_dealt: f64::from(dmg_ev.amount),
                        effectiveness_multiplier: 1.0,
                        is_effective_match: true,
                        dot_or_slag_applied: true,
                        slag_amp_triggered: false,
                        objective_completed: false,
                        dummy_killed: false,
                        dummy_state: self.dummy_state,
                        feedback_toast: toast,
                        wrong_element_hint: None,
                        advanced_to_next_element: None,
                        dummy_reset_for_retry: false,
                        shield_broken: dmg_ev.shield_broken,
                    });
                }
                DummyElementalImmunityResult::MatchingElement
                | DummyElementalImmunityResult::SlagAmplifiedFollowUp => {}
            }
        }

        let effectiveness_multiplier = if was_slagged_before && element != DamageElement::Slag {
            let surface_mult = if had_shield_before {
                element.multiplier_vs_shield()
            } else {
                element.multiplier_vs_armor_kind(armor_before)
            };
            surface_mult * SLAG_DAMAGE_MULTIPLIER
        } else if had_shield_before {
            element.multiplier_vs_shield()
        } else {
            element.multiplier_vs_armor_kind(armor_before)
        };

        let dmg_ev = range.apply_elemental_damage(
            dummy_id,
            raw_damage,
            element,
            is_critical,
            status_dps,
            status_chance,
            hit_world_pos,
        )?;

        let (dot_or_slag_applied, is_slagged_after) = match range.combatant_by_id(dummy_id) {
            Some(d) if d.alive => match element {
                DamageElement::Fire => (d.is_burning(), d.is_slagged()),
                DamageElement::Shock => (d.is_electrocuted(), d.is_slagged()),
                DamageElement::Corrosive => (d.is_corroding(), d.is_slagged()),
                DamageElement::Slag => (d.is_slagged(), d.is_slagged()),
                DamageElement::Kinetic | DamageElement::Explosive => (false, d.is_slagged()),
            },
            _ => (false, false),
        };

        let slag_amp_triggered = was_slagged_before && element != DamageElement::Slag;
        let is_effective_match = match trial {
            RockPaperGenocideElement::Fire => element == DamageElement::Fire,
            RockPaperGenocideElement::Shock => element == DamageElement::Shock,
            RockPaperGenocideElement::Corrosive => element == DamageElement::Corrosive,
            RockPaperGenocideElement::Slag => {
                (element == DamageElement::Slag && !dmg_ev.killed) || slag_amp_triggered
            }
        };

        let mut objective_completed = false;

        if is_effective_match {
            self.records[idx].elemental_hits = self.records[idx].elemental_hits.saturating_add(1);
        } else {
            self.records[idx].wrong_element_hits =
                self.records[idx].wrong_element_hits.saturating_add(1);
        }
        if dot_or_slag_applied {
            self.records[idx].dot_or_slag_procs =
                self.records[idx].dot_or_slag_procs.saturating_add(1);
        }
        if slag_amp_triggered {
            self.records[idx].slag_amp_hits = self.records[idx].slag_amp_hits.saturating_add(1);
        }
        if dmg_ev.shield_broken {
            self.records[idx].shield_breaks = self.records[idx].shield_breaks.saturating_add(1);
        }

        if active_for_objective {
            if self.require_kill {
                match trial {
                    RockPaperGenocideElement::Fire => {
                        if (element == DamageElement::Fire && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Shock => {
                        if (element == DamageElement::Shock && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Corrosive => {
                        if (element == DamageElement::Corrosive && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Slag => {
                        if (slag_amp_triggered && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        } else if element == DamageElement::Slag
                            && !dmg_ev.killed
                            && (dot_or_slag_applied || is_slagged_after)
                        {
                            self.dummy_state = RangeDummyTrialState::SlagPrimed;
                        }
                    }
                }
            } else {
                match trial {
                    RockPaperGenocideElement::Fire => {
                        if (element == DamageElement::Fire
                            && (dot_or_slag_applied
                                || dmg_ev.killed
                                || effectiveness_multiplier > 1.0))
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Shock => {
                        if (element == DamageElement::Shock
                            && (dmg_ev.shield_broken
                                || dot_or_slag_applied
                                || dmg_ev.killed
                                || had_shield_before))
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Corrosive => {
                        if (element == DamageElement::Corrosive
                            && (dot_or_slag_applied
                                || dmg_ev.killed
                                || effectiveness_multiplier > 1.0))
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Slag => {
                        if slag_amp_triggered || (!self.strict_elemental_match && dmg_ev.killed) {
                            objective_completed = true;
                        } else if element == DamageElement::Slag
                            && !dmg_ev.killed
                            && (dot_or_slag_applied || is_slagged_after)
                        {
                            self.dummy_state = RangeDummyTrialState::SlagPrimed;
                        }
                    }
                }
            }
        }

        let mut advanced_to_next_element = None;
        let mut wrong_element_hint: Option<String> = None;
        let mut dummy_reset_for_retry = false;

        if objective_completed {
            advanced_to_next_element = self.complete_active_objective(range, trial, dmg_ev.killed);
        } else if active_for_objective {
            wrong_element_hint = match trial {
                RockPaperGenocideElement::Slag => {
                    if element == DamageElement::Slag && dmg_ev.killed {
                        Some(
                            "Target defeated by Slag alone — coat with Slag first, then swap to a non-Slag weapon for amplified follow-up damage!"
                                .to_string(),
                        )
                    } else if !was_slagged_before && element != DamageElement::Slag {
                        if dmg_ev.killed {
                            Some(
                                "Unslagged kill does not count — coat the target with Slag first, then swap to a non-Slag weapon! Resetting target."
                                    .to_string(),
                            )
                        } else {
                            Some(
                                "Target is not slagged — coat it with Marcus's Slag pistol first, then swap to a non-Slag weapon!"
                                    .to_string(),
                            )
                        }
                    } else if element == DamageElement::Slag && !is_slagged_after {
                        Some(
                            "Slag did not coat the target yet — fire again with Marcus's Slag pistol to prime Slag."
                                .to_string(),
                        )
                    } else {
                        None
                    }
                }
                _ if !is_effective_match => {
                    if dmg_ev.killed {
                        Some(format!(
                            "Wrong element ({element:?}) — only {:?} defeats this range target! Resetting target.",
                            trial.required_element()
                        ))
                    } else {
                        Some(format!(
                            "Wrong element ({element:?}) — switch to {:?} for this range trial.",
                            trial.required_element()
                        ))
                    }
                }
                _ => None,
            };

            if dmg_ev.killed {
                let has_timer_respawn = range
                    .combatant_by_id(dummy_id)
                    .is_some_and(|d| d.respawn_delay_sec.is_some());
                if self.auto_reset_on_wrong_kill || !has_timer_respawn {
                    dummy_reset_for_retry = range.respawn_combatant_now(dummy_id);
                    range.discard_pending_kills_for(dummy_id);
                    self.dummy_state = RangeDummyTrialState::ElementalActive(trial);
                } else {
                    let rem = range
                        .combatant_by_id(dummy_id)
                        .map_or(0.0, |d| d.respawn_remaining_sec);
                    if rem > 0.0 {
                        self.dummy_state = RangeDummyTrialState::Resetting { remaining_sec: rem };
                    }
                }
            }

            if let Some(ref hint) = wrong_element_hint {
                self.last_hint = Some(hint.clone());
            } else if trial == RockPaperGenocideElement::Slag
                && self.dummy_state == RangeDummyTrialState::SlagPrimed
            {
                self.last_hint = Some(
                    "Target slagged — switch to a non-Slag weapon for 2x damage".to_string(),
                );
            } else if is_effective_match {
                self.last_hint = None;
            }
        }

        let feedback_toast = if objective_completed {
            if let Some(next_elem) = advanced_to_next_element {
                format!(
                    "Stage {}/4 complete ({:?}) — next stage: {}",
                    trial.stage_number(),
                    trial,
                    self.objective_label_for(next_elem)
                )
            } else {
                format!(
                    "Trial objective complete: {} — return to {}",
                    self.title_for(trial),
                    self.giver_name
                )
            }
        } else if let Some(ref hint) = wrong_element_hint {
            hint.clone()
        } else if trial == RockPaperGenocideElement::Slag
            && self.dummy_state == RangeDummyTrialState::SlagPrimed
        {
            "Target slagged — switch to a non-Slag weapon for 2x damage".to_string()
        } else if dmg_ev.shield_broken && trial == RockPaperGenocideElement::Shock {
            format!(
                "Shield stripped with {:?} ({}x) — finish the target!",
                element,
                fmt_f(effectiveness_multiplier, 2)
            )
        } else if slag_amp_triggered {
            format!(
                "Slag-amplified {:?} hit ({}x) — finish off the slagged target!",
                element,
                fmt_f(effectiveness_multiplier, 2)
            )
        } else if is_effective_match {
            format!(
                "Effective {:?} hit ({}x multiplier)",
                element,
                fmt_f(effectiveness_multiplier, 2)
            )
        } else {
            format!(
                "Ineffective {:?} hit — try {:?} for this range trial",
                element,
                trial.required_element()
            )
        };

        self.bump_revision();
        Some(ElementalRangeHitFeedback {
            trial,
            hit_element: element,
            damage_dealt: f64::from(dmg_ev.amount),
            effectiveness_multiplier,
            is_effective_match,
            dot_or_slag_applied,
            slag_amp_triggered,
            objective_completed,
            dummy_killed: dmg_ev.killed,
            dummy_state: self.dummy_state,
            feedback_toast,
            wrong_element_hint,
            advanced_to_next_element,
            dummy_reset_for_retry,
            shield_broken: dmg_ev.shield_broken,
        })
    }

    /// Processes a [`RangeKillEvent`] drained from [`SanctuaryRangeCombatState::drain_kill_events`]
    /// (for Burn/Electrocute/Corrode DoT kills or external damage kills).
    ///
    /// Strictly idempotent with [`Self::register_dummy_hit`]: returns `None` when the kill does not
    /// belong to the active trial dummy, when the active stage is not `KillTargetWithFire`, or when
    /// `register_dummy_hit` already handled and reset the dummy (`d.alive == true`).
    pub fn on_range_kill(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        kill_ev: &RangeKillEvent,
    ) -> Option<ElementalRangeHitFeedback> {
        let trial = self.active_element;
        if self.active_stage() != SanctuaryFireMissionStage::KillTargetWithFire
            || kill_ev.path != trial.dummy_id()
        {
            return None;
        }
        // If `register_dummy_hit` already reset the dummy for retry, do not double-process.
        if range.combatant_by_id(&kill_ev.path).is_some_and(|d| d.alive) {
            return None;
        }

        let element = kill_ev.killing_element;
        let slag_amp_triggered = kill_ev.was_slagged_at_death && element != DamageElement::Slag;
        let matched = match trial {
            RockPaperGenocideElement::Fire => {
                element == DamageElement::Fire || !self.strict_elemental_match
            }
            RockPaperGenocideElement::Shock => {
                element == DamageElement::Shock || !self.strict_elemental_match
            }
            RockPaperGenocideElement::Corrosive => {
                element == DamageElement::Corrosive || !self.strict_elemental_match
            }
            RockPaperGenocideElement::Slag => slag_amp_triggered || !self.strict_elemental_match,
        };

        let mut advanced_to_next_element = None;
        let mut wrong_element_hint = None;
        let mut dummy_reset_for_retry = false;

        if matched {
            advanced_to_next_element = self.complete_active_objective(range, trial, true);
        } else {
            let idx = trial.index();
            self.records[idx].wrong_element_hits =
                self.records[idx].wrong_element_hits.saturating_add(1);
            let hint = if trial == RockPaperGenocideElement::Slag {
                "Target must be coated with Slag and finished with a non-Slag weapon! Resetting target."
                    .to_string()
            } else {
                format!(
                    "Wrong element ({element:?}) — only {:?} kills advance this stage! Resetting target.",
                    trial.required_element()
                )
            };
            self.last_hint = Some(hint.clone());
            wrong_element_hint = Some(hint);
            if self.auto_reset_on_wrong_kill
                || range
                    .combatant_by_id(trial.dummy_id())
                    .is_none_or(|d| d.respawn_delay_sec.is_none())
            {
                dummy_reset_for_retry = range.respawn_combatant_now(trial.dummy_id());
                self.dummy_state = RangeDummyTrialState::ElementalActive(trial);
            }
        }

        let feedback_toast = if matched {
            if let Some(next_elem) = advanced_to_next_element {
                format!(
                    "Stage {}/4 complete ({:?}) — next stage: {}",
                    trial.stage_number(),
                    trial,
                    self.objective_label_for(next_elem)
                )
            } else {
                format!(
                    "Trial objective complete: {} — return to {}",
                    self.title_for(trial),
                    self.giver_name
                )
            }
        } else {
            wrong_element_hint.clone().unwrap_or_default()
        };

        let effectiveness_multiplier = if slag_amp_triggered { SLAG_DAMAGE_MULTIPLIER } else { 1.0 };
        self.bump_revision();
        Some(ElementalRangeHitFeedback {
            trial,
            hit_element: element,
            damage_dealt: 0.0,
            effectiveness_multiplier,
            is_effective_match: matched,
            dot_or_slag_applied: false,
            slag_amp_triggered,
            objective_completed: matched,
            dummy_killed: true,
            dummy_state: self.dummy_state,
            feedback_toast,
            wrong_element_hint,
            advanced_to_next_element,
            dummy_reset_for_retry,
            shield_broken: false,
        })
    }

    /// Turns in the currently active elemental trial at Marcus (strictly idempotent: awards XP and
    /// credits at most once per elemental trial, reclaims Marcus's borrowed tutorial pistol, and
    /// advances [`Self::active_element`] or marks [`Self::completion_persisted`] when all 4 trials
    /// finish).
    ///
    /// Returns `None` if Maya is out of range / not aiming at Marcus, if the active trial is not in
    /// [`SanctuaryFireMissionStage::ReadyToTurnIn`], or if it was already turned in.
    pub fn try_turn_in(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> Option<RockPaperGenocideTurnInPayout> {
        if !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        let elem = self.active_element;
        let idx = elem.index();
        if self.records[idx].turned_in
            || self.records[idx].stage != SanctuaryFireMissionStage::ReadyToTurnIn
        {
            return None;
        }

        let drop_pos = self.compute_reward_drop_pos(eye);
        let (reward_xp, reward_credits) = match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => {
                let xp = self.reward_xp_for(elem);
                let credits = self.reward_credits_for(elem);
                self.records[idx].stage = SanctuaryFireMissionStage::Complete;
                self.records[idx].turned_in = true;
                self.records[idx].reward_xp_awarded = xp;
                self.records[idx].reward_credits_awarded = credits;
                (xp, credits)
            }
            RockPaperGenocideProgressionMode::ChainedFourStage => {
                let mut sum_xp = 0u32;
                let mut sum_credits = 0u32;
                for stage_elem in RockPaperGenocideElement::ALL {
                    let sidx = stage_elem.index();
                    if !self.records[sidx].turned_in {
                        let xp = self.reward_xp_for(stage_elem);
                        let credits = self.reward_credits_for(stage_elem);
                        self.records[sidx].stage = SanctuaryFireMissionStage::Complete;
                        self.records[sidx].turned_in = true;
                        self.records[sidx].reward_xp_awarded = xp;
                        self.records[sidx].reward_credits_awarded = credits;
                        sum_xp = sum_xp.saturating_add(xp);
                        sum_credits = sum_credits.saturating_add(credits);
                    }
                }
                (sum_xp, sum_credits)
            }
        };

        self.total_xp_awarded = self.total_xp_awarded.saturating_add(reward_xp);
        self.total_credits_awarded = self.total_credits_awarded.saturating_add(reward_credits);
        let reclaimed_weapon_id = self.reclaim_active_borrowed_weapon();
        self.last_hint = None;

        let next_element = match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => elem.next(),
            RockPaperGenocideProgressionMode::ChainedFourStage => None,
        };
        if let Some(next_elem) = next_element {
            self.active_element = next_elem;
            self.dummy_state = RangeDummyTrialState::Idle;
        } else {
            self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
        }
        let all_trials_complete = self.all_trials_complete();
        if all_trials_complete {
            self.completion_persisted = true;
        }
        let status_toast = format!(
            "Mission Complete: {} (+{} XP, +${})",
            self.title_for(elem),
            reward_xp,
            reward_credits
        );

        self.bump_revision();
        Some(RockPaperGenocideTurnInPayout {
            element: elem,
            reward_xp,
            reward_credits,
            reward_drop_pos: drop_pos,
            next_element,
            all_trials_complete,
            reclaimed_weapon_id,
            status_toast,
        })
    }

    /// Range-aware variant of [`Self::try_turn_in`] that also clears the firing-range target dummy
    /// once all four trials complete.
    pub fn try_turn_in_with_range(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
        range: &mut SanctuaryRangeCombatState,
    ) -> Option<RockPaperGenocideTurnInPayout> {
        let payout = self.try_turn_in(eye, rot)?;
        if payout.all_trials_complete {
            range.clear_elemental_trial_dummies();
        }
        Some(payout)
    }

    /// Unified Marcus interaction helper (`NotStarted -> accept`, `ReadyToTurnIn -> idempotent
    /// turn-in`, in-progress -> reminder toast, all complete -> `None`).
    pub fn try_interact_marcus(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> Option<SanctuaryMissionInteraction> {
        if self.all_trials_complete() || !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        let elem = self.active_element;
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => {
                self.accept_active_trial();
                Some(SanctuaryMissionInteraction {
                    accepted: true,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!("Mission Accepted: {}", self.title_for(elem)),
                })
            }
            SanctuaryFireMissionStage::GoToRange => {
                let _ = self.request_marcus_ammo_refill();
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!("Objective: {FALLBACK_GO_TO_RANGE_LABEL}"),
                })
            }
            SanctuaryFireMissionStage::KillTargetWithFire => {
                let _ = self.request_marcus_ammo_refill();
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!(
                        "Objective: {} (Ammo Refilled)",
                        self.objective_label_for(elem)
                    ),
                })
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                let payout = self.try_turn_in(eye, rot)?;
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: true,
                    reward_xp: payout.reward_xp,
                    reward_credits: payout.reward_credits,
                    reward_drop_pos: Some(payout.reward_drop_pos),
                    status_toast: payout.status_toast,
                })
            }
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Drop-in range-aware Marcus interaction helper for `play.rs`:
    /// - on accept: strips any hostile skirmishers and prepares the active non-hostile TargetDummy
    ///   at [`Self::target_dummy_location`],
    /// - on final turn-in: clears the firing-range dummy once all four trials complete.
    pub fn try_interact_marcus_with_range(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
        range: &mut SanctuaryRangeCombatState,
    ) -> Option<SanctuaryMissionInteraction> {
        let interaction = self.try_interact_marcus(eye, rot)?;
        if interaction.accepted {
            let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
        } else if interaction.completed && self.all_trials_complete() {
            range.clear_elemental_trial_dummies();
        }
        Some(interaction)
    }

    /// Exports all four elemental trial records as [`SaveMissionRecord`]s for `OWSV` v1 /
    /// [`PlayerSaveGame`] persistence (`UNVERIFIED` host stand-in).
    pub fn export_save_records(&self) -> Vec<SaveMissionRecord> {
        let all_done = self.all_trials_complete();
        RockPaperGenocideElement::ALL
            .iter()
            .map(|&elem| {
                let rec = &self.records[elem.index()];
                let (status, objective_progress) = match rec.stage {
                    SanctuaryFireMissionStage::NotStarted => {
                        (SaveMissionStatus::NotStarted, vec![0, 0, 0])
                    }
                    SanctuaryFireMissionStage::GoToRange => {
                        (SaveMissionStatus::Active, vec![0, 0, 0])
                    }
                    SanctuaryFireMissionStage::KillTargetWithFire => {
                        (SaveMissionStatus::Active, vec![1, 0, 0])
                    }
                    SanctuaryFireMissionStage::ReadyToTurnIn => {
                        (SaveMissionStatus::ReadyToTurnIn, vec![1, 1, 0])
                    }
                    SanctuaryFireMissionStage::Complete => (
                        SaveMissionStatus::Complete,
                        vec![1, 1, i32::from(rec.turned_in)],
                    ),
                };
                let mut saved = SaveMissionRecord::default();
                saved.mission_path = elem.mission_path().to_string();
                saved.status = status;
                saved.objective_progress = objective_progress;
                saved.active_tracked = self.tracked && !all_done && self.active_element == elem;
                saved
            })
            .collect()
    }

    /// Restores 4-stage progression and [`Self::completion_persisted`] from saved
    /// [`SaveMissionRecord`] entries, returning `true` if at least one Rock, Paper, Genocide record
    /// matched (`UNVERIFIED` host stand-in).
    pub fn restore_from_save_records(&mut self, records: &[SaveMissionRecord]) -> bool {
        let mut matched_any = false;
        let mut tracked_from_save: Option<bool> = None;

        for saved in records {
            let Some(elem) = RockPaperGenocideElement::from_mission_path(&saved.mission_path) else {
                continue;
            };
            matched_any = true;
            let idx = elem.index();
            let stage = match saved.status {
                SaveMissionStatus::NotStarted => SanctuaryFireMissionStage::NotStarted,
                SaveMissionStatus::Active => {
                    if saved.objective_progress.first().copied().unwrap_or(0) >= 1 {
                        SanctuaryFireMissionStage::KillTargetWithFire
                    } else {
                        SanctuaryFireMissionStage::GoToRange
                    }
                }
                SaveMissionStatus::ReadyToTurnIn => SanctuaryFireMissionStage::ReadyToTurnIn,
                SaveMissionStatus::Complete => SanctuaryFireMissionStage::Complete,
            };
            self.records[idx].stage = stage;
            self.records[idx].turned_in = stage == SanctuaryFireMissionStage::Complete
                && saved.objective_progress.get(2).copied().unwrap_or(1) >= 1;
            if saved.active_tracked {
                tracked_from_save = Some(true);
            }
        }

        if !matched_any {
            return false;
        }

        if let Some(t) = tracked_from_save {
            self.tracked = t;
        }

        let next_active = RockPaperGenocideElement::ALL
            .iter()
            .copied()
            .find(|&e| !self.records[e.index()].turned_in && self.records[e.index()].stage != SanctuaryFireMissionStage::Complete)
            .or_else(|| {
                RockPaperGenocideElement::ALL
                    .iter()
                    .copied()
                    .find(|&e| !self.records[e.index()].turned_in)
            })
            .unwrap_or(RockPaperGenocideElement::Slag);

        self.active_element = next_active;
        self.completion_persisted = self.all_trials_complete();
        self.pending_weapon_actions.clear();
        self.last_hint = None;

        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.borrowed_weapon = None;
            }
            SanctuaryFireMissionStage::GoToRange => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.borrowed_weapon = Some(next_active);
            }
            SanctuaryFireMissionStage::KillTargetWithFire => {
                self.dummy_state = RangeDummyTrialState::ElementalActive(next_active);
                self.borrowed_weapon = Some(next_active);
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                self.borrowed_weapon = Some(next_active);
            }
            SanctuaryFireMissionStage::Complete => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                self.borrowed_weapon = None;
            }
        }

        self.bump_revision();
        true
    }

    /// Forces a deterministic stage transition for `--play-script` automation and tests (`UNVERIFIED`).
    pub fn force_stage(
        &mut self,
        element: RockPaperGenocideElement,
        stage: SanctuaryFireMissionStage,
    ) {
        self.active_element = element;
        let idx = element.index();
        self.records[idx].stage = stage;
        self.records[idx].turned_in = stage == SanctuaryFireMissionStage::Complete;
        if stage != SanctuaryFireMissionStage::Complete {
            self.completion_persisted = false;
        } else if self.all_trials_complete() {
            self.completion_persisted = true;
        }
        match stage {
            SanctuaryFireMissionStage::NotStarted => {
                self.dummy_state = RangeDummyTrialState::Idle;
                let _ = self.reclaim_active_borrowed_weapon();
            }
            SanctuaryFireMissionStage::GoToRange => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.grant_borrowed_weapon_for(element);
            }
            SanctuaryFireMissionStage::KillTargetWithFire => {
                self.dummy_state = RangeDummyTrialState::ElementalActive(element);
                self.grant_borrowed_weapon_for(element);
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                if self.borrowed_weapon.is_none() {
                    self.grant_borrowed_weapon_for(element);
                }
            }
            SanctuaryFireMissionStage::Complete => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                let _ = self.reclaim_active_borrowed_weapon();
            }
        }
        self.last_hint = None;
        self.bump_revision();
    }

    /// Produces a read-only [`MissionLogTabView`] snapshot for `Bl2MissionsDriver` /
    /// `StatusMenuTab::MissionLog` showing the 4-stage `1/4`..`4/4` checklist, rewards, and
    /// completion state (`UNVERIFIED`).
    pub fn to_mission_log_view(&self) -> MissionLogTabView {
        let any_started = self
            .records
            .iter()
            .any(|r| r.stage != SanctuaryFireMissionStage::NotStarted);
        if !any_started {
            return MissionLogTabView {
                active_mission_title: String::new(),
                active_mission_summary: String::new(),
                active_mission_level: 0,
                active_mission_reward_xp: 0,
                active_mission_reward_credits: 0,
                objectives: Vec::new(),
                tracked_missions: Vec::new(),
                player_level: self.player_level,
                xp_percent: self.player_xp_percent,
            };
        }

        let elem = self.active_element;
        let all_complete = self.all_trials_complete();
        let active_stage = self.active_stage();
        let mut objectives: Vec<MissionObjectiveView> = self
            .stage_checklist()
            .into_iter()
            .map(|entry| MissionObjectiveView {
                label: entry.label,
                completed: entry.completed,
                optional: false,
                progress: Some((u32::from(entry.completed), 1)),
            })
            .collect();

        if active_stage == SanctuaryFireMissionStage::ReadyToTurnIn || all_complete {
            objectives.push(MissionObjectiveView {
                label: format!("Turn In to {}", self.giver_name),
                completed: all_complete,
                optional: false,
                progress: Some((u32::from(all_complete), 1)),
            });
        }

        let title = if all_complete {
            self.title_for(RockPaperGenocideElement::Slag).to_string()
        } else {
            self.active_objective_title()
        };
        let summary = if active_stage == SanctuaryFireMissionStage::ReadyToTurnIn {
            self.definitions[elem.index()]
                .as_ref()
                .and_then(|d| d.turn_in_description.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or(FALLBACK_TURN_IN_DESCRIPTION)
                .to_string()
        } else if let Some(def) = self.definitions[elem.index()].as_ref() {
            if !def.summary.is_empty() {
                def.summary.clone()
            } else if !def.description.is_empty() {
                def.description.clone()
            } else {
                FALLBACK_MISSION_SUMMARY.to_string()
            }
        } else {
            FALLBACK_MISSION_SUMMARY.to_string()
        };
        let level = self.definitions[elem.index()]
            .as_ref()
            .map(|d| d.level.max(1))
            .unwrap_or_else(|| self.player_level.max(1));
        let (reward_xp, reward_credits) = if all_complete {
            self.claimed_rewards()
        } else {
            self.pending_turn_in_rewards()
        };

        MissionLogTabView {
            active_mission_title: title.clone(),
            active_mission_summary: summary,
            active_mission_level: level,
            active_mission_reward_xp: reward_xp,
            active_mission_reward_credits: reward_credits,
            objectives,
            tracked_missions: vec![MissionEntryView {
                title,
                level,
                completed: all_complete,
                tracked: self.tracked && !all_complete,
            }],
            player_level: self.player_level,
            xp_percent: self.player_xp_percent,
        }
    }

    /// Produces a HUD mission tracker snapshot for the active elemental trial with `[1/4]`..`[4/4]`
    /// stage indicator, active checklist, Slag swap prompt, and wrong-element hint (`UNVERIFIED`).
    pub fn to_hud_tracker(&self) -> Option<MissionTrackerState> {
        if !self.tracked || self.all_trials_complete() {
            return None;
        }
        let elem = self.active_element;
        let title = self.active_objective_title();
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::Complete => None,
            SanctuaryFireMissionStage::GoToRange => Some(MissionTrackerState::new(
                title,
                vec![MissionTrackerLine::new(
                    FALLBACK_GO_TO_RANGE_LABEL,
                    false,
                    false,
                )],
            )),
            SanctuaryFireMissionStage::KillTargetWithFire => {
                let mut lines = match self.progression_mode {
                    RockPaperGenocideProgressionMode::PerTrialTurnIn => vec![
                        MissionTrackerLine::new(FALLBACK_GO_TO_RANGE_LABEL, true, false),
                        MissionTrackerLine::new(self.objective_label_for(elem), false, false),
                    ],
                    RockPaperGenocideProgressionMode::ChainedFourStage => self
                        .stage_checklist()
                        .into_iter()
                        .take(elem.stage_number() as usize)
                        .map(|entry| MissionTrackerLine::new(entry.label, entry.completed, false))
                        .collect(),
                };
                if elem == RockPaperGenocideElement::Slag
                    && self.dummy_state == RangeDummyTrialState::SlagPrimed
                {
                    lines.push(MissionTrackerLine::new(
                        "Target Slagged — strike with non-Slag weapon",
                        false,
                        true,
                    ));
                } else if let Some(hint) = self.last_hint.as_deref() {
                    lines.push(MissionTrackerLine::new(hint, false, true));
                }
                Some(MissionTrackerState::new(title, lines))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                let lines = match self.progression_mode {
                    RockPaperGenocideProgressionMode::PerTrialTurnIn => vec![
                        MissionTrackerLine::new(FALLBACK_GO_TO_RANGE_LABEL, true, false),
                        MissionTrackerLine::new(self.objective_label_for(elem), true, false),
                    ],
                    RockPaperGenocideProgressionMode::ChainedFourStage => self
                        .stage_checklist()
                        .into_iter()
                        .map(|entry| MissionTrackerLine::new(entry.label, entry.completed, false))
                        .collect(),
                };
                let mut state = MissionTrackerState::new(title, lines);
                state.turn_in = true;
                Some(state)
            }
        }
    }

    /// Produces dynamic tactical-map landmarks for the active elemental trial, mirroring
    /// [`Self::active_waypoint`] (`UNVERIFIED`).
    pub fn map_landmarks(&self) -> Vec<MapLandmark> {
        let Some(wp) = self.active_waypoint() else {
            return Vec::new();
        };
        let label = match wp.target {
            RockPaperGenocideWaypointTarget::MarcusAccept
            | RockPaperGenocideWaypointTarget::MarcusTurnIn => self.giver_name.clone(),
            RockPaperGenocideWaypointTarget::TargetDummy(_) => wp.label,
        };
        vec![MapLandmarkView {
            label,
            kind: wp.landmark_kind.to_string(),
            position: v3_to_f32(wp.world_pos),
        }]
    }
}

// ------------------------------------------------------------------------------------------------ Part 3: Outdoor Map Encounter Packs

/// Data-driven definition for one enemy archetype inside a [`MapEncounterPack`] (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapEncounterEnemySpec {
    pub id_suffix: &'static str,
    pub display_name: &'static str,
    pub armor_kind: EnemyArmorKind,
    pub ai_behavior: EnemyAiBehavior,
    pub forward_dist_uu: f32,
    pub lateral_offset_uu: f32,
    pub z_offset_uu: f32,
    pub base_hp_lv1: f64,
    pub base_shield_lv1: f64,
    pub level_offset: i8,
    pub attack_damage_lv1: f32,
    pub attack_interval_sec: f32,
    pub attack_range_uu: f64,
    pub move_speed_uu_per_sec: f64,
    pub tether_radius_uu: f64,
}

/// Data-driven outdoor/hub map encounter pack resolved by [`MapEncounterPack::for_map`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapEncounterPack {
    pub map_key: &'static str,
    pub display_zone: &'static str,
    pub level_range: Option<(u8, u8)>,
    pub is_sanctuary_range: bool,
    pub enemies: &'static [MapEncounterEnemySpec],
}

const ICE_P_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "BullymongSlinger_1",
        display_name: "Bullymong Slinger",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 700.0,
        lateral_offset_uu: -150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 75.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 9.0,
        attack_interval_sec: 1.7,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 120.0,
        tether_radius_uu: 220.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BullymongBrute_1",
        display_name: "Bullymong Brute",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 860.0,
        lateral_offset_uu: 140.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 145.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 14.0,
        attack_interval_sec: 1.4,
        attack_range_uu: 1400.0,
        move_speed_uu_per_sec: 145.0,
        tether_radius_uu: 320.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BanditMarauder_1",
        display_name: "Bandit Marauder",
        armor_kind: EnemyArmorKind::Shielded,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 1080.0,
        lateral_offset_uu: -160.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 85.0,
        base_shield_lv1: 45.0,
        level_offset: 0,
        attack_damage_lv1: 10.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 110.0,
        tether_radius_uu: 240.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BadassMarauder_1",
        display_name: "Badass Marauder",
        armor_kind: EnemyArmorKind::Armored,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 1260.0,
        lateral_offset_uu: 140.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 150.0,
        base_shield_lv1: 90.0,
        level_offset: 1,
        attack_damage_lv1: 16.0,
        attack_interval_sec: 1.3,
        attack_range_uu: 1600.0,
        move_speed_uu_per_sec: 105.0,
        tether_radius_uu: 240.0,
    },
];

const GLACIAL_P_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "BullymongMonglet_1",
        display_name: "Bullymong Monglet",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 680.0,
        lateral_offset_uu: -130.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 50.0,
        base_shield_lv1: 0.0,
        level_offset: -1,
        attack_damage_lv1: 7.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1200.0,
        move_speed_uu_per_sec: 140.0,
        tether_radius_uu: 260.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BullymongMonglet_2",
        display_name: "Bullymong Monglet",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 820.0,
        lateral_offset_uu: 140.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 55.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 7.5,
        attack_interval_sec: 1.6,
        attack_range_uu: 1300.0,
        move_speed_uu_per_sec: 125.0,
        tether_radius_uu: 220.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "AdultBullymong_1",
        display_name: "Adult Bullymong",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 1020.0,
        lateral_offset_uu: 0.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 110.0,
        base_shield_lv1: 0.0,
        level_offset: 1,
        attack_damage_lv1: 11.0,
        attack_interval_sec: 1.45,
        attack_range_uu: 1350.0,
        move_speed_uu_per_sec: 135.0,
        tether_radius_uu: 280.0,
    },
];

const SOUTHERN_SHELF_P_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "BanditMarauder_1",
        display_name: "Bandit Marauder",
        armor_kind: EnemyArmorKind::Shielded,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 740.0,
        lateral_offset_uu: -150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 85.0,
        base_shield_lv1: 45.0,
        level_offset: -1,
        attack_damage_lv1: 10.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 110.0,
        tether_radius_uu: 240.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BanditPsycho_1",
        display_name: "Bandit Psycho",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 860.0,
        lateral_offset_uu: 150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 75.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 12.0,
        attack_interval_sec: 1.35,
        attack_range_uu: 1350.0,
        move_speed_uu_per_sec: 155.0,
        tether_radius_uu: 320.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BanditBruiser_1",
        display_name: "Bandit Bruiser",
        armor_kind: EnemyArmorKind::Armored,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 1100.0,
        lateral_offset_uu: 0.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 130.0,
        base_shield_lv1: 0.0,
        level_offset: 1,
        attack_damage_lv1: 14.0,
        attack_interval_sec: 1.65,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 95.0,
        tether_radius_uu: 200.0,
    },
];

const GENERIC_PANDORA_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "Marauder_1",
        display_name: "Marauder",
        armor_kind: EnemyArmorKind::Shielded,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 760.0,
        lateral_offset_uu: -150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 85.0,
        base_shield_lv1: 45.0,
        level_offset: 0,
        attack_damage_lv1: 10.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 110.0,
        tether_radius_uu: 240.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "Psycho_1",
        display_name: "Psycho",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 900.0,
        lateral_offset_uu: 150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 75.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 12.0,
        attack_interval_sec: 1.35,
        attack_range_uu: 1350.0,
        move_speed_uu_per_sec: 150.0,
        tether_radius_uu: 300.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "ArmoredNomad_1",
        display_name: "Armored Nomad",
        armor_kind: EnemyArmorKind::Armored,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 1140.0,
        lateral_offset_uu: 0.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 125.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 13.0,
        attack_interval_sec: 1.6,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 100.0,
        tether_radius_uu: 210.0,
    },
];

fn normalize_map_name(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let tail = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = tail.to_ascii_lowercase();
    lower.strip_suffix(".upk").unwrap_or(&lower).to_string()
}

impl MapEncounterPack {
    /// Resolves the encounter pack for `map_name` using case-insensitive map matching
    /// (`Ice_P`, `Glacial_P`, `SouthernShelf_P`, `Sanctuary_P`, or generic Pandora Skirmisher
    /// fallback for any other map; `UNVERIFIED` host stand-in).
    pub fn for_map(map_name: &str) -> Self {
        match normalize_map_name(map_name).as_str() {
            "ice_p" => Self {
                map_key: "Ice_P",
                display_zone: "Three Horns Divide",
                level_range: None,
                is_sanctuary_range: false,
                enemies: ICE_P_ENEMIES,
            },
            "glacial_p" => Self {
                map_key: "Glacial_P",
                display_zone: "Windshear Waste",
                level_range: Some((1, 2)),
                is_sanctuary_range: false,
                enemies: GLACIAL_P_ENEMIES,
            },
            "southernshelf_p" => Self {
                map_key: "SouthernShelf_P",
                display_zone: "Southern Shelf",
                level_range: Some((3, 5)),
                is_sanctuary_range: false,
                enemies: SOUTHERN_SHELF_P_ENEMIES,
            },
            "sanctuary_p" => Self {
                map_key: "Sanctuary_P",
                display_zone: "Sanctuary",
                level_range: None,
                is_sanctuary_range: true,
                enemies: &[],
            },
            _ => Self {
                map_key: "PandoraSkirmisher",
                display_zone: "Pandora Frontier",
                level_range: None,
                is_sanctuary_range: false,
                enemies: GENERIC_PANDORA_ENEMIES,
            },
        }
    }
}

// ------------------------------------------------------------------------------------------------ Part 4: 6-Vault-Hunter Action Skill Runtime

/// Action skill kind for all 6 playable Vault Hunters (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ActiveActionSkillKind {
    #[default]
    Phaselock,
    SabreTurret,
    Gunzerking,
    Decepti0n,
    Deathtrap,
    BuzzAxeRampage,
}

impl ActiveActionSkillKind {
    /// Default `(active_duration_s, cooldown_duration_s)` baseline for this Vault Hunter action
    /// skill (`UNVERIFIED` host stand-in).
    pub const fn base_timings(self) -> (f32, f32) {
        match self {
            Self::Phaselock => (PHASELOCK_DURATION_SEC, PHASELOCK_COOLDOWN_SEC),
            Self::SabreTurret => (SABRE_TURRET_DURATION_SEC, SABRE_TURRET_COOLDOWN_SEC),
            Self::Gunzerking => (GUNZERKING_DURATION_SEC, GUNZERKING_COOLDOWN_SEC),
            Self::Decepti0n => (DECEPTION_DURATION_SEC, DECEPTION_COOLDOWN_SEC),
            Self::Deathtrap => (DEATHTRAP_DURATION_SEC, DEATHTRAP_COOLDOWN_SEC),
            Self::BuzzAxeRampage => (
                BUZZ_AXE_RAMPAGE_DURATION_SEC,
                BUZZ_AXE_RAMPAGE_COOLDOWN_SEC,
            ),
        }
    }

    /// Display name for HUD status toasts (`UNVERIFIED` host stand-in).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Phaselock => "Phaselock",
            Self::SabreTurret => "Sabre Turret",
            Self::Gunzerking => "Gunzerking",
            Self::Decepti0n => "Decepti0n",
            Self::Deathtrap => "Deathtrap",
            Self::BuzzAxeRampage => "Buzz Axe Rampage",
        }
    }
}

/// Event returned when [`ActionSkillRuntime::activate`] starts an action skill (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ActionSkillActivateEvent {
    pub kind: ActiveActionSkillKind,
    pub duration_s: f32,
    pub cooldown_s: f32,
    pub deployable_pos: Option<[f32; 3]>,
    /// Fractional instant heal granted on activation (e.g. `0.50` for Gunzerking).
    pub instant_heal_fraction: f32,
    pub stealth_entered: bool,
    pub status_toast: String,
}

/// Per-step report produced by [`ActionSkillRuntime::step`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActionSkillStepReport {
    /// Autonomous shots/strikes fired this step by `SabreTurret` or `Deathtrap`.
    pub shots_fired: u32,
    /// Total post-multiplier damage dealt by autonomous deployable attacks this step.
    pub damage_dealt: f32,
    /// Number of combatants killed by autonomous deployable attacks this step.
    pub kills: u32,
    /// Fractional max-health regeneration ticked this step (e.g. Gunzerking `3.5%/s * dt`).
    pub health_regen_fraction: f32,
    /// Ammo units regenerated this step (e.g. Gunzerking `1.5/s * dt`).
    pub ammo_regen_delta: f32,
    /// VFX tracer endpoints `[origin, target]` emitted by `SabreTurret` or `Deathtrap` this step.
    pub tracers: Vec<[[f32; 3]; 2]>,
    /// True on the step the active duration expired and transitioned to cooldown.
    pub skill_ended: bool,
    /// True on the step the cooldown finished and the skill became ready again.
    pub cooldown_ready: bool,
}

/// Self-contained, deterministic 6-Vault-Hunter action skill runtime (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ActionSkillRuntime {
    pub kind: ActiveActionSkillKind,
    pub active_remaining_s: f32,
    pub active_duration_s: f32,
    pub cooldown_remaining_s: f32,
    pub cooldown_duration_s: f32,
    pub deployable_pos: Option<[f32; 3]>,
    pub fire_accum_s: f32,
    pub shots_fired: u32,
    pub kills_during_skill: u32,
    /// Optional positive override for deployable per-hit damage (`0.0` uses per-skill default).
    deployable_damage_override: f64,
}

impl Default for ActionSkillRuntime {
    fn default() -> Self {
        Self::new(ActiveActionSkillKind::Phaselock)
    }
}

impl ActionSkillRuntime {
    /// Creates a ready-to-activate runtime for `kind`.
    pub fn new(kind: ActiveActionSkillKind) -> Self {
        let (duration, cooldown) = kind.base_timings();
        Self {
            kind,
            active_remaining_s: 0.0,
            active_duration_s: duration,
            cooldown_remaining_s: 0.0,
            cooldown_duration_s: cooldown,
            deployable_pos: None,
            fire_accum_s: 0.0,
            shots_fired: 0,
            kills_during_skill: 0,
            deployable_damage_override: 0.0,
        }
    }

    /// Optional builder overriding autonomous deployable (`SabreTurret` / `Deathtrap`) base damage
    /// for level-scaled Wave 2 integration (`UNVERIFIED`).
    pub fn with_deployable_damage(mut self, damage: f64) -> Self {
        self.deployable_damage_override = sanitize_non_negative_f64(damage, 0.0);
        self
    }

    /// Resets active/cooldown timers and clears any deployable without changing `kind`.
    pub fn reset(&mut self) {
        self.active_remaining_s = 0.0;
        self.cooldown_remaining_s = 0.0;
        self.deployable_pos = None;
        self.fire_accum_s = 0.0;
        self.shots_fired = 0;
        self.kills_during_skill = 0;
    }

    /// True while the action skill is currently active.
    pub fn is_active(&self) -> bool {
        self.active_remaining_s.is_finite() && self.active_remaining_s > 0.0
    }

    /// True while the action skill is recharging on cooldown (not active).
    pub fn is_on_cooldown(&self) -> bool {
        !self.is_active()
            && self.cooldown_remaining_s.is_finite()
            && self.cooldown_remaining_s > 0.0
    }

    /// True when the action skill is neither active nor on cooldown.
    pub fn is_ready(&self) -> bool {
        !self.is_active() && !self.is_on_cooldown()
    }

    /// Remaining active fraction in `0.0..=1.0` while active, or `None` when inactive
    /// (for unified HUD active-bar reporting).
    pub fn active_fraction(&self) -> Option<f32> {
        if !self.is_active()
            || !self.active_duration_s.is_finite()
            || self.active_duration_s <= 0.0
        {
            return None;
        }
        Some((self.active_remaining_s / self.active_duration_s).clamp(0.0, 1.0))
    }

    /// Remaining cooldown fraction in `0.0..=1.0` (`1.0` immediately on cooldown start, `0.0`
    /// when ready or active).
    pub fn cooldown_fraction(&self) -> f32 {
        if !self.is_on_cooldown()
            || !self.cooldown_duration_s.is_finite()
            || self.cooldown_duration_s <= 0.0
        {
            return 0.0;
        }
        (self.cooldown_remaining_s / self.cooldown_duration_s).clamp(0.0, 1.0)
    }

    /// Elapsed active fraction in `0.0..=1.0` (`0.0` at activation -> `1.0` at expiry).
    pub fn active_elapsed_fraction(&self) -> f32 {
        match self.active_fraction() {
            Some(rem) => (1.0 - rem).clamp(0.0, 1.0),
            None => 0.0,
        }
    }

    /// True while Zer0's `Decepti0n` stealth cloak is active.
    pub fn stealth_active(&self) -> bool {
        self.kind == ActiveActionSkillKind::Decepti0n && self.is_active()
    }

    /// True while Salvador's `Gunzerking` dual-wield buff is active.
    pub fn is_dual_wielding(&self) -> bool {
        self.kind == ActiveActionSkillKind::Gunzerking && self.is_active()
    }

    /// Current fire-rate multiplier (`1.45` while Gunzerking, `1.0` otherwise; `UNVERIFIED`).
    pub fn fire_rate_multiplier(&self) -> f32 {
        if self.is_dual_wielding() {
            GUNZERKING_FIRE_RATE_MULT
        } else {
            1.0
        }
    }

    /// Current ramped `(gun_mult, melee_mult)` for `Decepti0n` (`1.0..=3.0x` gun / `1.0..=6.5x`
    /// melee over the active duration), or `(1.0, 1.0)` when `Decepti0n` stealth is inactive.
    pub fn deception_damage_multipliers(&self) -> (f32, f32) {
        if !self.stealth_active() {
            return (1.0, 1.0);
        }
        let t = self.active_elapsed_fraction();
        let gun = 1.0 + (DECEPTION_MAX_GUN_DAMAGE_MULT - 1.0) * t;
        let melee = 1.0 + (DECEPTION_MAX_MELEE_DAMAGE_MULT - 1.0) * t;
        (gun, melee)
    }

    /// Current gun damage multiplier (`1.25` while Gunzerking, ramped `1.0..=3.0` while in
    /// Decepti0n stealth, `1.0` otherwise; `UNVERIFIED`).
    pub fn gun_damage_multiplier(&self) -> f32 {
        if self.is_dual_wielding() {
            GUNZERKING_DAMAGE_MULT
        } else if self.stealth_active() {
            self.deception_damage_multipliers().0
        } else {
            1.0
        }
    }

    /// Current melee damage multiplier (`3.5` (`+250%`) while Buzz Axe Rampage is active, ramped
    /// `1.0..=6.5` while in Decepti0n stealth, `1.0` otherwise; `UNVERIFIED`).
    pub fn melee_damage_multiplier(&self) -> f32 {
        if self.is_active() && self.kind == ActiveActionSkillKind::BuzzAxeRampage {
            BUZZ_AXE_RAMPAGE_MELEE_MULT
        } else if self.stealth_active() {
            self.deception_damage_multipliers().1
        } else {
            1.0
        }
    }

    /// Current movement speed multiplier (`1.33` (`+33%`) while Buzz Axe Rampage is active, `1.0`
    /// otherwise; `UNVERIFIED`).
    pub fn move_speed_multiplier(&self) -> f32 {
        if self.is_active() && self.kind == ActiveActionSkillKind::BuzzAxeRampage {
            BUZZ_AXE_RAMPAGE_MOVE_SPEED_MULT
        } else {
            1.0
        }
    }

    /// Activates the requested Vault Hunter action skill (`UNVERIFIED` host stand-in).
    pub fn activate(
        &mut self,
        kind: ActiveActionSkillKind,
        player_pos: [f32; 3],
        player_yaw_rad: f32,
        cooldown_mult: f32,
        duration_bonus_s: f32,
    ) -> Result<ActionSkillActivateEvent, &'static str> {
        if !all_finite_v3_f32(player_pos) || !player_yaw_rad.is_finite() {
            return Err("non-finite player transform");
        }
        if self.is_active() {
            return Err("action skill already active");
        }
        if self.is_on_cooldown() {
            return Err("action skill on cooldown");
        }

        let clean_cd_mult = if cooldown_mult.is_finite() && cooldown_mult > 0.0 {
            cooldown_mult.clamp(0.1, 4.0)
        } else {
            1.0
        };
        let clean_dur_bonus = if duration_bonus_s.is_finite() {
            duration_bonus_s.clamp(-10.0, 60.0)
        } else {
            0.0
        };

        let (base_dur, base_cd) = kind.base_timings();
        let duration_s = (base_dur + clean_dur_bonus).clamp(0.5, 180.0);
        let cooldown_s = (base_cd * clean_cd_mult).clamp(0.5, 300.0);

        let fwd_x = cos_f64(f64::from(player_yaw_rad));
        let fwd_y = sin_f64(f64::from(player_yaw_rad));
        if !fwd_x.is_finite() || !fwd_y.is_finite() {
            return Err("non-finite player facing");
        }

        let deployable_pos = match kind {
            ActiveActionSkillKind::SabreTurret => Some([
                (f64::from(player_pos[0]) + fwd_x * f64::from(SABRE_TURRET_DEPLOY_DISTANCE_UU))
                    as f32,
                (f64::from(player_pos[1]) + fwd_y * f64::from(SABRE_TURRET_DEPLOY_DISTANCE_UU))
                    as f32,
                player_pos[2],
            ]),
            ActiveActionSkillKind::Deathtrap => Some([
                (f64::from(player_pos[0]) + fwd_x * f64::from(DEATHTRAP_DEPLOY_DISTANCE_UU))
                    as f32,
                (f64::from(player_pos[1]) + fwd_y * f64::from(DEATHTRAP_DEPLOY_DISTANCE_UU))
                    as f32,
                player_pos[2],
            ]),
            ActiveActionSkillKind::Decepti0n => Some(player_pos),
            ActiveActionSkillKind::Phaselock
            | ActiveActionSkillKind::Gunzerking
            | ActiveActionSkillKind::BuzzAxeRampage => None,
        };
        if let Some(pos) = deployable_pos
            && !all_finite_v3_f32(pos)
        {
            return Err("non-finite deployable position");
        }

        let instant_heal_fraction = match kind {
            ActiveActionSkillKind::Gunzerking => GUNZERKING_INSTANT_HEAL_FRACTION,
            _ => 0.0,
        };

        self.kind = kind;
        self.active_duration_s = duration_s;
        self.active_remaining_s = duration_s;
        self.cooldown_duration_s = cooldown_s;
        self.cooldown_remaining_s = 0.0;
        self.deployable_pos = deployable_pos;
        self.fire_accum_s = 0.0;
        self.shots_fired = 0;
        self.kills_during_skill = 0;

        Ok(ActionSkillActivateEvent {
            kind,
            duration_s,
            cooldown_s,
            deployable_pos,
            instant_heal_fraction,
            stealth_entered: kind == ActiveActionSkillKind::Decepti0n,
            status_toast: format!("{} Activated", kind.display_name()),
        })
    }

    /// Reclaims an active `SabreTurret` early, refunding proportional cooldown
    /// (`remaining / duration * 0.70`) and immediately starting the reduced cooldown (`UNVERIFIED`).
    ///
    /// Returns `Some(refunded_cooldown_seconds)` on success, or `None` if no active `SabreTurret`
    /// is deployed.
    pub fn reclaim_deployable(&mut self) -> Option<f32> {
        if self.kind != ActiveActionSkillKind::SabreTurret || !self.is_active() {
            return None;
        }
        let rem_frac = self.active_fraction().unwrap_or(0.0);
        let refund_frac = (rem_frac * SABRE_TURRET_RECLAIM_REFUND_MAX).clamp(0.0, 1.0);
        let refunded_s = (self.cooldown_duration_s * refund_frac).max(0.0);
        let next_cd = (self.cooldown_duration_s - refunded_s).max(0.0);

        self.active_remaining_s = 0.0;
        self.deployable_pos = None;
        self.fire_accum_s = 0.0;
        self.cooldown_remaining_s = next_cd;
        Some(refunded_s)
    }

    /// Breaks Zer0's `Decepti0n` stealth cloak immediately on attack, returning the ramped
    /// `(gun_mult, melee_mult)` applicable to the breaking attack and starting cooldown (`UNVERIFIED`).
    ///
    /// Returns `(1.0, 1.0)` without mutating state if `Decepti0n` stealth is not active.
    pub fn break_deception_on_attack(&mut self) -> (f32, f32) {
        if !self.stealth_active() {
            return (1.0, 1.0);
        }
        let mults = self.deception_damage_multipliers();
        self.active_remaining_s = 0.0;
        self.deployable_pos = None;
        self.fire_accum_s = 0.0;
        self.cooldown_remaining_s = self.cooldown_duration_s;
        mults
    }

    /// Applies damage-driven cooldown reduction for Krieg's `BuzzAxeRampage` while recharging
    /// (`UNVERIFIED` host stand-in). Returns the cooldown seconds removed (`0.0` otherwise).
    pub fn on_player_damaged(&mut self, dmg: f32) -> f32 {
        if self.kind != ActiveActionSkillKind::BuzzAxeRampage
            || !self.is_on_cooldown()
            || !dmg.is_finite()
            || dmg <= 0.0
        {
            return 0.0;
        }
        let raw_reduction = (dmg * BUZZ_AXE_DAMAGE_COOLDOWN_SEC_PER_HP)
            .clamp(0.0, BUZZ_AXE_MAX_COOLDOWN_REDUCTION_PER_HIT_SEC);
        let applied = raw_reduction.min(self.cooldown_remaining_s);
        self.cooldown_remaining_s = (self.cooldown_remaining_s - applied).max(0.0);
        applied
    }

    /// Records a player kill while an action skill is active (`UNVERIFIED` host stand-in).
    ///
    /// Returns `true` when Krieg's `BuzzAxeRampage` is active (triggering a full health restore
    /// on kill), and `false` otherwise.
    pub fn on_kill_during_skill(&mut self) -> bool {
        if !self.is_active() {
            return false;
        }
        self.kills_during_skill = self.kills_during_skill.saturating_add(1);
        self.kind == ActiveActionSkillKind::BuzzAxeRampage
    }

    fn effective_deployable_damage(&self) -> f64 {
        if self.deployable_damage_override.is_finite() && self.deployable_damage_override > 0.0 {
            return self.deployable_damage_override;
        }
        match self.kind {
            ActiveActionSkillKind::SabreTurret => SABRE_TURRET_BURST_DAMAGE,
            ActiveActionSkillKind::Deathtrap => DEATHTRAP_SHOCK_DAMAGE,
            _ => 0.0,
        }
    }

    fn find_nearest_live_target(
        range: &SanctuaryRangeState,
        origin: [f64; 3],
        max_range_uu: f64,
    ) -> Option<(String, [f64; 3], f64)> {
        if !all_finite_v3(origin) || !max_range_uu.is_finite() || max_range_uu <= 0.0 {
            return None;
        }
        let mut best: Option<(String, [f64; 3], f64)> = None;
        for c in range.combatants() {
            if !c.alive || !all_finite_v3(c.location) {
                continue;
            }
            let Some(dist) = distance_v3(origin, c.location) else {
                continue;
            };
            if dist > max_range_uu {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, best_d)| dist < *best_d) {
                best = Some((c.id.clone(), c.location, dist));
            }
        }
        best
    }

    /// Advances active timers, autonomous deployable targeting/firing/movement (`SabreTurret` and
    /// `Deathtrap`), `Gunzerking` health/ammo regen ticks, and cooldown recovery by `dt` seconds
    /// (`UNVERIFIED` host stand-in).
    pub fn step(
        &mut self,
        dt: f32,
        player_pos: [f32; 3],
        range: &mut SanctuaryRangeState,
    ) -> ActionSkillStepReport {
        let mut report = ActionSkillStepReport::default();
        if !dt.is_finite() || dt <= 0.0 || !all_finite_v3_f32(player_pos) {
            return report;
        }
        let clean_dt = dt.min(MAX_ACTION_SKILL_STEP_DT_SEC);

        if self.is_active() {
            let active_dt = clean_dt.min(self.active_remaining_s);
            match self.kind {
                ActiveActionSkillKind::Gunzerking => {
                    report.health_regen_fraction =
                        GUNZERKING_HEALTH_REGEN_FRAC_PER_SEC * active_dt;
                    report.ammo_regen_delta = GUNZERKING_AMMO_REGEN_PER_SEC * active_dt;
                }
                ActiveActionSkillKind::SabreTurret => {
                    if let Some(turret_pos_f32) = self.deployable_pos
                        && all_finite_v3_f32(turret_pos_f32)
                    {
                        let turret_origin = [
                            f64::from(turret_pos_f32[0]),
                            f64::from(turret_pos_f32[1]),
                            f64::from(turret_pos_f32[2]),
                        ];
                        self.fire_accum_s = if self.fire_accum_s.is_finite() {
                            self.fire_accum_s + active_dt
                        } else {
                            active_dt
                        };
                        let mut bursts = 0u32;
                        while self.fire_accum_s >= SABRE_TURRET_FIRE_INTERVAL_SEC && bursts < 16 {
                            let Some((target_id, target_loc, _)) = Self::find_nearest_live_target(
                                range,
                                turret_origin,
                                SABRE_TURRET_RANGE_UU,
                            ) else {
                                self.fire_accum_s = SABRE_TURRET_FIRE_INTERVAL_SEC;
                                break;
                            };
                            self.fire_accum_s -= SABRE_TURRET_FIRE_INTERVAL_SEC;
                            bursts += 1;
                            let dmg = self.effective_deployable_damage();
                            if let Some(ev) = range.apply_elemental_damage(
                                &target_id,
                                dmg,
                                DamageElement::Kinetic,
                                false,
                                0.0,
                                0.0,
                                Some(target_loc),
                            ) {
                                self.shots_fired = self.shots_fired.saturating_add(1);
                                report.shots_fired = report.shots_fired.saturating_add(1);
                                report.damage_dealt += ev.amount;
                                if ev.killed {
                                    self.kills_during_skill =
                                        self.kills_during_skill.saturating_add(1);
                                    report.kills = report.kills.saturating_add(1);
                                }
                                report.tracers.push([turret_pos_f32, v3_to_f32(target_loc)]);
                            }
                        }
                    }
                }
                ActiveActionSkillKind::Deathtrap => {
                    let player_f64 = [
                        f64::from(player_pos[0]),
                        f64::from(player_pos[1]),
                        f64::from(player_pos[2]),
                    ];
                    let current_pos = self
                        .deployable_pos
                        .filter(|p| all_finite_v3_f32(*p))
                        .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])
                        .unwrap_or(player_f64);

                    let nearest_engage =
                        Self::find_nearest_live_target(range, current_pos, DEATHTRAP_ENGAGE_RANGE_UU)
                            .or_else(|| {
                                Self::find_nearest_live_target(
                                    range,
                                    player_f64,
                                    DEATHTRAP_ENGAGE_RANGE_UU,
                                )
                            });
                    let anchor = nearest_engage
                        .as_ref()
                        .map(|(_, loc, _)| *loc)
                        .unwrap_or(player_f64);
                    let elapsed_s =
                        (self.active_duration_s - self.active_remaining_s + active_dt).max(0.0);
                    let orbit_angle = f64::from(elapsed_s) * DEATHTRAP_ORBIT_RAD_PER_SEC;
                    let desired = [
                        anchor[0] + cos_f64(orbit_angle) * DEATHTRAP_ORBIT_RADIUS_UU,
                        anchor[1] + sin_f64(orbit_angle) * DEATHTRAP_ORBIT_RADIUS_UU,
                        anchor[2] + 40.0,
                    ];
                    let next_pos = if let Some(dist) = distance_v3(current_pos, desired)
                        && dist > 1.0e-6
                    {
                        let adv = (DEATHTRAP_MOVE_SPEED_UU_PER_SEC * f64::from(active_dt)).min(dist);
                        let ratio = adv / dist;
                        [
                            current_pos[0] + (desired[0] - current_pos[0]) * ratio,
                            current_pos[1] + (desired[1] - current_pos[1]) * ratio,
                            current_pos[2] + (desired[2] - current_pos[2]) * ratio,
                        ]
                    } else {
                        desired
                    };
                    let next_pos_f32 = v3_to_f32(next_pos);
                    self.deployable_pos = Some(next_pos_f32);

                    self.fire_accum_s = if self.fire_accum_s.is_finite() {
                        self.fire_accum_s + active_dt
                    } else {
                        active_dt
                    };
                    let mut strikes = 0u32;
                    while self.fire_accum_s >= DEATHTRAP_ATTACK_INTERVAL_SEC && strikes < 16 {
                        let Some((target_id, target_loc, _)) = Self::find_nearest_live_target(
                            range,
                            next_pos,
                            DEATHTRAP_STRIKE_RANGE_UU,
                        ) else {
                            self.fire_accum_s = DEATHTRAP_ATTACK_INTERVAL_SEC;
                            break;
                        };
                        self.fire_accum_s -= DEATHTRAP_ATTACK_INTERVAL_SEC;
                        strikes += 1;
                        let dmg = self.effective_deployable_damage();
                        if let Some(ev) = range.apply_elemental_damage(
                            &target_id,
                            dmg,
                            DamageElement::Shock,
                            false,
                            DEATHTRAP_SHOCK_DOT_DPS,
                            1.0,
                            Some(target_loc),
                        ) {
                            self.shots_fired = self.shots_fired.saturating_add(1);
                            report.shots_fired = report.shots_fired.saturating_add(1);
                            report.damage_dealt += ev.amount;
                            if ev.killed {
                                self.kills_during_skill =
                                    self.kills_during_skill.saturating_add(1);
                                report.kills = report.kills.saturating_add(1);
                            }
                            report.tracers.push([next_pos_f32, v3_to_f32(target_loc)]);
                        }
                    }
                }
                ActiveActionSkillKind::Phaselock
                | ActiveActionSkillKind::Decepti0n
                | ActiveActionSkillKind::BuzzAxeRampage => {}
            }

            self.active_remaining_s = (self.active_remaining_s - active_dt).max(0.0);
            if self.active_remaining_s <= 1.0e-6 {
                self.active_remaining_s = 0.0;
                self.deployable_pos = None;
                self.fire_accum_s = 0.0;
                self.cooldown_remaining_s = self.cooldown_duration_s;
                report.skill_ended = true;
            }
        } else if self.is_on_cooldown() {
            self.cooldown_remaining_s = (self.cooldown_remaining_s - clean_dt).max(0.0);
            if self.cooldown_remaining_s <= 1.0e-6 {
                self.cooldown_remaining_s = 0.0;
                report.cooldown_ready = true;
            }
        }

        report
    }
}

// ------------------------------------------------------------------------------------------------ Interactive --play 14-Link Vertical-Slice Gate Evaluator (lane WG2)

/// Minimum horizontal XY displacement (uu) from Maya's spawn pose required to credit
/// [`PlaySliceLink::L2WalkAndCollide`] (**UNVERIFIED** host threshold).
pub const PLAY_SLICE_WALK_MIN_DISPLACEMENT_UU: f64 = 10.0;

/// Lower Z sanity bound (uu) below which a pawn is treated as having fallen out of the world
/// (**UNVERIFIED** host guard).
pub const PLAY_SLICE_FALL_FLOOR_Z_UU: f64 = -10_000.0;

/// Ordered 14-link Phase 4 interactive `ow-host --play` vertical-slice gate links (`ROADMAP.md`
/// vertical slice: spawn, walk, aim/ADS, fight, Phaselock, loot, equip, vendor, mission accept &
/// complete, FFYL, Second Wind / bleed-out, New-U respawn, save & fast-travel readiness).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Clean-room `ow-host --play` vertical-slice check
/// (**UNVERIFIED** parity: a passing host suite means "the host did this", never parity with the
/// running Borderlands 2 executable; `AGENTS.md` rule 7).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlaySliceLink {
    /// L1: Maya spawned with a valid non-fly playable view/mover pose.
    L1SpawnMaya,
    /// L2: Maya walked and collided smoothly across the floor without falling through.
    L2WalkAndCollide,
    /// L3: Aim Down Sights (`ADS`) engaged (FOV zoom, ADS viewmodel blend, or scope overlay).
    L3AimAndAds,
    /// L4: Weapon fired in combat and an enemy combatant was defeated.
    L4FightAndKill,
    /// L5: Maya's Phaselock action skill cast (active orb, cast arms action, or cooldown state).
    L5PhaselockCast,
    /// L6: Interactive loot container opened with spawned drops and/or ground loot collected.
    L6LootContainerAndPickup,
    /// L7: Weapon equipped/swapped in inventory or switched across loadout slots.
    L7EquipWeapon,
    /// L8: Interactive vending machine overlay opened and/or transacted.
    L8VendorInteraction,
    /// L9: Sanctuary Fire Mission accepted (`stage != NotStarted` / tracker / accept cue).
    L9MissionAccept,
    /// L10: Sanctuary Fire Mission completed and turned in (`stage == Complete` / complete cue).
    L10MissionComplete,
    /// L11: Maya entered Fight For Your Life (`DownPhase::Downed`).
    L11EnterFfyl,
    /// L12: Recovered via Second Wind or progressed into FFYL Bleed-Out.
    L12SecondWindOrBleedOut,
    /// L13: Completed New-U reconstruction respawn sequence back to `DownPhase::Alive`.
    L13NewURespawn,
    /// L14: Host OWSV v1 save encode/decode round-trip AND Fast Travel station/menu readiness.
    L14SaveAndFastTravelReady,
}

impl PlaySliceLink {
    /// All 14 vertical-slice links in canonical Phase 4 evaluation order.
    pub const ALL: [PlaySliceLink; 14] = [
        PlaySliceLink::L1SpawnMaya,
        PlaySliceLink::L2WalkAndCollide,
        PlaySliceLink::L3AimAndAds,
        PlaySliceLink::L4FightAndKill,
        PlaySliceLink::L5PhaselockCast,
        PlaySliceLink::L6LootContainerAndPickup,
        PlaySliceLink::L7EquipWeapon,
        PlaySliceLink::L8VendorInteraction,
        PlaySliceLink::L9MissionAccept,
        PlaySliceLink::L10MissionComplete,
        PlaySliceLink::L11EnterFfyl,
        PlaySliceLink::L12SecondWindOrBleedOut,
        PlaySliceLink::L13NewURespawn,
        PlaySliceLink::L14SaveAndFastTravelReady,
    ];

    /// 0-based canonical array index (`0..14`).
    pub const fn index(self) -> usize {
        match self {
            Self::L1SpawnMaya => 0,
            Self::L2WalkAndCollide => 1,
            Self::L3AimAndAds => 2,
            Self::L4FightAndKill => 3,
            Self::L5PhaselockCast => 4,
            Self::L6LootContainerAndPickup => 5,
            Self::L7EquipWeapon => 6,
            Self::L8VendorInteraction => 7,
            Self::L9MissionAccept => 8,
            Self::L10MissionComplete => 9,
            Self::L11EnterFfyl => 10,
            Self::L12SecondWindOrBleedOut => 11,
            Self::L13NewURespawn => 12,
            Self::L14SaveAndFastTravelReady => 13,
        }
    }

    /// 1-based canonical link number (`1..=14`).
    pub const fn number(self) -> usize {
        self.index() + 1
    }

    /// Short link code (`"L1"` through `"L14"`).
    pub const fn code(self) -> &'static str {
        match self {
            Self::L1SpawnMaya => "L1",
            Self::L2WalkAndCollide => "L2",
            Self::L3AimAndAds => "L3",
            Self::L4FightAndKill => "L4",
            Self::L5PhaselockCast => "L5",
            Self::L6LootContainerAndPickup => "L6",
            Self::L7EquipWeapon => "L7",
            Self::L8VendorInteraction => "L8",
            Self::L9MissionAccept => "L9",
            Self::L10MissionComplete => "L10",
            Self::L11EnterFfyl => "L11",
            Self::L12SecondWindOrBleedOut => "L12",
            Self::L13NewURespawn => "L13",
            Self::L14SaveAndFastTravelReady => "L14",
        }
    }

    /// Stable machine-readable snake_case link identifier.
    pub const fn id(self) -> &'static str {
        match self {
            Self::L1SpawnMaya => "spawn_maya",
            Self::L2WalkAndCollide => "walk_and_collide",
            Self::L3AimAndAds => "aim_and_ads",
            Self::L4FightAndKill => "fight_and_kill",
            Self::L5PhaselockCast => "phaselock_cast",
            Self::L6LootContainerAndPickup => "loot_container_and_pickup",
            Self::L7EquipWeapon => "equip_weapon",
            Self::L8VendorInteraction => "vendor_interaction",
            Self::L9MissionAccept => "mission_accept",
            Self::L10MissionComplete => "mission_complete",
            Self::L11EnterFfyl => "enter_ffyl",
            Self::L12SecondWindOrBleedOut => "second_wind_or_bleed_out",
            Self::L13NewURespawn => "new_u_respawn",
            Self::L14SaveAndFastTravelReady => "save_and_fast_travel_ready",
        }
    }

    /// Concise human-readable label for summary reports.
    pub const fn label(self) -> &'static str {
        match self {
            Self::L1SpawnMaya => "Spawn Maya",
            Self::L2WalkAndCollide => "Walk & Collide",
            Self::L3AimAndAds => "Aim & ADS",
            Self::L4FightAndKill => "Fight & Kill",
            Self::L5PhaselockCast => "Phaselock Cast",
            Self::L6LootContainerAndPickup => "Loot Container & Pickup",
            Self::L7EquipWeapon => "Equip Weapon",
            Self::L8VendorInteraction => "Vendor Interaction",
            Self::L9MissionAccept => "Mission Accept",
            Self::L10MissionComplete => "Mission Complete",
            Self::L11EnterFfyl => "Enter FFYL",
            Self::L12SecondWindOrBleedOut => "Second Wind / Bleed-Out",
            Self::L13NewURespawn => "New-U Respawn",
            Self::L14SaveAndFastTravelReady => "Save & Fast-Travel Ready",
        }
    }
}

impl fmt::Display for PlaySliceLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.code(), self.id())
    }
}

/// Evaluation outcome for one [`PlaySliceLink`] inside [`PlaySliceGateReport`] (**UNVERIFIED**
/// clean-room `ow-host --play` check).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaySliceLinkOutcome {
    pub link: PlaySliceLink,
    pub passed: bool,
    pub detail: String,
}

impl PlaySliceLinkOutcome {
    /// Constructs a [`PlaySliceLinkOutcome`].
    pub fn new(link: PlaySliceLink, passed: bool, detail: impl Into<String>) -> Self {
        Self {
            link,
            passed,
            detail: detail.into(),
        }
    }
}

/// Full 14-link evaluation report produced by [`PlaySliceGateObserver::finish`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). **UNVERIFIED** host vertical-slice check: passing
/// 14/14 means `ow-host --play` executed every link cleanly, not real-game parity (`AGENTS.md`
/// rule 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaySliceGateReport {
    pub links: Vec<PlaySliceLinkOutcome>,
}

impl PlaySliceGateReport {
    /// Number of vertical-slice links that passed (`0..=total_count()`).
    pub fn passed_count(&self) -> usize {
        self.links.iter().filter(|entry| entry.passed).count()
    }

    /// Total number of evaluated vertical-slice links (normally `14`).
    pub fn total_count(&self) -> usize {
        self.links.len()
    }

    /// True only when at least one link is present and every link passed.
    pub fn all_passed(&self) -> bool {
        !self.links.is_empty() && self.passed_count() == self.total_count()
    }

    /// Ordered list of links that did not pass.
    pub fn failed_links(&self) -> Vec<PlaySliceLink> {
        self.links
            .iter()
            .filter(|entry| !entry.passed)
            .map(|entry| entry.link)
            .collect()
    }

    /// Looks up the recorded outcome for a specific [`PlaySliceLink`].
    pub fn outcome(&self, link: PlaySliceLink) -> Option<&PlaySliceLinkOutcome> {
        self.links.iter().find(|entry| entry.link == link)
    }

    /// Renders a deterministic multi-line summary for logs and test diagnostics.
    pub fn format_summary(&self) -> String {
        let passed = self.passed_count();
        let total = self.total_count();
        let verdict = if self.all_passed() { "PASS" } else { "FAIL" };
        let mut out = format!(
            "ow-host --play 14-link vertical-slice gate (UNVERIFIED host check, not real-game parity): {passed}/{total} {verdict}\n"
        );
        for entry in &self.links {
            let status = if entry.passed { "PASS" } else { "FAIL" };
            out.push_str(&format!(
                "  [{status}] {:>3} {:<26} ({}) - {}\n",
                entry.link.code(),
                entry.link.id(),
                entry.link.label(),
                entry.detail
            ));
        }
        out
    }
}

/// Single newly-unlocked vertical-slice milestone event emitted by [`PlaySliceGateObserver`] for
/// live `ow-host --play` telemetry (`UNVERIFIED` host telemetry; lane W1-SANCTUARY-SLICE-FT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaySliceMilestoneEvent {
    pub link: PlaySliceLink,
    pub step: u64,
    pub detail: String,
}

/// Non-consuming live vertical-slice progress snapshot reported by
/// [`PlaySliceGateObserver::telemetry_snapshot`] for `ow-host --play` overlays and diagnostics
/// (`UNVERIFIED` host telemetry; not real-game parity per `AGENTS.md` rule 7).
#[derive(Debug, Clone, PartialEq)]
pub struct PlaySliceTelemetrySnapshot {
    pub observed_steps: u64,
    pub passed_count: usize,
    pub total_count: usize,
    pub completion_ratio: f32,
    pub all_passed: bool,
    pub next_pending_link: Option<PlaySliceLink>,
    pub last_completed_link: Option<PlaySliceLink>,
    pub completed_links_in_order: Vec<PlaySliceLink>,
    pub milestone_steps: [Option<u64>; 14],
    pub elemental_trials_completed: u8,
    pub elemental_trials_total: u8,
    pub range_hits_recorded: u64,
    pub range_respawns_recorded: u32,
    pub saw_fall_through: bool,
}

impl PlaySliceTelemetrySnapshot {
    /// Renders a single-line live HUD/log telemetry summary using `ow_core::fmt::fmt_f`
    /// (`UNVERIFIED` host diagnostic).
    pub fn compact_hud_line(&self) -> String {
        let pct = if self.completion_ratio.is_finite() {
            (self.completion_ratio * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let next_str = match self.next_pending_link {
            Some(link) => format!("{} {}", link.code(), link.id()),
            None => "COMPLETE".to_string(),
        };
        format!(
            "SLICE {}/{} ({}%) | next: {} | elem: {}/{} | range_hits: {} | respawns: {}",
            self.passed_count,
            self.total_count,
            fmt_f(f64::from(pct), 1),
            next_str,
            self.elemental_trials_completed,
            self.elemental_trials_total,
            self.range_hits_recorded,
            self.range_respawns_recorded
        )
    }

    /// Formats the chronological milestone log of every link unlocked so far (`UNVERIFIED`).
    pub fn format_milestone_log(&self) -> String {
        let mut out = format!(
            "PlaySlice live milestones ({}/{} passed, steps={}):\n",
            self.passed_count, self.total_count, self.observed_steps
        );
        for &link in &self.completed_links_in_order {
            let step = self.milestone_steps[link.index()].unwrap_or(0);
            out.push_str(&format!(
                "  step {:>5}: {} {} ({})\n",
                step,
                link.code(),
                link.id(),
                link.label()
            ));
        }
        out
    }
}

/// Stateful clean-room observer evaluating all 14 Phase 4 interactive `--play` vertical-slice
/// links across [`Snapshot`]s and live [`PlayWorld`] ticks (`lane/wg2-live-play-14link-phase4-gate`,
/// extended with live milestone telemetry by `lane/w1-sanctuary-slice-and-fast-travel`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). **UNVERIFIED** parity check (`AGENTS.md` rule 7):
/// proves `ow-host --play` executed each link end-to-end without asserting real-game parity.
#[derive(Debug, Clone)]
pub struct PlaySliceGateObserver {
    observed_steps: u64,
    outcomes: [Option<String>; 14],
    milestone_steps: [Option<u64>; 14],
    completed_order: Vec<PlaySliceLink>,
    pending_milestone_events: Vec<PlaySliceMilestoneEvent>,
    elemental_trials_completed: u8,
    range_hits_recorded: u64,
    range_respawns_recorded: u32,
    initial_eye: Option<[f64; 3]>,
    initial_mover_loc: Option<[f64; 3]>,
    initial_loadout_revision: Option<u64>,
    initial_weapon_slot: Option<usize>,
    saw_weapon_fire: bool,
    saw_enemy_kill: bool,
    saw_container_open: bool,
    saw_loot_spawned: bool,
    saw_loot_pickup: bool,
    saw_second_wind: bool,
    saw_bleed_out: bool,
    saw_respawn_sequence: bool,
    saw_fast_travel_station: bool,
    saw_fast_travel_menu_open: bool,
    saw_valid_save_roundtrip: bool,
    last_save_summary: Option<String>,
    saw_fall_through: bool,
    last_snapshot_fly: bool,
    last_down_phase: DownPhase,
}

impl Default for PlaySliceGateObserver {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaySliceGateObserver {
    /// Creates a fresh observer with all 14 vertical-slice links pending.
    pub fn new() -> Self {
        Self {
            observed_steps: 0,
            outcomes: std::array::from_fn(|_| None),
            milestone_steps: [None; 14],
            completed_order: Vec::new(),
            pending_milestone_events: Vec::new(),
            elemental_trials_completed: 0,
            range_hits_recorded: 0,
            range_respawns_recorded: 0,
            initial_eye: None,
            initial_mover_loc: None,
            initial_loadout_revision: None,
            initial_weapon_slot: None,
            saw_weapon_fire: false,
            saw_enemy_kill: false,
            saw_container_open: false,
            saw_loot_spawned: false,
            saw_loot_pickup: false,
            saw_second_wind: false,
            saw_bleed_out: false,
            saw_respawn_sequence: false,
            saw_fast_travel_station: false,
            saw_fast_travel_menu_open: false,
            saw_valid_save_roundtrip: false,
            last_save_summary: None,
            saw_fall_through: false,
            last_snapshot_fly: false,
            last_down_phase: DownPhase::Alive,
        }
    }

    /// Number of [`Self::observe_snapshot`] calls recorded so far.
    pub const fn observed_steps(&self) -> u64 {
        self.observed_steps
    }

    /// Returns `true` if `link` has already been satisfied.
    pub fn is_passed(&self, link: PlaySliceLink) -> bool {
        self.outcomes[link.index()].is_some()
    }

    fn record_milestone_unlock(&mut self, link: PlaySliceLink, detail: &str) {
        let idx = link.index();
        if self.milestone_steps[idx].is_none() {
            self.milestone_steps[idx] = Some(self.observed_steps);
            if !self.completed_order.contains(&link) {
                self.completed_order.push(link);
            }
            self.pending_milestone_events.push(PlaySliceMilestoneEvent {
                link,
                step: self.observed_steps,
                detail: detail.to_string(),
            });
        }
    }

    fn mark_passed(&mut self, link: PlaySliceLink, detail: String) {
        let idx = link.index();
        if self.outcomes[idx].is_none() {
            self.record_milestone_unlock(link, &detail);
            self.outcomes[idx] = Some(detail);
        }
    }

    fn set_detail_passed(&mut self, link: PlaySliceLink, detail: String) {
        let idx = link.index();
        if self.outcomes[idx].is_none() {
            self.record_milestone_unlock(link, &detail);
        }
        self.outcomes[idx] = Some(detail);
    }

    fn update_l4_fight_and_kill(&mut self) {
        if self.saw_weapon_fire && self.saw_enemy_kill {
            self.mark_passed(
                PlaySliceLink::L4FightAndKill,
                "weapon fire and enemy defeat observed in live play".to_string(),
            );
        }
    }

    fn update_l6_loot(&mut self) {
        if self.saw_container_open && self.saw_loot_pickup {
            self.set_detail_passed(
                PlaySliceLink::L6LootContainerAndPickup,
                "interactive container opened and ground loot collected".to_string(),
            );
        } else if self.saw_container_open && self.saw_loot_spawned {
            self.mark_passed(
                PlaySliceLink::L6LootContainerAndPickup,
                "interactive container opened with 3D loot drops spawned".to_string(),
            );
        } else if self.saw_loot_pickup {
            self.mark_passed(
                PlaySliceLink::L6LootContainerAndPickup,
                "ground loot pickup collected".to_string(),
            );
        }
    }

    fn update_l12_second_wind_or_bleed_out(&mut self) {
        if self.saw_second_wind && self.saw_bleed_out {
            self.set_detail_passed(
                PlaySliceLink::L12SecondWindOrBleedOut,
                "Second Wind recovery and FFYL bleed-out both observed".to_string(),
            );
        } else if self.saw_second_wind {
            self.mark_passed(
                PlaySliceLink::L12SecondWindOrBleedOut,
                "Second Wind recovery observed from FFYL".to_string(),
            );
        } else if self.saw_bleed_out {
            self.mark_passed(
                PlaySliceLink::L12SecondWindOrBleedOut,
                "FFYL bleed-out transition observed".to_string(),
            );
        }
    }

    fn update_l14_save_and_fast_travel(&mut self, save_detail: Option<&str>) {
        if let Some(s) = save_detail {
            self.last_save_summary = Some(s.to_string());
        }
        if self.saw_valid_save_roundtrip
            && (self.saw_fast_travel_station || self.saw_fast_travel_menu_open)
        {
            let ft_desc = if self.saw_fast_travel_menu_open {
                "Fast Travel station & menu open"
            } else {
                "Fast Travel station registered"
            };
            let detail = match self.last_save_summary.as_deref() {
                Some(s) => format!("{s}; {ft_desc}"),
                None => format!("OWSV v{HOST_SESSION_VERSION} save round-trip ok; {ft_desc}"),
            };
            if self.saw_fast_travel_menu_open {
                self.set_detail_passed(PlaySliceLink::L14SaveAndFastTravelReady, detail);
            } else {
                self.mark_passed(PlaySliceLink::L14SaveAndFastTravelReady, detail);
            }
        }
    }

    fn record_fall_through(&mut self) {
        self.saw_fall_through = true;
        let idx = PlaySliceLink::L2WalkAndCollide.index();
        self.outcomes[idx] = None;
        self.milestone_steps[idx] = None;
        self.completed_order
            .retain(|&link| link != PlaySliceLink::L2WalkAndCollide);
    }

    /// Observes one simulation [`Snapshot`] across all snapshot-visible vertical-slice links.
    pub fn observe_snapshot(&mut self, snap: &Snapshot) {
        self.observed_steps = self.observed_steps.saturating_add(1);

        // L1 Spawn Maya & L2 Walk and Collide (strictly non-fly finite view poses; fall-through revokes L2).
        if let Some(view) = snap.view {
            self.last_snapshot_fly = view.fly;
            if !view.fly {
                if !all_finite_v3_f32(view.eye) || f64::from(view.eye[2]) <= PLAY_SLICE_FALL_FLOOR_Z_UU {
                    self.record_fall_through();
                } else {
                    let eye = [
                        f64::from(view.eye[0]),
                        f64::from(view.eye[1]),
                        f64::from(view.eye[2]),
                    ];
                    if let Some(start) = self.initial_eye {
                        let dx = eye[0] - start[0];
                        let dy = eye[1] - start[1];
                        let sq = dx * dx + dy * dy;
                        if sq.is_finite() && !self.saw_fall_through {
                            let dist = sqrt_f64(sq);
                            if dist >= PLAY_SLICE_WALK_MIN_DISPLACEMENT_UU {
                                self.mark_passed(
                                    PlaySliceLink::L2WalkAndCollide,
                                    format!(
                                        "walked {} uu with finite grounded view Z={}",
                                        fmt_f(dist, 1),
                                        fmt_f(eye[2], 1)
                                    ),
                                );
                            }
                        }
                    } else {
                        self.initial_eye = Some(eye);
                        self.mark_passed(
                            PlaySliceLink::L1SpawnMaya,
                            format!(
                                "spawned playable Maya view at [{}, {}, {}]",
                                fmt_f(eye[0], 1),
                                fmt_f(eye[1], 1),
                                fmt_f(eye[2], 1)
                            ),
                        );
                    }
                }
            }
        }

        // L3 Aim and ADS (ignore Front-End Main Menu stage camera FOV).
        let gameplay_fov_active = snap.front_end_menu.is_none()
            && snap
                .effective_fov_deg
                .is_some_and(|fov| fov.is_finite() && fov > 0.0);
        let ads_active = gameplay_fov_active
            || (snap.combat_viewmodel_pose.ads_blend.is_finite()
                && snap.combat_viewmodel_pose.ads_blend > 0.05)
            || snap.hide_hip_crosshair
            || snap.scope_overlay.is_some();
        if ads_active {
            let detail = if let Some(fov) = snap.effective_fov_deg {
                format!(
                    "ADS engaged (effective FOV {} deg, blend {})",
                    fmt_f(f64::from(fov), 1),
                    fmt_f(f64::from(snap.combat_viewmodel_pose.ads_blend), 2)
                )
            } else {
                format!(
                    "ADS engaged (viewmodel blend {})",
                    fmt_f(f64::from(snap.combat_viewmodel_pose.ads_blend), 2)
                )
            };
            self.mark_passed(PlaySliceLink::L3AimAndAds, detail);
        }

        // L4 Fight and Kill.
        let fired = snap.shot.is_some()
            || !snap.shot_vfx.is_empty()
            || snap.arms_action == Some(ArmsAction::Fire)
            || !snap.floating_damage.is_empty()
            || snap.hitmarker.is_some();
        if fired {
            self.saw_weapon_fire = true;
        }
        let killed = snap.extra_audio_cues.contains(&PlayAudioCue::EnemyDeath)
            || snap.hitmarker.as_ref().is_some_and(|h| h.is_kill)
            || !snap.xp_popups.is_empty()
            || snap.pawn_snapshots.as_ref().is_some_and(|pawns| {
                pawns
                    .iter()
                    .any(|p| p.role == PawnRole::Enemy && p.pose_state.is_dead())
            });
        if killed {
            self.saw_enemy_kill = true;
        }
        self.update_l4_fight_and_kill();

        // L5 Phaselock Cast.
        let phaselock_seen = snap.phaselock_orb.is_some()
            || snap.arms_action == Some(ArmsAction::PhaselockCast)
            || snap.extra_audio_cues.contains(&PlayAudioCue::PhaselockCast)
            || snap.hud.as_ref().and_then(|h| h.phaselock.as_ref()).is_some_and(|p| {
                p.lifted || p.on_cooldown || p.active_target.is_some()
            })
            || snap.loadout_hud.as_ref().is_some_and(|lh| {
                lh.phaselock.lifted
                    || lh.phaselock.on_cooldown
                    || lh.phaselock.active_target.is_some()
            });
        if phaselock_seen {
            self.mark_passed(
                PlaySliceLink::L5PhaselockCast,
                "Maya Phaselock cast observed (orb/arms/HUD state active)".to_string(),
            );
        }

        // L6 Loot Container & Pickup.
        if snap.world_audio_cues.contains(&WorldAudioCue::ChestOpen)
            || snap.extra_audio_cues.contains(&PlayAudioCue::ChestOpen)
            || !snap.loot_transform_updates.is_empty()
        {
            self.saw_container_open = true;
        }
        if !snap.loot_beams.is_empty() {
            self.saw_loot_spawned = true;
        }
        if snap.world_audio_cues.iter().any(|c| {
            matches!(
                c,
                WorldAudioCue::PickupCash
                    | WorldAudioCue::PickupAmmo
                    | WorldAudioCue::PickupHealth
                    | WorldAudioCue::PickupWeapon
            )
        }) || snap.extra_audio_cues.iter().any(|c| {
            matches!(
                c,
                PlayAudioCue::PickupCash
                    | PlayAudioCue::PickupAmmo
                    | PlayAudioCue::PickupHealth
                    | PlayAudioCue::PickupWeapon
            )
        }) {
            self.saw_loot_pickup = true;
        }
        self.update_l6_loot();

        // L7 Equip Weapon (inventory equip/swap or loadout slot switch).
        if self.initial_loadout_revision.is_none() {
            self.initial_loadout_revision = Some(snap.loadout_revision);
        }
        if self.initial_weapon_slot.is_none() {
            self.initial_weapon_slot = snap.active_weapon_slot;
        }
        let equipped_in_inv = snap.world_audio_cues.contains(&WorldAudioCue::InventoryEquip)
            || snap.extra_audio_cues.contains(&PlayAudioCue::InventoryEquip)
            || snap.loadout_slots_sync.is_some()
            || self
                .initial_loadout_revision
                .is_some_and(|init| snap.loadout_revision > init);
        let switched_slot = self
            .initial_weapon_slot
            .zip(snap.active_weapon_slot)
            .is_some_and(|(init, now)| now != init);
        if equipped_in_inv {
            self.set_detail_passed(
                PlaySliceLink::L7EquipWeapon,
                format!(
                    "weapon equipped/swapped (loadout revision {})",
                    snap.loadout_revision
                ),
            );
        } else if switched_slot {
            self.mark_passed(
                PlaySliceLink::L7EquipWeapon,
                format!(
                    "active weapon slot switched to slot {}",
                    snap.active_weapon_slot.unwrap_or(0) + 1
                ),
            );
        }

        // L8 Vendor Interaction.
        let vendor_transacted = snap
            .world_audio_cues
            .iter()
            .any(|c| matches!(c, WorldAudioCue::VendorBuy | WorldAudioCue::VendorSell))
            || snap
                .extra_audio_cues
                .iter()
                .any(|c| matches!(c, PlayAudioCue::VendorBuy | PlayAudioCue::VendorSell));
        let vendor_opened = snap.vendor_ui.is_some()
            || snap.world_audio_cues.contains(&WorldAudioCue::VendorOpen)
            || snap.extra_audio_cues.contains(&PlayAudioCue::VendorOpen);
        if vendor_transacted {
            self.set_detail_passed(
                PlaySliceLink::L8VendorInteraction,
                "vending machine opened and transaction completed".to_string(),
            );
        } else if vendor_opened {
            self.mark_passed(
                PlaySliceLink::L8VendorInteraction,
                "vending machine shop overlay opened".to_string(),
            );
        }

        // L9 Mission Accept & L10 Mission Complete.
        if snap.extra_audio_cues.contains(&PlayAudioCue::MissionAccept)
            || snap.mission_tracker.is_some()
            || snap
                .mission_log_view
                .as_ref()
                .is_some_and(|ml| ml.tracked_missions.iter().any(|e| !e.completed))
        {
            self.mark_passed(
                PlaySliceLink::L9MissionAccept,
                "Sanctuary Fire Mission accepted and tracked".to_string(),
            );
        }
        if snap.extra_audio_cues.contains(&PlayAudioCue::MissionComplete)
            || snap
                .mission_log_view
                .as_ref()
                .is_some_and(|ml| ml.tracked_missions.iter().any(|e| e.completed))
            || snap
                .status_toast
                .as_deref()
                .is_some_and(|t| t.starts_with("Mission Complete:"))
        {
            self.mark_passed(
                PlaySliceLink::L10MissionComplete,
                "Sanctuary Fire Mission turned in and completed".to_string(),
            );
        }

        // L11 Enter FFYL, L12 Second Wind / Bleed-Out, L13 New-U Respawn.
        let phase = snap.down_phase;
        if phase == DownPhase::Downed
            || snap.ffyl_remaining_ratio.is_some()
            || snap
                .hud
                .as_ref()
                .is_some_and(|h| h.down_phase == DownPhase::Downed)
            || snap.extra_audio_cues.contains(&PlayAudioCue::FfylEnter)
        {
            self.mark_passed(
                PlaySliceLink::L11EnterFfyl,
                "entered Fight For Your Life (DownPhase::Downed)".to_string(),
            );
        }

        if snap.second_wind_active
            || snap.extra_audio_cues.contains(&PlayAudioCue::SecondWind)
            || (self.last_down_phase == DownPhase::Downed && phase == DownPhase::Alive)
        {
            self.saw_second_wind = true;
        }
        if matches!(phase, DownPhase::BleedingOut | DownPhase::Respawning) {
            self.saw_bleed_out = true;
        }
        self.update_l12_second_wind_or_bleed_out();

        if phase == DownPhase::Respawning
            || snap.extra_audio_cues.contains(&PlayAudioCue::RespawnWarp)
        {
            self.saw_respawn_sequence = true;
        }
        if self.saw_respawn_sequence && phase == DownPhase::Alive {
            self.mark_passed(
                PlaySliceLink::L13NewURespawn,
                "New-U reconstruction sequence completed back to DownPhase::Alive".to_string(),
            );
        }

        self.last_down_phase = phase;
    }

    /// Observes live [`PlayWorld`] subsystem state directly (mover, ADS, range combat, Phaselock,
    /// loot containers/world, loadout, vendors, mission stage, down/respawn runtime, Fast Travel
    /// stations/menu, and in-memory OWSV v1 save round-trip readiness).
    pub fn observe_play_world(&mut self, sim: &PlayWorld) {
        // L1 & L2 via live Mover coordinates (skipped during fly camera; fall-through revokes L2).
        if !self.last_snapshot_fly {
            let loc = sim.mover().location;
            if !all_finite_v3(loc) || loc[2] <= PLAY_SLICE_FALL_FLOOR_Z_UU {
                self.record_fall_through();
            } else if let Some(start) = self.initial_mover_loc {
                let dx = loc[0] - start[0];
                let dy = loc[1] - start[1];
                let sq = dx * dx + dy * dy;
                if sq.is_finite() && !self.saw_fall_through {
                    let dist = sqrt_f64(sq);
                    if dist >= PLAY_SLICE_WALK_MIN_DISPLACEMENT_UU {
                        self.mark_passed(
                            PlaySliceLink::L2WalkAndCollide,
                            format!(
                                "mover walked {} uu (Z={})",
                                fmt_f(dist, 1),
                                fmt_f(loc[2], 1)
                            ),
                        );
                    }
                }
            } else {
                self.initial_mover_loc = Some(loc);
                self.mark_passed(
                    PlaySliceLink::L1SpawnMaya,
                    format!(
                        "spawned Maya mover at [{}, {}, {}]",
                        fmt_f(loc[0], 1),
                        fmt_f(loc[1], 1),
                        fmt_f(loc[2], 1)
                    ),
                );
            }
        }

        // L3 ADS state.
        if sim.ads_held() || sim.ads_state().blend > 0.05 {
            self.mark_passed(
                PlaySliceLink::L3AimAndAds,
                format!(
                    "ADS active (blend {}, effective FOV {} deg)",
                    fmt_f(f64::from(sim.ads_state().blend), 2),
                    fmt_f(f64::from(sim.effective_fov_deg()), 1)
                ),
            );
        }

        // L4 Range combatant defeat + live firing-range hit/respawn telemetry.
        self.observe_range_state(sim.sanctuary_range());
        if sim.sanctuary_range().combatants().iter().any(|c| !c.alive) {
            self.saw_enemy_kill = true;
            self.update_l4_fight_and_kill();
        }

        // L5 Phaselock live state.
        if sim.phaselock_play().is_active() || sim.phaselock_play().is_on_cooldown() {
            self.mark_passed(
                PlaySliceLink::L5PhaselockCast,
                format!("Phaselock runtime active ({})", sim.phaselock_play().hud_label()),
            );
        }

        // L6 Loot containers and spawned world drops.
        if sim.loot_containers().containers().iter().any(|c| !c.is_closed()) {
            self.saw_container_open = true;
        }
        if !sim.loot().pickups().is_empty() {
            self.saw_loot_spawned = true;
        }
        self.update_l6_loot();

        // L7 Loadout mutation / active slot switch.
        let rev = sim.loadout_revision();
        if self.initial_loadout_revision.is_none() {
            self.initial_loadout_revision = Some(rev);
        }
        if let Some(lo) = sim.loadout() {
            let slot = lo.active_index();
            if self.initial_weapon_slot.is_none() {
                self.initial_weapon_slot = Some(slot);
            }
            if self.initial_loadout_revision.is_some_and(|init| rev > init) {
                self.set_detail_passed(
                    PlaySliceLink::L7EquipWeapon,
                    format!("loadout mutated to revision {rev} (slot {})", slot + 1),
                );
            } else if self.initial_weapon_slot.is_some_and(|init| slot != init) {
                self.mark_passed(
                    PlaySliceLink::L7EquipWeapon,
                    format!("switched active loadout slot to {}", slot + 1),
                );
            }
        }

        // L8 Vendor open state.
        if sim.vendors().is_open() {
            self.mark_passed(
                PlaySliceLink::L8VendorInteraction,
                "interactive vending machine open in PlayWorld".to_string(),
            );
        }

        // L9 & L10 Sanctuary Fire Mission lifecycle stages.
        if let Some(mission) = sim.sanctuary_mission() {
            let stage = mission.stage();
            if stage != SanctuaryFireMissionStage::NotStarted {
                self.mark_passed(
                    PlaySliceLink::L9MissionAccept,
                    format!("Sanctuary Fire Mission stage {:?}", stage),
                );
            }
            if stage == SanctuaryFireMissionStage::Complete {
                self.mark_passed(
                    PlaySliceLink::L10MissionComplete,
                    "Sanctuary Fire Mission reached SanctuaryFireMissionStage::Complete".to_string(),
                );
            }
        }

        // L11, L12, L13 HostPlayDownRuntime phases & New-U respawn completion.
        let down_phase = sim.host_down().phase();
        if down_phase == DownPhase::Downed {
            self.mark_passed(
                PlaySliceLink::L11EnterFfyl,
                "HostPlayDownRuntime entered DownPhase::Downed".to_string(),
            );
        }
        if sim.host_down().second_wind_flash_sec() > 0.0 {
            self.saw_second_wind = true;
            self.update_l12_second_wind_or_bleed_out();
        }
        if matches!(down_phase, DownPhase::BleedingOut | DownPhase::Respawning) {
            self.saw_bleed_out = true;
            self.update_l12_second_wind_or_bleed_out();
        }
        if matches!(
            sim.host_down().respawn_stage(),
            RespawnStage::Tunnel | RespawnStage::ReMaterializing { .. }
        ) || sim.rerez_visual().is_some()
        {
            self.saw_respawn_sequence = true;
        }
        if (self.saw_respawn_sequence && down_phase == DownPhase::Alive)
            || sim.last_respawn_cost_notice().is_some()
        {
            let detail = match sim.last_respawn_cost_notice() {
                Some(notice) => format!(
                    "New-U respawn completed (fee ${}, remaining ${})",
                    notice.fee, notice.remaining_cash
                ),
                None => "New-U respawn completed back to DownPhase::Alive".to_string(),
            };
            self.set_detail_passed(PlaySliceLink::L13NewURespawn, detail);
        }

        // L14 Save (OWSV v1 encode/decode round-trip) & interactive Fast Travel menu readiness.
        // Require the Fast Travel menu to actually open before validating the host save round-trip
        // so an idle world with a static station cannot rubber-stamp L14 on tick 1.
        if !sim.fast_travel_stations().stations().is_empty() {
            self.saw_fast_travel_station = true;
        }
        if sim.fast_travel_menu().open {
            self.saw_fast_travel_menu_open = true;
        }
        if !self.saw_valid_save_roundtrip && self.saw_fast_travel_menu_open {
            let save = sim.export_host_save(0, "Sanctuary");
            self.observe_save_and_fast_travel_ready(&save, true);
        } else if self.saw_valid_save_roundtrip {
            self.update_l14_save_and_fast_travel(None);
        }
    }

    /// Convenience helper observing both a frame's [`Snapshot`] and live [`PlayWorld`] state.
    pub fn observe_step(&mut self, sim: &PlayWorld, snap: &Snapshot) {
        self.observe_snapshot(snap);
        self.observe_play_world(sim);
    }

    /// Validates an OWSV v1 [`PlayerSaveGame`] encode/decode round-trip paired with Fast Travel
    /// readiness to evaluate [`PlaySliceLink::L14SaveAndFastTravelReady`].
    pub fn observe_save_and_fast_travel_ready(
        &mut self,
        save: &PlayerSaveGame,
        fast_travel_ready: bool,
    ) {
        if fast_travel_ready {
            self.saw_fast_travel_station = true;
        }
        if save.schema_version != HOST_SESSION_VERSION
            || save.character.character_name.is_empty()
            || save.world.last_map_name.is_empty()
        {
            return;
        }
        let Ok(encoded) = save.encode_host_session() else {
            return;
        };
        let Ok(decoded) = PlayerSaveGame::decode_host_session(&encoded) else {
            return;
        };
        if decoded == *save {
            self.saw_valid_save_roundtrip = true;
            let save_summary = format!(
                "OWSV v{} save round-trip ok ({} bytes, map={}, weapons={}, missions={})",
                save.schema_version,
                encoded.len(),
                save.world.last_map_name,
                save.weapons.len(),
                save.missions.len()
            );
            self.update_l14_save_and_fast_travel(Some(&save_summary));
        }
    }

    /// Feeds live Sanctuary firing-range hit and respawn telemetry into the slice observer
    /// (`UNVERIFIED` host telemetry).
    pub fn observe_range_state(&mut self, range: &SanctuaryRangeCombatState) {
        self.range_hits_recorded = self
            .range_hits_recorded
            .max(range.total_hits_registered());
        self.range_respawns_recorded = self
            .range_respawns_recorded
            .max(range.total_respawns());
    }

    /// Feeds live multi-elemental Rock, Paper, Genocide trial progress into the slice observer,
    /// mirroring elemental trial completion counts and crediting L9 / L10 milestones cleanly
    /// (`UNVERIFIED` host telemetry).
    pub fn observe_elemental_trials(&mut self, rpg: &RockPaperGenocideState) {
        let completed = rpg.completed_trial_count();
        self.elemental_trials_completed = self.elemental_trials_completed.max(completed);
        let any_started = RockPaperGenocideElement::ALL
            .iter()
            .any(|&e| rpg.record(e).stage != SanctuaryFireMissionStage::NotStarted);
        if any_started {
            self.mark_passed(
                PlaySliceLink::L9MissionAccept,
                format!(
                    "Rock, Paper, Genocide elemental trial active ({:?})",
                    rpg.active_element()
                ),
            );
        }
        if completed > 0 {
            self.set_detail_passed(
                PlaySliceLink::L10MissionComplete,
                format!(
                    "Rock, Paper, Genocide elemental trials completed ({completed}/4, +{} XP, +${})",
                    rpg.total_xp_awarded(),
                    rpg.total_credits_awarded()
                ),
            );
        }
    }

    /// Drains newly unlocked [`PlaySliceMilestoneEvent`]s since the last drain so `ow-host --play`
    /// can emit exact one-shot milestone telemetry without duplicate logs (`UNVERIFIED`).
    pub fn drain_milestone_events(&mut self) -> Vec<PlaySliceMilestoneEvent> {
        std::mem::take(&mut self.pending_milestone_events)
    }

    /// Produces a non-consuming live [`PlaySliceTelemetrySnapshot`] of all 14 vertical-slice links,
    /// chronological milestone steps, elemental trial completion, and firing-range hit/respawn
    /// counters (`UNVERIFIED` host diagnostic).
    pub fn telemetry_snapshot(&self) -> PlaySliceTelemetrySnapshot {
        let total_count = PlaySliceLink::ALL.len();
        let passed_count = self.outcomes.iter().filter(|o| o.is_some()).count();
        let completion_ratio = if total_count > 0 {
            (passed_count as f32 / total_count as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let next_pending_link = PlaySliceLink::ALL
            .iter()
            .copied()
            .find(|&link| self.outcomes[link.index()].is_none());
        let last_completed_link = self.completed_order.last().copied();
        PlaySliceTelemetrySnapshot {
            observed_steps: self.observed_steps,
            passed_count,
            total_count,
            completion_ratio,
            all_passed: total_count > 0 && passed_count == total_count,
            next_pending_link,
            last_completed_link,
            completed_links_in_order: self.completed_order.clone(),
            milestone_steps: self.milestone_steps,
            elemental_trials_completed: self.elemental_trials_completed,
            elemental_trials_total: RockPaperGenocideElement::ALL.len() as u8,
            range_hits_recorded: self.range_hits_recorded,
            range_respawns_recorded: self.range_respawns_recorded,
            saw_fall_through: self.saw_fall_through,
        }
    }

    /// Finalizes the 14-link evaluation into a deterministic [`PlaySliceGateReport`].
    pub fn finish(&self) -> PlaySliceGateReport {
        let links = PlaySliceLink::ALL
            .iter()
            .map(|&link| match &self.outcomes[link.index()] {
                Some(detail) => PlaySliceLinkOutcome::new(link, true, detail.clone()),
                None => PlaySliceLinkOutcome::new(link, false, "not observed"),
            })
            .collect();
        PlaySliceGateReport { links }
    }
}

// ------------------------------------------------------------------------------------------------ Part 6: Generic Data-Driven Campaign Multi-Mission Runner (lane PHASE-B3-MULTI-MISSION)

/// Object path of Episode 01 opening mission in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP1_MY_FIRST_GUN_PATH: &str = "GD_Episode01.M_Ep1_Champion";

/// Object path of Episode 02 mission 1 in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP2_BLINDSIDED_PATH: &str = "GD_Episode02.M_Ep2_Henchman";

/// Object path of Episode 02 mission 2 in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP2_CLEANING_UP_THE_BERG_PATH: &str = "GD_Episode02.M_Ep2a_MoreGuns";

/// Object path of Episode 02 mission 3 in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP2_BEST_MINION_EVER_PATH: &str = "GD_Episode02.M_Ep2c_Henchman";

/// Maximum retained subtitle/dialog toasts buffered in [`CampaignMissionRunner`] (`UNVERIFIED` host guard).
const MAX_CAMPAIGN_DIALOG_TOASTS: usize = 64;

/// Generic objective predicate for a [`CampaignObjective`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CampaignObjectiveKind {
    Kill { target_tag: String, required: u32 },
    Collect { item_tag: String, required: u32 },
    Interact { target_tag: String, required: u32 },
    TravelToMap { map_name: String },
    TalkToNpc { npc_name: String },
}

impl CampaignObjectiveKind {
    /// Required completion count for this objective kind (always `>= 1`).
    pub const fn required_count(&self) -> u32 {
        match self {
            Self::Kill { required, .. }
            | Self::Collect { required, .. }
            | Self::Interact { required, .. } => {
                if *required == 0 {
                    1
                } else {
                    *required
                }
            }
            Self::TravelToMap { .. } | Self::TalkToNpc { .. } => 1,
        }
    }
}

/// One objective inside a [`CampaignMissionDef`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignObjective {
    pub id: String,
    pub label: String,
    pub kind: CampaignObjectiveKind,
    pub progress: u32,
    pub waypoint_uu: Option<[f64; 3]>,
    pub map_name: String,
}

impl CampaignObjective {
    /// Required progress target for this objective (always `>= 1`).
    pub const fn required(&self) -> u32 {
        self.kind.required_count()
    }

    /// True once `progress` has reached or exceeded [`Self::required`].
    pub const fn is_complete(&self) -> bool {
        self.progress >= self.required()
    }

    /// Formats a HUD tracker line with bracketed progress (e.g. `"Clear outpost raiders [2/4]"`).
    pub fn tracker_line(&self) -> String {
        let req = self.required();
        let cur = self.progress.min(req);
        format!("{} [{cur}/{req}]", self.label)
    }
}

/// Lifecycle state of a mission in [`CampaignMissionRunner`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CampaignMissionStatus {
    #[default]
    Locked,
    Available,
    Active,
    ReadyToTurnIn,
    Completed,
}

/// Overhead NPC mission marker glyph kind (`!` available vs `?` ready to turn in; `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NpcMarkerKind {
    AvailableExclamation,
    TurnInQuestion,
}

impl NpcMarkerKind {
    /// Short overhead marker symbol (`"!"` or `"?"`).
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::AvailableExclamation => "!",
            Self::TurnInQuestion => "?",
        }
    }

    /// Tactical map landmark kind label (`"eligible"` or `"turnin"`).
    pub const fn landmark_kind(self) -> &'static str {
        match self {
            Self::AvailableExclamation => "eligible",
            Self::TurnInQuestion => "turnin",
        }
    }
}

/// World-space NPC mission marker (`!` or `?`) projected above a mission giver/turn-in NPC
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct NpcWorldMarker {
    pub mission_id: String,
    pub npc_name: String,
    pub location_uu: [f64; 3],
    pub map_name: String,
    pub kind: NpcMarkerKind,
}

/// Payout record returned by [`CampaignMissionRunner::turn_in_mission`] when a mission transitions
/// `ReadyToTurnIn -> Completed` (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionRewardPayout {
    pub mission_id: String,
    pub mission_title: String,
    pub xp: u32,
    pub money: u32,
    pub eridium: u32,
    pub reward_weapon_query: Option<String>,
    pub unlocked_missions: Vec<String>,
}

/// Data-driven mission definition executed by [`CampaignMissionRunner`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Neutral own-words fallback labels, coordinates,
/// toasts, and reward stand-ins are **UNVERIFIED** in the running game; real `MissionDefinition`
/// titles, summaries, levels, XP, and credits are hydrated at runtime from the player's installed
/// Borderlands 2 packages via [`CampaignMissionRunner::hydrate_from_cooked`] (`AGENTS.md` rules 1 & 7).
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignMissionDef {
    pub id: String,
    /// Optional Borderlands 2 `MissionDefinition` object path hydrated at runtime from installed
    /// packages (e.g. `"GD_Episode01.M_Ep1_Champion"`).
    pub package_object_path: Option<String>,
    /// Optional extra package stems probed alongside `Startup.upk` / `Sanctuary_P.upk` during
    /// [`CampaignMissionRunner::hydrate_from_cooked`].
    pub source_packages: Vec<String>,
    pub title: String,
    pub summary: String,
    pub turn_in_summary: String,
    pub level: u32,
    pub is_plot: bool,
    pub status: CampaignMissionStatus,
    pub prerequisite_ids: Vec<String>,
    pub next_mission_ids: Vec<String>,
    pub giver_npc: String,
    pub giver_map: String,
    pub giver_location_uu: [f64; 3],
    pub turn_in_npc: String,
    pub turn_in_map: String,
    pub turn_in_location_uu: [f64; 3],
    /// Own-words subtitle/dialog toast emitted on mission accept (`UNVERIFIED` host stand-in).
    pub accept_dialog_toast: String,
    /// Own-words subtitle/dialog toast emitted when all objectives finish (`UNVERIFIED` host stand-in).
    pub ready_dialog_toast: String,
    /// Own-words subtitle/dialog toast emitted on turn-in (`UNVERIFIED` host stand-in).
    pub turn_in_dialog_toast: String,
    pub objectives: Vec<CampaignObjective>,
    pub reward_xp: u32,
    pub reward_money: u32,
    pub reward_eridium: u32,
    pub reward_weapon_query: Option<String>,
    /// True once hydrated from an installed `MissionDefinition` export via
    /// [`CampaignMissionRunner::hydrate_from_cooked`] or [`Self::apply_extracted_definition`].
    pub hydrated_from_game_data: bool,
}

impl CampaignMissionDef {
    /// Returns the first incomplete objective while this mission is [`CampaignMissionStatus::Active`].
    pub fn active_objective(&self) -> Option<&CampaignObjective> {
        if self.status != CampaignMissionStatus::Active {
            return None;
        }
        self.objectives.iter().find(|obj| !obj.is_complete())
    }

    /// True when every objective in this mission has reached its required count.
    pub fn all_objectives_complete(&self) -> bool {
        self.objectives.iter().all(CampaignObjective::is_complete)
    }

    /// Hydrates localized title, summaries, level, XP, credits, and matching objective labels from
    /// an [`ExtractedMissionDef`] read at runtime from installed Borderlands 2 packages, while
    /// preserving data-driven objective kinds, tags, map scopes, waypoints, and chain wiring.
    pub fn apply_extracted_definition(&mut self, extracted: &ExtractedMissionDef) {
        if !extracted.name.trim().is_empty() {
            self.title = extracted.name.clone();
        }
        if !extracted.summary.trim().is_empty() {
            self.summary = extracted.summary.clone();
        } else if !extracted.description.trim().is_empty() {
            self.summary = extracted.description.clone();
        }
        if let Some(turn_in) = extracted
            .turn_in_description
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            self.turn_in_summary = turn_in.to_string();
        }
        if extracted.level > 0 {
            self.level = extracted.level;
        }
        if extracted.xp > 0 {
            self.reward_xp = extracted.xp;
        }
        if extracted.credits > 0 {
            self.reward_money = extracted.credits;
        }
        for (dst, src) in self.objectives.iter_mut().zip(extracted.objectives.iter()) {
            let label = if !src.progress_message.trim().is_empty() {
                src.progress_message.trim()
            } else {
                src.name.trim()
            };
            if !label.is_empty() {
                dst.label = label.to_string();
            }
        }
        self.hydrated_from_game_data = true;
    }

    fn sanitized(mut self) -> Self {
        self.giver_location_uu = sanitize_v3(self.giver_location_uu, DEFAULT_GIVER_LOCATION);
        self.turn_in_location_uu = sanitize_v3(self.turn_in_location_uu, self.giver_location_uu);
        self.level = self.level.max(1);
        for obj in &mut self.objectives {
            if let Some(wp) = obj.waypoint_uu
                && !all_finite_v3(wp)
            {
                obj.waypoint_uu = None;
            }
            obj.progress = obj.progress.min(obj.required());
        }
        self
    }
}

fn canonical_campaign_map_name(map_name: &str) -> String {
    let mut base = normalize_map_name(map_name);
    if let Some(stripped) = base.strip_suffix(".umap") {
        base = stripped.to_string();
    }
    match base.as_str() {
        "glacialintro_p" | "glacialintro" | "glacial" | "glacialigloo" | "windshearwaste" => {
            "glacial_p".to_string()
        }
        "southernshelf" | "southernshelftown" => "southernshelf_p".to_string(),
        "sanctuary" => "sanctuary_p".to_string(),
        "threehornsdivide_p" | "threehornsdivide" | "threehorns" | "ice" => "ice_p".to_string(),
        _ => base,
    }
}

fn campaign_map_matches(expected_map: &str, actual_map: &str) -> bool {
    let expected = canonical_campaign_map_name(expected_map);
    if expected.is_empty() {
        return true;
    }
    let actual = canonical_campaign_map_name(actual_map);
    !actual.is_empty() && expected == actual
}

fn campaign_tag_matches(expected_tag: &str, actual_tag: &str) -> bool {
    let expected = expected_tag.trim();
    let actual = actual_tag.trim();
    !expected.is_empty() && !actual.is_empty() && expected.eq_ignore_ascii_case(actual)
}

fn extracted_needs_int_expansion(def: &ExtractedMissionDef) -> bool {
    let has_token = |s: &str| s.contains("<Strings:") || s.contains("<StringAliasMap:");
    has_token(&def.name)
        || has_token(&def.summary)
        || has_token(&def.description)
        || def.turn_in_description.as_deref().is_some_and(has_token)
        || def
            .objectives
            .iter()
            .any(|o| has_token(&o.progress_message))
}

/// Builds the default opening campaign chain (`my_first_gun` -> `blindsided` ->
/// `cleaning_up_the_berg` -> `best_minion_ever`) alongside Sanctuary's Fire Mission
/// (`rock_paper_genocide_fire`) using neutral own-words `UNVERIFIED` host stand-ins ready for
/// runtime hydration via [`CampaignMissionRunner::hydrate_from_cooked`].
fn default_campaign_missions() -> Vec<CampaignMissionDef> {
    vec![
        CampaignMissionDef {
            id: "my_first_gun".to_string(),
            package_object_path: Some(CAMPAIGN_EP1_MY_FIRST_GUN_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "Glacial_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Opening Sidearm".to_string(),
            summary: "Recover a starter weapon from the glacier camp and clear the hostile beast."
                .to_string(),
            turn_in_summary: "Report back to Claptrap at the glacier camp.".to_string(),
            level: 1,
            is_plot: true,
            status: CampaignMissionStatus::Available,
            prerequisite_ids: Vec::new(),
            next_mission_ids: vec!["blindsided".to_string()],
            giver_npc: "Claptrap".to_string(),
            giver_map: "Glacial_P".to_string(),
            giver_location_uu: [0.0, 0.0, 120.0],
            turn_in_npc: "Claptrap".to_string(),
            turn_in_map: "Glacial_P".to_string(),
            turn_in_location_uu: [420.0, 180.0, 120.0],
            accept_dialog_toast: "Claptrap: Follow me to the supply locker for your first sidearm."
                .to_string(),
            ready_dialog_toast: "Claptrap: Threat cleared! Return to me to wrap up.".to_string(),
            turn_in_dialog_toast: "Claptrap: Well done! Next stop is the coastal settlement."
                .to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "open_weapon_cabinet".to_string(),
                    label: "Open supply cabinet".to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "claptrap_cabinet".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([360.0, 120.0, 120.0]),
                    map_name: "Glacial_P".to_string(),
                },
                CampaignObjective {
                    id: "collect_starter_pistol".to_string(),
                    label: "Take starter sidearm".to_string(),
                    kind: CampaignObjectiveKind::Collect {
                        item_tag: "starter_pistol".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([380.0, 120.0, 120.0]),
                    map_name: "Glacial_P".to_string(),
                },
                CampaignObjective {
                    id: "defeat_knuckle_dragger".to_string(),
                    label: "Defeat glacier beast leader".to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "knuckle_dragger".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([1450.0, -240.0, 140.0]),
                    map_name: "Glacial_P".to_string(),
                },
            ],
            reward_xp: 150,
            reward_money: 45,
            reward_eridium: 0,
            reward_weapon_query: Some("Pistol".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "blindsided".to_string(),
            package_object_path: Some(CAMPAIGN_EP2_BLINDSIDED_PATH.to_string()),
            source_packages: vec![
                "Startup".to_string(),
                "Glacial_P".to_string(),
                "SouthernShelf_P".to_string(),
            ],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Glacier Passage".to_string(),
            summary: "Cross from the glacier wastes to the coastal outpost and contact the guide."
                .to_string(),
            turn_in_summary: "Speak with Sir Hammerlock to complete the briefing.".to_string(),
            level: 2,
            is_plot: true,
            status: CampaignMissionStatus::Locked,
            prerequisite_ids: vec!["my_first_gun".to_string()],
            next_mission_ids: vec!["cleaning_up_the_berg".to_string()],
            giver_npc: "Claptrap".to_string(),
            giver_map: "Glacial_P".to_string(),
            giver_location_uu: [420.0, 180.0, 120.0],
            turn_in_npc: "Sir Hammerlock".to_string(),
            turn_in_map: "SouthernShelf_P".to_string(),
            turn_in_location_uu: [640.0, -320.0, 150.0],
            accept_dialog_toast: "Claptrap: Head through the gate to reach the coastal outpost."
                .to_string(),
            ready_dialog_toast:
                "Sir Hammerlock: Splendid, you made it. Turn in when you are ready.".to_string(),
            turn_in_dialog_toast:
                "Sir Hammerlock: Good timing; raiders have taken over the settlement.".to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "travel_southern_shelf".to_string(),
                    label: "Travel to coastal outpost".to_string(),
                    kind: CampaignObjectiveKind::TravelToMap {
                        map_name: "SouthernShelf_P".to_string(),
                    },
                    progress: 0,
                    waypoint_uu: Some([2200.0, 0.0, 140.0]),
                    map_name: "Glacial_P".to_string(),
                },
                CampaignObjective {
                    id: "talk_hammerlock".to_string(),
                    label: "Speak with Sir Hammerlock".to_string(),
                    kind: CampaignObjectiveKind::TalkToNpc {
                        npc_name: "Sir Hammerlock".to_string(),
                    },
                    progress: 0,
                    waypoint_uu: Some([640.0, -320.0, 150.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
            ],
            reward_xp: 220,
            reward_money: 65,
            reward_eridium: 0,
            reward_weapon_query: Some("Repeater".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "cleaning_up_the_berg".to_string(),
            package_object_path: Some(CAMPAIGN_EP2_CLEANING_UP_THE_BERG_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "SouthernShelf_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Outpost Cleanup".to_string(),
            summary: "Clear the hostile raiders from the town perimeter and restore station power."
                .to_string(),
            turn_in_summary: "Report back to Sir Hammerlock in the coastal outpost.".to_string(),
            level: 3,
            is_plot: true,
            status: CampaignMissionStatus::Locked,
            prerequisite_ids: vec!["blindsided".to_string()],
            next_mission_ids: vec!["best_minion_ever".to_string()],
            giver_npc: "Sir Hammerlock".to_string(),
            giver_map: "SouthernShelf_P".to_string(),
            giver_location_uu: [640.0, -320.0, 150.0],
            turn_in_npc: "Sir Hammerlock".to_string(),
            turn_in_map: "SouthernShelf_P".to_string(),
            turn_in_location_uu: [640.0, -320.0, 150.0],
            accept_dialog_toast:
                "Sir Hammerlock: Drive the raiders out and restore the town power switch."
                    .to_string(),
            ready_dialog_toast:
                "Sir Hammerlock: Power is back online! Return to me for your reward.".to_string(),
            turn_in_dialog_toast:
                "Sir Hammerlock: The outpost is secure. Claptrap has your next route ready."
                    .to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "clear_raiders".to_string(),
                    label: "Clear outpost raiders".to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "bandit".to_string(),
                        required: 4,
                    },
                    progress: 0,
                    waypoint_uu: Some([1650.0, 420.0, 180.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
                CampaignObjective {
                    id: "restore_power".to_string(),
                    label: "Restore settlement power".to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "town_power_switch".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([1920.0, 510.0, 180.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
            ],
            reward_xp: 360,
            reward_money: 110,
            reward_eridium: 1,
            reward_weapon_query: Some("Shotgun".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "best_minion_ever".to_string(),
            package_object_path: Some(CAMPAIGN_EP2_BEST_MINION_EVER_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "SouthernShelf_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Shipyard Assault".to_string(),
            summary: "Breach the coastal fortress gate and defeat the shipyard warlord."
                .to_string(),
            turn_in_summary: "Meet Claptrap at the shipyard dock to claim your reward.".to_string(),
            level: 4,
            is_plot: true,
            status: CampaignMissionStatus::Locked,
            prerequisite_ids: vec!["cleaning_up_the_berg".to_string()],
            next_mission_ids: Vec::new(),
            giver_npc: "Claptrap".to_string(),
            giver_map: "SouthernShelf_P".to_string(),
            giver_location_uu: [720.0, -280.0, 150.0],
            turn_in_npc: "Claptrap".to_string(),
            turn_in_map: "SouthernShelf_P".to_string(),
            turn_in_location_uu: [4800.0, 1200.0, 320.0],
            accept_dialog_toast:
                "Claptrap: Breach the fortress barrier and reclaim our vessel from the warlord."
                    .to_string(),
            ready_dialog_toast: "Claptrap: The warlord is down! Meet me at the dock.".to_string(),
            turn_in_dialog_toast: "Claptrap: The route toward Sanctuary is open!".to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "breach_shipyard_gate".to_string(),
                    label: "Breach shipyard barrier".to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "shipyard_cannon".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([3100.0, 820.0, 220.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
                CampaignObjective {
                    id: "defeat_captain_flynt".to_string(),
                    label: "Defeat shipyard warlord".to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "captain_flynt".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([4450.0, 1140.0, 320.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
            ],
            reward_xp: 640,
            reward_money: 240,
            reward_eridium: 2,
            reward_weapon_query: Some("SMG".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "rock_paper_genocide_fire".to_string(),
            package_object_path: Some(SANCTUARY_FIRE_MISSION_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "Sanctuary_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: FALLBACK_MISSION_TITLE.to_string(),
            summary: FALLBACK_MISSION_SUMMARY.to_string(),
            turn_in_summary: FALLBACK_TURN_IN_DESCRIPTION.to_string(),
            level: 8,
            is_plot: false,
            status: CampaignMissionStatus::Available,
            prerequisite_ids: Vec::new(),
            next_mission_ids: Vec::new(),
            giver_npc: DEFAULT_GIVER_NAME.to_string(),
            giver_map: "Sanctuary_P".to_string(),
            giver_location_uu: DEFAULT_GIVER_LOCATION,
            turn_in_npc: DEFAULT_GIVER_NAME.to_string(),
            turn_in_map: "Sanctuary_P".to_string(),
            turn_in_location_uu: DEFAULT_GIVER_LOCATION,
            accept_dialog_toast:
                "Marcus: Step into the range and test incendiary rounds on the target.".to_string(),
            ready_dialog_toast: "Marcus: Target neutralized. Come back to collect your payout."
                .to_string(),
            turn_in_dialog_toast: "Marcus: Training complete. Keep that fire power handy."
                .to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "enter_firing_range".to_string(),
                    label: FALLBACK_GO_TO_RANGE_LABEL.to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "sanctuary_firing_range".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some(DEFAULT_RANGE_CENTER),
                    map_name: "Sanctuary_P".to_string(),
                },
                CampaignObjective {
                    id: "defeat_range_target".to_string(),
                    label: FALLBACK_KILL_TARGET_LABEL.to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "range_target".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some(DEFAULT_RANGE_CENTER),
                    map_name: "Sanctuary_P".to_string(),
                },
            ],
            reward_xp: 395,
            reward_money: 0,
            reward_eridium: 0,
            reward_weapon_query: Some("Fire Pistol".to_string()),
            hydrated_from_game_data: false,
        },
    ]
}

/// Reusable, data-driven campaign multi-mission engine driving Borderlands 2's opening campaign
/// chain (`my_first_gun` -> `blindsided` -> `cleaning_up_the_berg` -> `best_minion_ever`)
/// alongside Sanctuary's Fire Mission (`rock_paper_genocide_fire`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). All default coordinates, own-words fallback strings,
/// and objective tags are **UNVERIFIED** host stand-ins (`AGENTS.md` rule 7). Real
/// `MissionDefinition` titles, summaries, levels, XP, and credits are hydrated at runtime from the
/// player's installed `.upk`/`.int` files via [`Self::hydrate_from_cooked`] without embedding any
/// game prose in tracked source (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignMissionRunner {
    missions: Vec<CampaignMissionDef>,
    active_mission_id: Option<String>,
    dialog_toasts: Vec<String>,
    revision: u64,
}

impl Default for CampaignMissionRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CampaignMissionRunner {
    /// Creates a new runner loaded with the default opening campaign chain and Sanctuary Fire
    /// Mission definitions (`UNVERIFIED` host stand-ins until [`Self::hydrate_from_cooked`] runs).
    pub fn new() -> Self {
        Self::from_missions(default_campaign_missions())
    }

    /// Creates a new runner from [`Self::new`] and immediately hydrates available
    /// `MissionDefinition` metadata from the player's installed `CookedPCConsole` directory.
    pub fn from_cooked(cooked: &Path) -> Self {
        let mut runner = Self::new();
        runner.hydrate_from_cooked(cooked);
        runner
    }

    /// Creates a data-driven runner from caller-supplied [`CampaignMissionDef`] definitions.
    pub fn from_missions(missions: Vec<CampaignMissionDef>) -> Self {
        let missions: Vec<CampaignMissionDef> = missions
            .into_iter()
            .map(CampaignMissionDef::sanitized)
            .collect();
        let active_mission_id = Self::pick_initial_tracked_id(&missions);
        Self {
            missions,
            active_mission_id,
            dialog_toasts: Vec::new(),
            revision: 1,
        }
    }

    fn pick_initial_tracked_id(missions: &[CampaignMissionDef]) -> Option<String> {
        missions
            .iter()
            .find(|m| {
                matches!(
                    m.status,
                    CampaignMissionStatus::Active | CampaignMissionStatus::ReadyToTurnIn
                )
            })
            .or_else(|| {
                missions
                    .iter()
                    .find(|m| m.is_plot && m.status == CampaignMissionStatus::Available)
            })
            .or_else(|| {
                missions
                    .iter()
                    .find(|m| m.status == CampaignMissionStatus::Available)
            })
            .map(|m| m.id.clone())
    }

    /// Hydrates localized titles, summaries, levels, XP, credits, and objective labels for every
    /// mission with a `package_object_path` from the player's installed `CookedPCConsole` folder
    /// using [`PackageStore`] and [`ow_assets::mission_log`].
    ///
    /// Gracefully skips absent directories or missing packages, retaining clean own-words
    /// `UNVERIFIED` fallback labels when game data is unavailable. Returns the number of missions
    /// hydrated.
    pub fn hydrate_from_cooked(&mut self, cooked: &Path) -> usize {
        if !cooked.is_dir() {
            return 0;
        }
        let mut store = PackageStore::open(cooked.to_path_buf()).ok();
        let mut hydrated_count = 0usize;

        for mission in &mut self.missions {
            let Some(obj_path) = mission.package_object_path.clone() else {
                continue;
            };
            let mut extracted: Option<ExtractedMissionDef> = None;

            // Fast cached PackageStore path (avoids re-parsing Startup.upk per mission).
            if let Some(ref mut pkg_store) = store {
                let mut candidate_stems: Vec<String> = Vec::new();
                for stem in &mission.source_packages {
                    if !stem.trim().is_empty()
                        && !candidate_stems
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(stem))
                    {
                        candidate_stems.push(stem.clone());
                    }
                }
                for default_stem in ["Startup", "Sanctuary_P"] {
                    if !candidate_stems
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(default_stem))
                    {
                        candidate_stems.push(default_stem.to_string());
                    }
                }
                for map_stem in [&mission.giver_map, &mission.turn_in_map] {
                    if !map_stem.trim().is_empty()
                        && !candidate_stems
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(map_stem))
                    {
                        candidate_stems.push(map_stem.clone());
                    }
                }

                for stem in &candidate_stems {
                    let Ok(pkg_name) = PackageName::parse(stem) else {
                        continue;
                    };
                    let Ok(pkg_id) = pkg_store.load(&pkg_name) else {
                        continue;
                    };
                    let pkg = pkg_store.get(pkg_id);
                    if let Ok(Some(def)) = extract_mission_definition_from_package(pkg, &obj_path) {
                        extracted = Some(def);
                        break;
                    }
                }
            }

            // Fall back to `extract_mission_definition` when not found above OR when `.int`
            // `<Strings:...>` / `<StringAliasMap:...>` localization tokens need expansion.
            if extracted.is_none() || extracted.as_ref().is_some_and(extracted_needs_int_expansion)
            {
                if let Ok(Some(expanded)) = extract_mission_definition(cooked, &obj_path) {
                    extracted = Some(expanded);
                }
            }

            if let Some(def) = extracted {
                mission.apply_extracted_definition(&def);
                hydrated_count += 1;
            }
        }

        if hydrated_count > 0 {
            self.bump_revision();
        }
        hydrated_count
    }

    /// Monotonically increasing revision counter bumped on every state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// All mission definitions managed by this runner in deterministic order.
    pub fn missions(&self) -> &[CampaignMissionDef] {
        &self.missions
    }

    /// Looks up a mission by ID (case-insensitive).
    pub fn mission(&self, mission_id: &str) -> Option<&CampaignMissionDef> {
        let needle = mission_id.trim();
        self.missions
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(needle))
    }

    /// Looks up a mutable mission by ID (case-insensitive).
    pub fn mission_mut(&mut self, mission_id: &str) -> Option<&mut CampaignMissionDef> {
        let needle = mission_id.trim();
        self.missions
            .iter_mut()
            .find(|m| m.id.eq_ignore_ascii_case(needle))
    }

    /// ID of the currently tracked HUD/waypoint mission, if any.
    pub fn active_mission_id(&self) -> Option<&str> {
        self.active_mission_id.as_deref()
    }

    /// Selects a non-`Locked`, non-`Completed` mission as the active tracked HUD mission.
    pub fn set_active_mission(&mut self, mission_id: &str) -> bool {
        let needle = mission_id.trim();
        let Some(found) = self.missions.iter().find(|m| {
            m.id.eq_ignore_ascii_case(needle)
                && matches!(
                    m.status,
                    CampaignMissionStatus::Available
                        | CampaignMissionStatus::Active
                        | CampaignMissionStatus::ReadyToTurnIn
                )
        }) else {
            return false;
        };
        let next_id = found.id.clone();
        if self.active_mission_id.as_deref() != Some(next_id.as_str()) {
            self.active_mission_id = Some(next_id);
            self.bump_revision();
        }
        true
    }

    /// Drains buffered subtitle/dialog toasts emitted across recent mission transitions.
    pub fn drain_dialog_toasts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.dialog_toasts)
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn push_dialog_toast(&mut self, toast: String) {
        if toast.is_empty() {
            return;
        }
        if self.dialog_toasts.len() >= MAX_CAMPAIGN_DIALOG_TOASTS {
            self.dialog_toasts.remove(0);
        }
        self.dialog_toasts.push(toast);
    }

    /// Accepts an [`CampaignMissionStatus::Available`] mission (`Available -> Active`), tracks it
    /// on the HUD, and returns its accept subtitle/dialog toast.
    ///
    /// Returns `None` without mutating state if `mission_id` is unknown or not `Available`.
    pub fn accept_mission(&mut self, mission_id: &str) -> Option<String> {
        let needle = mission_id.trim();
        let idx = self
            .missions
            .iter()
            .position(|m| m.id.eq_ignore_ascii_case(needle))?;
        if self.missions[idx].status != CampaignMissionStatus::Available {
            return None;
        }
        for obj in &mut self.missions[idx].objectives {
            obj.progress = 0;
        }
        self.missions[idx].status = if self.missions[idx].objectives.is_empty() {
            CampaignMissionStatus::ReadyToTurnIn
        } else {
            CampaignMissionStatus::Active
        };
        let canonical_id = self.missions[idx].id.clone();
        let title = self.missions[idx].title.clone();
        let dialog = self.missions[idx].accept_dialog_toast.clone();
        self.active_mission_id = Some(canonical_id);

        let toast = if dialog.trim().is_empty() {
            format!("Mission Accepted: {title}")
        } else {
            format!("Mission Accepted: {title} - {dialog}")
        };
        self.push_dialog_toast(toast.clone());
        self.bump_revision();
        Some(toast)
    }

    /// Internal sequential objective advancement across all [`CampaignMissionStatus::Active`]
    /// missions. Only each active mission's **first incomplete objective** may advance, rejecting
    /// out-of-order and duplicate/excess progress deterministically.
    fn advance_active_objectives<F>(&mut self, mut try_advance: F) -> Vec<String>
    where
        F: FnMut(&CampaignObjective) -> Option<u32>,
    {
        let mut emitted = Vec::new();
        let mut mutated = false;

        for mission in &mut self.missions {
            if mission.status != CampaignMissionStatus::Active {
                continue;
            }
            let Some(obj_idx) = mission.objectives.iter().position(|o| !o.is_complete()) else {
                continue;
            };
            let delta = {
                let obj = &mission.objectives[obj_idx];
                match try_advance(obj) {
                    Some(d) if d > 0 => d,
                    _ => continue,
                }
            };
            let req = mission.objectives[obj_idx].required();
            let before = mission.objectives[obj_idx].progress;
            if before >= req {
                continue;
            }
            let after = before.saturating_add(delta).min(req);
            if after == before {
                continue;
            }
            mission.objectives[obj_idx].progress = after;
            mutated = true;

            let obj_line = mission.objectives[obj_idx].tracker_line();
            let progress_toast = if after >= req {
                format!("Objective Complete: {obj_line}")
            } else {
                format!("Objective Updated: {obj_line}")
            };
            emitted.push(progress_toast);

            if mission.all_objectives_complete() {
                mission.status = CampaignMissionStatus::ReadyToTurnIn;
                let ready_toast = if mission.ready_dialog_toast.trim().is_empty() {
                    format!(
                        "Mission Ready to Turn In: {} ({})",
                        mission.title, mission.turn_in_npc
                    )
                } else {
                    format!(
                        "Mission Ready to Turn In: {} - {}",
                        mission.title, mission.ready_dialog_toast
                    )
                };
                emitted.push(ready_toast);
            }
        }

        if mutated {
            for toast in &emitted {
                self.push_dialog_toast(toast.clone());
            }
            self.bump_revision();
        }
        emitted
    }

    /// Credits one enemy kill matching `target_tag` on `current_map` against active sequential
    /// [`CampaignObjectiveKind::Kill`] objectives, returning emitted subtitle/progress toasts.
    pub fn record_kill(&mut self, target_tag: &str, current_map: &str) -> Vec<String> {
        if target_tag.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::Kill {
                target_tag: expected,
                ..
            } if campaign_map_matches(&obj.map_name, current_map)
                && campaign_tag_matches(expected, target_tag) =>
            {
                Some(1)
            }
            _ => None,
        })
    }

    /// Credits `count` collected items matching `item_tag` on `current_map` against active
    /// sequential [`CampaignObjectiveKind::Collect`] objectives, returning emitted toasts.
    pub fn record_collect(
        &mut self,
        item_tag: &str,
        count: u32,
        current_map: &str,
    ) -> Vec<String> {
        if item_tag.trim().is_empty() || count == 0 {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::Collect {
                item_tag: expected, ..
            } if campaign_map_matches(&obj.map_name, current_map)
                && campaign_tag_matches(expected, item_tag) =>
            {
                Some(count)
            }
            _ => None,
        })
    }

    /// Credits one world interaction matching `target_tag` on `current_map` against active
    /// sequential [`CampaignObjectiveKind::Interact`] (or matching [`CampaignObjectiveKind::TalkToNpc`])
    /// objectives, returning emitted toasts.
    pub fn record_interact(&mut self, target_tag: &str, current_map: &str) -> Vec<String> {
        if target_tag.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::Interact {
                target_tag: expected,
                ..
            } if campaign_map_matches(&obj.map_name, current_map)
                && campaign_tag_matches(expected, target_tag) =>
            {
                Some(1)
            }
            CampaignObjectiveKind::TalkToNpc { npc_name }
                if campaign_map_matches(&obj.map_name, current_map)
                    && campaign_tag_matches(npc_name, target_tag) =>
            {
                Some(1)
            }
            _ => None,
        })
    }

    /// Credits speaking with `npc_name` on `current_map` against active sequential
    /// [`CampaignObjectiveKind::TalkToNpc`] objectives, returning emitted toasts.
    pub fn record_talk_to_npc(&mut self, npc_name: &str, current_map: &str) -> Vec<String> {
        if npc_name.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::TalkToNpc { npc_name: expected }
                if campaign_map_matches(&obj.map_name, current_map)
                    && campaign_tag_matches(expected, npc_name) =>
            {
                Some(1)
            }
            _ => None,
        })
    }

    /// Credits arriving on `map_name` against active sequential
    /// [`CampaignObjectiveKind::TravelToMap`] objectives, returning emitted toasts.
    pub fn record_map_arrival(&mut self, map_name: &str) -> Vec<String> {
        if map_name.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::TravelToMap {
                map_name: destination,
            } if campaign_map_matches(destination, map_name) => Some(1),
            _ => None,
        })
    }

    fn all_prerequisites_completed(&self, prereqs: &[String]) -> bool {
        prereqs.iter().all(|req_id| {
            self.missions.iter().any(|m| {
                m.id.eq_ignore_ascii_case(req_id) && m.status == CampaignMissionStatus::Completed
            })
        })
    }

    /// Turns in a [`CampaignMissionStatus::ReadyToTurnIn`] mission (`ReadyToTurnIn -> Completed`),
    /// unlocks any dependent next missions in the chain, automatically advances the tracked HUD
    /// mission, emits a turn-in subtitle toast, and returns the [`MissionRewardPayout`].
    ///
    /// Returns `None` without mutating state if `mission_id` is unknown or not `ReadyToTurnIn`.
    pub fn turn_in_mission(&mut self, mission_id: &str) -> Option<MissionRewardPayout> {
        let needle = mission_id.trim();
        let idx = self
            .missions
            .iter()
            .position(|m| m.id.eq_ignore_ascii_case(needle))?;
        if self.missions[idx].status != CampaignMissionStatus::ReadyToTurnIn {
            return None;
        }

        self.missions[idx].status = CampaignMissionStatus::Completed;
        for obj in &mut self.missions[idx].objectives {
            obj.progress = obj.required();
        }

        let canonical_id = self.missions[idx].id.clone();
        let mission_title = self.missions[idx].title.clone();
        let xp = self.missions[idx].reward_xp;
        let money = self.missions[idx].reward_money;
        let eridium = self.missions[idx].reward_eridium;
        let reward_weapon_query = self.missions[idx].reward_weapon_query.clone();
        let explicit_next = self.missions[idx].next_mission_ids.clone();
        let turn_in_dialog = self.missions[idx].turn_in_dialog_toast.clone();

        // Determine which locked missions now have all prerequisites satisfied or are explicitly chained.
        let mut to_unlock = Vec::new();
        for (i, candidate) in self.missions.iter().enumerate() {
            if candidate.status != CampaignMissionStatus::Locked {
                continue;
            }
            let explicitly_chained = explicit_next
                .iter()
                .any(|next_id| next_id.eq_ignore_ascii_case(&candidate.id));
            let prereqs_met = if candidate.prerequisite_ids.is_empty() {
                explicitly_chained
            } else {
                self.all_prerequisites_completed(&candidate.prerequisite_ids)
            };
            if prereqs_met {
                to_unlock.push(i);
            }
        }

        let mut unlocked_missions = Vec::with_capacity(to_unlock.len());
        for i in to_unlock {
            self.missions[i].status = CampaignMissionStatus::Available;
            unlocked_missions.push(self.missions[i].id.clone());
        }

        // Automatically advance the active tracked mission if the turned-in mission was tracked.
        let was_tracked = self
            .active_mission_id
            .as_deref()
            .is_none_or(|id| id.eq_ignore_ascii_case(&canonical_id));
        if was_tracked {
            self.active_mission_id = unlocked_missions
                .first()
                .cloned()
                .or_else(|| Self::pick_initial_tracked_id(&self.missions));
        }

        let mut payout_toast = format!("Mission Complete: {mission_title} (+{xp} XP");
        if money > 0 {
            payout_toast.push_str(&format!(", +${money}"));
        }
        if eridium > 0 {
            payout_toast.push_str(&format!(", +{eridium} Eridium"));
        }
        payout_toast.push(')');
        if !turn_in_dialog.trim().is_empty() {
            payout_toast.push_str(" - ");
            payout_toast.push_str(turn_in_dialog.trim());
        }
        self.push_dialog_toast(payout_toast);
        self.bump_revision();

        Some(MissionRewardPayout {
            mission_id: canonical_id,
            mission_title,
            xp,
            money,
            eridium,
            reward_weapon_query,
            unlocked_missions,
        })
    }

    fn mission_waypoint_for_map(
        mission: &CampaignMissionDef,
        map_name: &str,
    ) -> Option<([f64; 3], String)> {
        match mission.status {
            CampaignMissionStatus::Active => {
                let obj = mission.active_objective()?;
                if !campaign_map_matches(&obj.map_name, map_name) {
                    return None;
                }
                let wp = obj.waypoint_uu?;
                if all_finite_v3(wp) {
                    Some((wp, obj.label.clone()))
                } else {
                    None
                }
            }
            CampaignMissionStatus::ReadyToTurnIn => {
                if !campaign_map_matches(&mission.turn_in_map, map_name) {
                    return None;
                }
                if all_finite_v3(mission.turn_in_location_uu) {
                    Some((
                        mission.turn_in_location_uu,
                        format!("Turn In: {}", mission.turn_in_npc),
                    ))
                } else {
                    None
                }
            }
            CampaignMissionStatus::Locked
            | CampaignMissionStatus::Available
            | CampaignMissionStatus::Completed => None,
        }
    }

    fn active_waypoint_with_status_for_map(
        &self,
        map_name: &str,
    ) -> Option<([f64; 3], String, CampaignMissionStatus)> {
        if map_name.trim().is_empty() {
            return None;
        }
        if let Some(tracked_id) = self.active_mission_id.as_deref()
            && let Some(tracked) = self.mission(tracked_id)
            && matches!(
                tracked.status,
                CampaignMissionStatus::Active | CampaignMissionStatus::ReadyToTurnIn
            )
        {
            return Self::mission_waypoint_for_map(tracked, map_name)
                .map(|(pos, label)| (pos, label, tracked.status));
        }
        self.missions.iter().find_map(|m| {
            Self::mission_waypoint_for_map(m, map_name)
                .map(|(pos, label)| (pos, label, m.status))
        })
    }

    /// Returns the active HUD/minimap objective waypoint diamond `(location_uu, label)` for
    /// `map_name`, scoped to the tracked active/turn-in mission (or the first active/turn-in
    /// mission on `map_name` when no active mission is explicitly tracked).
    pub fn active_waypoint_for_map(&self, map_name: &str) -> Option<([f64; 3], String)> {
        self.active_waypoint_with_status_for_map(map_name)
            .map(|(pos, label, _)| (pos, label))
    }

    /// Returns all world-space NPC `!` (`Available`) and `?` (`ReadyToTurnIn`) markers for
    /// `map_name` in deterministic mission order.
    pub fn npc_markers_for_map(&self, map_name: &str) -> Vec<NpcWorldMarker> {
        if map_name.trim().is_empty() {
            return Vec::new();
        }
        let mut markers = Vec::new();
        for mission in &self.missions {
            match mission.status {
                CampaignMissionStatus::Available => {
                    if campaign_map_matches(&mission.giver_map, map_name)
                        && all_finite_v3(mission.giver_location_uu)
                    {
                        markers.push(NpcWorldMarker {
                            mission_id: mission.id.clone(),
                            npc_name: mission.giver_npc.clone(),
                            location_uu: mission.giver_location_uu,
                            map_name: mission.giver_map.clone(),
                            kind: NpcMarkerKind::AvailableExclamation,
                        });
                    }
                }
                CampaignMissionStatus::ReadyToTurnIn => {
                    if campaign_map_matches(&mission.turn_in_map, map_name)
                        && all_finite_v3(mission.turn_in_location_uu)
                    {
                        markers.push(NpcWorldMarker {
                            mission_id: mission.id.clone(),
                            npc_name: mission.turn_in_npc.clone(),
                            location_uu: mission.turn_in_location_uu,
                            map_name: mission.turn_in_map.clone(),
                            kind: NpcMarkerKind::TurnInQuestion,
                        });
                    }
                }
                CampaignMissionStatus::Locked
                | CampaignMissionStatus::Active
                | CampaignMissionStatus::Completed => {}
            }
        }
        markers
    }

    /// Projects [`Self::npc_markers_for_map`] and [`Self::active_waypoint_for_map`] into
    /// [`MapLandmark`] entries for `Bl2MapDriver` / `MapTabView`.
    pub fn map_landmarks_for_map(&self, map_name: &str) -> Vec<MapLandmark> {
        let mut landmarks: Vec<MapLandmark> = self
            .npc_markers_for_map(map_name)
            .into_iter()
            .map(|marker| MapLandmarkView {
                label: marker.npc_name,
                kind: marker.kind.landmark_kind().to_string(),
                position: v3_to_f32(marker.location_uu),
            })
            .collect();
        if let Some((pos, label, status)) = self.active_waypoint_with_status_for_map(map_name)
            && status == CampaignMissionStatus::Active
        {
            landmarks.push(MapLandmarkView {
                label,
                kind: "objective".to_string(),
                position: v3_to_f32(pos),
            });
        }
        landmarks
    }

    /// Returns `(mission_title, objective_progress_lines)` for the HUD mission tracker (e.g.
    /// `("Outpost Cleanup", vec!["Clear outpost raiders [2/4]", "Restore settlement power [0/1]"])`).
    pub fn hud_tracker_lines(&self) -> (String, Vec<String>) {
        let tracked = self
            .active_mission_id
            .as_deref()
            .and_then(|id| self.mission(id))
            .filter(|m| {
                matches!(
                    m.status,
                    CampaignMissionStatus::Available
                        | CampaignMissionStatus::Active
                        | CampaignMissionStatus::ReadyToTurnIn
                )
            })
            .or_else(|| {
                self.missions.iter().find(|m| {
                    matches!(
                        m.status,
                        CampaignMissionStatus::Active
                            | CampaignMissionStatus::ReadyToTurnIn
                            | CampaignMissionStatus::Available
                    )
                })
            });

        let Some(mission) = tracked else {
            return (String::new(), Vec::new());
        };

        match mission.status {
            CampaignMissionStatus::Available => (
                mission.title.clone(),
                vec![format!("Accept mission from {}", mission.giver_npc)],
            ),
            CampaignMissionStatus::Active => (
                mission.title.clone(),
                mission
                    .objectives
                    .iter()
                    .map(CampaignObjective::tracker_line)
                    .collect(),
            ),
            CampaignMissionStatus::ReadyToTurnIn => {
                let mut lines: Vec<String> = mission
                    .objectives
                    .iter()
                    .map(CampaignObjective::tracker_line)
                    .collect();
                lines.push(format!("Turn in to {}", mission.turn_in_npc));
                (mission.title.clone(), lines)
            }
            CampaignMissionStatus::Locked | CampaignMissionStatus::Completed => {
                (String::new(), Vec::new())
            }
        }
    }

    /// Builds a [`MissionTrackerState`] snapshot for `Bl2HudDriver` from the currently tracked
    /// mission while it is [`CampaignMissionStatus::Active`] or
    /// [`CampaignMissionStatus::ReadyToTurnIn`].
    pub fn to_hud_tracker(&self) -> Option<MissionTrackerState> {
        let mission = self
            .active_mission_id
            .as_deref()
            .and_then(|id| self.mission(id))?;
        match mission.status {
            CampaignMissionStatus::Active => {
                let lines = mission
                    .objectives
                    .iter()
                    .map(|obj| MissionTrackerLine::new(obj.tracker_line(), obj.is_complete(), false))
                    .collect();
                Some(MissionTrackerState::new(mission.title.clone(), lines))
            }
            CampaignMissionStatus::ReadyToTurnIn => {
                let lines = mission
                    .objectives
                    .iter()
                    .map(|obj| MissionTrackerLine::new(obj.tracker_line(), true, false))
                    .collect();
                let mut state = MissionTrackerState::new(mission.title.clone(), lines);
                state.turn_in = true;
                Some(state)
            }
            CampaignMissionStatus::Locked
            | CampaignMissionStatus::Available
            | CampaignMissionStatus::Completed => None,
        }
    }

    /// Exports completed mission IDs in deterministic definition order for save-slot persistence.
    pub fn export_completed_ids(&self) -> Vec<String> {
        self.missions
            .iter()
            .filter(|m| m.status == CampaignMissionStatus::Completed)
            .map(|m| m.id.clone())
            .collect()
    }

    /// Restores campaign completion state from a saved list of completed mission IDs, unlocking
    /// every mission whose prerequisites are satisfied and selecting the next tracked mission.
    pub fn import_completed_ids(&mut self, ids: &[String]) {
        let completed_set: BTreeSet<String> = ids
            .iter()
            .map(|id| id.trim().to_ascii_lowercase())
            .filter(|id| !id.is_empty())
            .collect();

        for mission in &mut self.missions {
            if completed_set.contains(&mission.id.to_ascii_lowercase()) {
                mission.status = CampaignMissionStatus::Completed;
                for obj in &mut mission.objectives {
                    obj.progress = obj.required();
                }
            } else {
                mission.status = CampaignMissionStatus::Locked;
                for obj in &mut mission.objectives {
                    obj.progress = 0;
                }
            }
        }

        let mut unlock_indices = Vec::new();
        for (idx, mission) in self.missions.iter().enumerate() {
            if mission.status == CampaignMissionStatus::Completed {
                continue;
            }
            let unlocked = mission.prerequisite_ids.is_empty()
                || self.all_prerequisites_completed(&mission.prerequisite_ids);
            if unlocked {
                unlock_indices.push(idx);
            }
        }
        for idx in unlock_indices {
            self.missions[idx].status = CampaignMissionStatus::Available;
        }

        self.active_mission_id = Self::pick_initial_tracked_id(&self.missions);
        self.dialog_toasts.clear();
        self.bump_revision();
    }
}

// ------------------------------------------------------------------------------------------------ Part 7: Sanctuary Hub Interaction Director (lane P5-18)

/// Canonical named NPCs placed in Sanctuary (`Sanctuary_Dynamic.upk` `WillowAIPawn` &
/// `AIClassDefinition` exports plus `InteractiveObj_CrazyEarl_BlackMarket`; object names only,
/// `AGENTS.md` rule 1; runtime hub interaction routing `UNVERIFIED` in live game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SanctuaryHubNpcKind {
    Roland,
    Lilith,
    Scooter,
    Marcus,
    Moxxi,
    DrZed,
    Tannis,
    Claptrap,
    CrazyEarl,
    SirHammerlock,
}

impl SanctuaryHubNpcKind {
    /// All canonical Sanctuary hub NPCs in deterministic order.
    pub const ALL: [SanctuaryHubNpcKind; 10] = [
        Self::Roland,
        Self::Lilith,
        Self::Scooter,
        Self::Marcus,
        Self::Moxxi,
        Self::DrZed,
        Self::Tannis,
        Self::Claptrap,
        Self::CrazyEarl,
        Self::SirHammerlock,
    ];

    /// Cooked `Sanctuary_Dynamic.upk` archetype or interactive-object path (object names only,
    /// `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn cooked_archetype_path(self) -> &'static str {
        match self {
            Self::Roland => "GD_RolandNPC.Character.Pawn_RolandNPC",
            Self::Lilith => "GD_LilithNPC.Character.Pawn_LilithNPC",
            Self::Scooter => "GD_Scooter.Character.Pawn_Scooter",
            Self::Marcus => "GD_Marcus.Character.Pawn_Marcus",
            Self::Moxxi => "GD_Moxxi.Character.Pawn_Moxxi",
            Self::DrZed => "GD_Zed.Character.Pawn_Zed",
            Self::Tannis => "GD_TannisNPC.Character.Pawn_TannisNPC",
            Self::Claptrap => "GD_ClapTrap.Character.Pawn_ClapTrap",
            Self::CrazyEarl => {
                "GD_Balance_Shopping.VendingMachines.InteractiveObj_CrazyEarl_BlackMarket"
            }
            Self::SirHammerlock => "GD_Hammerlock.Character.Pawn_Hammerlock",
        }
    }

    /// Cooked `AIClassDefinition.DefaultDisplayName` from `Sanctuary_Dynamic.upk` (NPC name only,
    /// `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Roland => "Roland",
            Self::Lilith => "Lilith",
            Self::Scooter => "Scooter",
            Self::Marcus => "Marcus Kincaid",
            Self::Moxxi => "Moxxi",
            Self::DrZed => "Dr. Zed",
            Self::Tannis => "Dr. Patricia Tannis",
            Self::Claptrap => "Claptrap",
            Self::CrazyEarl => "Crazy Earl",
            Self::SirHammerlock => "Sir Hammerlock",
        }
    }

    /// Short mission-giver key matching `CampaignMissionDef::giver_npc` / `MissionDefinition.MissionGiver`.
    pub const fn mission_giver_key(self) -> &'static str {
        match self {
            Self::Roland => "Roland",
            Self::Lilith => "Lilith",
            Self::Scooter => "Scooter",
            Self::Marcus => "Marcus",
            Self::Moxxi => "Moxxi",
            Self::DrZed => "Dr. Zed",
            Self::Tannis => "Tannis",
            Self::Claptrap => "Claptrap",
            Self::CrazyEarl => "Crazy Earl",
            Self::SirHammerlock => "Sir Hammerlock",
        }
    }

    /// Cooked `AIClassDefinition.GroundSpeed` (uu/s) decoded from `Sanctuary_Dynamic.upk`
    /// (`0.0` for Crazy Earl's stationary blast-door market; `UNVERIFIED` in live game).
    pub const fn cooked_ground_speed_uu(self) -> f64 {
        match self {
            Self::Roland | Self::Scooter | Self::Marcus | Self::DrZed | Self::SirHammerlock => {
                294.0
            }
            Self::Lilith | Self::Tannis => 190.0,
            Self::Moxxi => 234.0,
            Self::Claptrap => 450.0,
            Self::CrazyEarl => 0.0,
        }
    }

    /// Neutral own-words hub role summary (`UNVERIFIED` host stand-in; zero verbatim game dialogue,
    /// `AGENTS.md` rule 1).
    pub const fn hub_role_summary(self) -> &'static str {
        match self {
            Self::Roland => "Crimson Raiders HQ commander and plot mission giver.",
            Self::Lilith => "Crimson Raiders Siren advisor and story mission giver.",
            Self::Scooter => "Sanctuary garage mechanic and Catch-A-Ride mission giver.",
            Self::Marcus => "Munitions dealer and elemental firing-range instructor.",
            Self::Moxxi => "Bar proprietor hosting the tip jar and slot machines.",
            Self::DrZed => "Sanctuary medical clinic operator and side mission giver.",
            Self::Tannis => "Eridian researcher stationed in Crimson Raiders HQ.",
            Self::Claptrap => "Caretaker of the cross-character transfer stash and town errands.",
            Self::CrazyEarl => "Black Market vendor trading SDU upgrades for Eridium.",
            Self::SirHammerlock => "Pandora naturalist and hunting side mission giver.",
        }
    }

    /// Neutral own-words ambient hub greeting emitted when no mission accept/turn-in is active
    /// (`UNVERIFIED` host stand-in; zero verbatim game dialogue, `AGENTS.md` rule 1).
    pub const fn neutral_greeting_toast(self) -> &'static str {
        match self {
            Self::Roland => "Roland: Sanctuary defenses are holding. Check the HQ board for orders.",
            Self::Lilith => "Lilith: Stay sharp out there, Vault Hunter.",
            Self::Scooter => "Scooter: Garage is open whenever you need vehicle work.",
            Self::Marcus => "Marcus: Browse munitions or step downstairs to test elemental weapons.",
            Self::Moxxi => "Moxxi: Welcome to the bar. Try the slot machines or leave a tip.",
            Self::DrZed => "Dr. Zed: Patch yourself up at the med vendor before heading out.",
            Self::Tannis => "Tannis: Bring back any Eridian readings you uncover outside town.",
            Self::Claptrap => "Claptrap: My transfer stash is ready whenever you want to trade gear.",
            Self::CrazyEarl => "Crazy Earl: Bring Eridium if you want SDU upgrades.",
            Self::SirHammerlock => "Sir Hammerlock: Let me know if you are up for a field expedition.",
        }
    }

    /// Matches a runtime actor object path, archetype path, or short display name to a
    /// [`SanctuaryHubNpcKind`] (case-insensitive).
    pub fn from_actor_hint(hint: &str) -> Option<Self> {
        let low = hint.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        if low.contains("roland") {
            Some(Self::Roland)
        } else if low.contains("lilith") {
            Some(Self::Lilith)
        } else if low.contains("scooter") {
            Some(Self::Scooter)
        } else if low.contains("marcus") {
            Some(Self::Marcus)
        } else if low.contains("moxxi") && !low.contains("tipjar") && !low.contains("radio") {
            Some(Self::Moxxi)
        } else if low.contains("zed") && !low.contains("surgerypatient") {
            Some(Self::DrZed)
        } else if low.contains("tannis") {
            Some(Self::Tannis)
        } else if low.contains("claptrap") && !low.contains("secretstash") {
            Some(Self::Claptrap)
        } else if low.contains("crazyearl") || low.contains("crazy earl") || low == "earl" {
            Some(Self::CrazyEarl)
        } else if low.contains("hammerlock") {
            Some(Self::SirHammerlock)
        } else {
            None
        }
    }
}

/// Canonical interactive hub stations placed in Sanctuary (`Sanctuary_P.upk` and
/// `Sanctuary_Dynamic.upk` `InteractiveObjectDefinition` / travel station exports; object names
/// only, `AGENTS.md` rule 1; live counts from `WAVE_DE_REALGAME_PARITY.md` §3).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SanctuaryHubStationKind {
    GoldenChest,
    VaultBank,
    ClaptrapsSecretStash,
    SlotMachine,
    MoxxiTipJar,
    QuickChange,
    FastTravel,
    BountyBoard,
    CrazyEarlBlackMarket,
    SanctuaryGate,
    PowerCoreSlot,
}

impl SanctuaryHubStationKind {
    /// All canonical Sanctuary hub stations in deterministic order.
    pub const ALL: [SanctuaryHubStationKind; 11] = [
        Self::GoldenChest,
        Self::VaultBank,
        Self::ClaptrapsSecretStash,
        Self::SlotMachine,
        Self::MoxxiTipJar,
        Self::QuickChange,
        Self::FastTravel,
        Self::BountyBoard,
        Self::CrazyEarlBlackMarket,
        Self::SanctuaryGate,
        Self::PowerCoreSlot,
    ];

    /// Cooked `Sanctuary_P.upk` / `Sanctuary_Dynamic.upk` definition object path (object names
    /// only, `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn cooked_definition_path(self) -> &'static str {
        match self {
            Self::GoldenChest => {
                "GD_Balance_Treasure.InteractiveObjects.InteractiveObj_TreasureChest_Golden"
            }
            Self::VaultBank => "GD_GameSystemMachines.InteractiveObjects.Bank",
            Self::ClaptrapsSecretStash => {
                "GD_GameSystemMachines.InteractiveObjects.ClaptrapsSecretStash"
            }
            Self::SlotMachine => "gd_slotmachine.SlotMachine",
            Self::MoxxiTipJar => "GD_Episode05Data.BalanceDefs.MO_Ep5_MoxxiTipJar",
            Self::QuickChange => {
                "GD_GameSystemMachines.InteractiveObjects.CharacterCustomizationMachine"
            }
            Self::FastTravel => "GD_GameSystemMachines.InteractiveObjects.FastTravelMachine",
            Self::BountyBoard => "GD_GameSystemMachines.InteractiveObjects.BountyBoard",
            Self::CrazyEarlBlackMarket => {
                "GD_Balance_Shopping.VendingMachines.InteractiveObj_CrazyEarl_BlackMarket"
            }
            Self::SanctuaryGate => "GD_SanctuaryObjects.InteractiveObjects.SanctuaryGate",
            Self::PowerCoreSlot => "GD_Episode03Data.InteractiveObjects.MO_Ep3_PowerSupply",
        }
    }

    /// Human-readable neutral station display label (`UNVERIFIED`).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::GoldenChest => "Golden Chest",
            Self::VaultBank => "Crimson Raiders Bank",
            Self::ClaptrapsSecretStash => "Claptrap's Secret Stash",
            Self::SlotMachine => "Slot Machine",
            Self::MoxxiTipJar => "Moxxi's Tip Jar",
            Self::QuickChange => "Quick Change Station",
            Self::FastTravel => "Fast Travel Station",
            Self::BountyBoard => "Sanctuary Bounty Board",
            Self::CrazyEarlBlackMarket => "Crazy Earl's Black Market",
            Self::SanctuaryGate => "Sanctuary Gate",
            Self::PowerCoreSlot => "Sanctuary Power Core",
        }
    }

    /// Tactical map landmark frame kind for this station (`UNVERIFIED` host stand-in).
    pub const fn map_landmark_kind(self) -> &'static str {
        match self {
            Self::FastTravel => "fast_travel",
            Self::BountyBoard => "eligible",
            Self::QuickChange => "quick_change",
            Self::VaultBank | Self::ClaptrapsSecretStash => "storage",
            Self::GoldenChest | Self::SlotMachine | Self::MoxxiTipJar => "station",
            Self::CrazyEarlBlackMarket => "vendor",
            Self::SanctuaryGate | Self::PowerCoreSlot => "objective",
        }
    }

    /// Matches a runtime `InteractiveObjectDefinition` path or actor name to a
    /// [`SanctuaryHubStationKind`] (case-insensitive).
    pub fn from_actor_hint(hint: &str) -> Option<Self> {
        let low = hint.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        if low.contains("treasurechest_golden") || low.contains("golden_chest") {
            Some(Self::GoldenChest)
        } else if low.contains("claptrapssecretstash") || low.contains("secret_stash") {
            Some(Self::ClaptrapsSecretStash)
        } else if low.ends_with(".bank") || low.contains("vault_bank") || low == "bank" {
            Some(Self::VaultBank)
        } else if low.contains("slotmachine") || low.contains("slot_machine") {
            Some(Self::SlotMachine)
        } else if low.contains("moxxitipjar") || low.contains("tip_jar") {
            Some(Self::MoxxiTipJar)
        } else if low.contains("charactercustomizationmachine") || low.contains("quick_change") {
            Some(Self::QuickChange)
        } else if low.contains("fasttravelmachine") || low.contains("fasttravelstation") {
            Some(Self::FastTravel)
        } else if low.contains("bountyboard") || low.contains("bounty_board") {
            Some(Self::BountyBoard)
        } else if low.contains("crazyearl_blackmarket") || low.contains("black_market") {
            Some(Self::CrazyEarlBlackMarket)
        } else if low.contains("sanctuarygate") || low.contains("sanctuary_gate") {
            Some(Self::SanctuaryGate)
        } else if low.contains("mo_ep3_powersupply")
            || low.contains("sanctuaryshieldpylon")
            || low.contains("power_core")
        {
            Some(Self::PowerCoreSlot)
        } else {
            None
        }
    }
}

/// Sanctuary gate and power-core progression phase mirroring cooked `SanctuaryGate`
/// (`Closed`/`Open`/`Hidden`) and `MO_Ep3_PowerSupply` (`Invisible`/`Ghost`/`Installed`/
/// `Ep8_ReplacePowerCore`/`Ep8_Installed`) sequences in `Sanctuary_Dynamic.upk` (`UNVERIFIED` in
/// live game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SanctuaryPowerCorePhase {
    /// Before Episode 3 gate clearance (`SanctuaryGate = Closed`, `PowerSupply = Invisible`).
    GateLocked,
    /// Episode 4 power-core replacement active (`SanctuaryGate = Open`, `PowerSupply = Ghost`).
    PowerCoreNeeded,
    /// Standard Sanctuary hub state (`PowerSupply = Installed`, shield online, stations active).
    #[default]
    ShieldOnline,
    /// Episode 8 sabotage state (`Ep8_ReplacePowerCore` prompt active).
    ReplaceCoreSabotage,
    /// Post-liftoff airborne Sanctuary (`Ep8_Installed`).
    SanctuaryAirborne,
}

impl SanctuaryPowerCorePhase {
    /// Cooked `SanctuaryGate` behavior sequence name corresponding to this phase (`UNVERIFIED`).
    pub const fn gate_sequence_name(self) -> &'static str {
        match self {
            Self::GateLocked => "Closed",
            Self::PowerCoreNeeded | Self::ShieldOnline | Self::ReplaceCoreSabotage => "Open",
            Self::SanctuaryAirborne => "Hidden",
        }
    }

    /// Cooked `MO_Ep3_PowerSupply` behavior sequence name corresponding to this phase (`UNVERIFIED`).
    pub const fn power_supply_sequence_name(self) -> &'static str {
        match self {
            Self::GateLocked => "Invisible",
            Self::PowerCoreNeeded => "Ghost",
            Self::ShieldOnline => "Installed",
            Self::ReplaceCoreSabotage => "Ep8_ReplacePowerCore",
            Self::SanctuaryAirborne => "Ep8_Installed",
        }
    }

    /// True while Sanctuary's main entry gate is open to pass through.
    pub const fn gate_open(self) -> bool {
        !matches!(self, Self::GateLocked)
    }

    /// True while Sanctuary's protective shield pylons are powered online.
    pub const fn shield_powered(self) -> bool {
        matches!(self, Self::ShieldOnline | Self::SanctuaryAirborne)
    }
}

/// Runtime-discovered actor binding for registering Sanctuary NPCs and stations dynamically
/// without hardcoding any real Sanctuary coordinates in tracked code (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubActorBinding {
    /// Runtime actor identifier (e.g. `"WillowInteractiveObject_3"`).
    pub actor_id: String,
    /// Cooked class/archetype/definition path hint used to classify the actor.
    pub definition_hint: String,
    /// Runtime-decoded UE3 world location `[X, Y, Z]` (uu).
    pub location_uu: [f64; 3],
}

/// Registered world-space anchor for one Sanctuary hub NPC (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubNpcAnchor {
    pub kind: SanctuaryHubNpcKind,
    pub actor_id: String,
    pub location_uu: [f64; 3],
}

/// Registered world-space anchor for one Sanctuary hub interactive station (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubStationAnchor {
    pub kind: SanctuaryHubStationKind,
    pub actor_id: String,
    pub location_uu: [f64; 3],
}

/// Target identity returned by [`SanctuaryHubDirector::nearest_prompt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SanctuaryHubTarget {
    Npc(SanctuaryHubNpcKind),
    Station {
        kind: SanctuaryHubStationKind,
        actor_id: String,
    },
}

/// Contextual ambient interaction prompt for the nearest aimed-at Sanctuary hub NPC or station
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubPrompt {
    pub target: SanctuaryHubTarget,
    pub display_name: String,
    pub primary_prompt: String,
    pub secondary_prompt: Option<String>,
    pub usable: bool,
    pub distance_uu: f64,
}

/// Result of tipping Moxxi's Sanctuary tip jar (`MO_Ep5_MoxxiTipJar`; `UNVERIFIED` in live game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoxxiTipOutcome {
    pub accepted: bool,
    pub amount_paid: u32,
    pub cumulative_tipped: u32,
    /// True on the tip that first reaches [`MOXXI_TIP_MILESTONE_PRIMARY`] (`$10,000`).
    pub reached_primary_milestone: bool,
    /// True on the tip that first reaches [`MOXXI_TIP_MILESTONE_SECONDARY`] (`$12,000`).
    pub reached_secondary_milestone: bool,
    pub toast: String,
}

/// Deterministic Sanctuary slot-machine reel outcome (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotMachineReward {
    Miss,
    CashPayout(u32),
    EridiumBars(u32),
    WeaponDrop { rarity_tier: u8 },
    LiveGrenade,
}

/// Result of pulling a Sanctuary slot machine (`gd_slotmachine.SlotMachine`; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotMachineSpinOutcome {
    pub accepted: bool,
    pub cost_paid: u32,
    pub reward: SlotMachineReward,
    pub spin_count: u32,
    pub toast: String,
}

/// Unified outcome returned by [`SanctuaryHubDirector`] NPC and station interaction handlers
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum SanctuaryHubInteractionOutcome {
    NpcMissionAccepted {
        npc: SanctuaryHubNpcKind,
        mission_id: String,
        toast: String,
    },
    NpcMissionTurnedIn {
        npc: SanctuaryHubNpcKind,
        payout: MissionRewardPayout,
    },
    NpcGreeting {
        npc: SanctuaryHubNpcKind,
        toast: String,
        ammo_refill: Option<BorrowedWeaponAmmoRefill>,
    },
    GoldenChestOpened {
        keys_spent: u32,
        toast: String,
    },
    GoldenChestDenied {
        toast: String,
    },
    StationMenuRequested {
        station: SanctuaryHubStationKind,
        toast: String,
    },
    StationLocked {
        station: SanctuaryHubStationKind,
        toast: String,
    },
    PowerCoreUpdated {
        previous: SanctuaryPowerCorePhase,
        current: SanctuaryPowerCorePhase,
        toast: String,
    },
    MoxxiTipped(MoxxiTipOutcome),
    SlotMachineSpun(SlotMachineSpinOutcome),
}

/// Deterministic Sanctuary hub interaction director managing dynamically bound NPCs, hub stations,
/// gate/power-core state, Golden Chest key spending, Moxxi tip-jar milestones, slot-machine spins,
/// and NPC greeting / mission-giver routing (`UNVERIFIED` host stand-in; zero hardcoded real
/// Sanctuary coordinates or verbatim dialogue, `AGENTS.md` rules 1 & 7).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubDirector {
    npcs: BTreeMap<SanctuaryHubNpcKind, SanctuaryHubNpcAnchor>,
    stations: Vec<SanctuaryHubStationAnchor>,
    power_core_phase: SanctuaryPowerCorePhase,
    secret_stash_unlocked: bool,
    interact_distance_uu: f64,
    total_tipped_moxxi: u32,
    moxxi_primary_milestone_claimed: bool,
    moxxi_secondary_milestone_claimed: bool,
    golden_chest_opens: u32,
    slot_machine_spins: u32,
    slot_rng_state: u64,
    revision: u64,
}

impl Default for SanctuaryHubDirector {
    fn default() -> Self {
        Self::new()
    }
}

impl SanctuaryHubDirector {
    /// Creates an empty Sanctuary hub director in [`SanctuaryPowerCorePhase::ShieldOnline`] using
    /// [`GIVER_INTERACTION_DISTANCE_UU`] (`350 uu`; call [`Self::with_live_interact_distance`] to
    /// use the live-confirmed `512 uu` `WillowPlayerController.InteractDistance`).
    pub fn new() -> Self {
        Self {
            npcs: BTreeMap::new(),
            stations: Vec::new(),
            power_core_phase: SanctuaryPowerCorePhase::ShieldOnline,
            secret_stash_unlocked: false,
            interact_distance_uu: GIVER_INTERACTION_DISTANCE_UU,
            total_tipped_moxxi: 0,
            moxxi_primary_milestone_claimed: false,
            moxxi_secondary_milestone_claimed: false,
            golden_chest_opens: 0,
            slot_machine_spins: 0,
            slot_rng_state: 0x5A1C_70A1_5107_2026,
            revision: 1,
        }
    }

    /// Configures the interaction reach to the live-confirmed `512 uu`
    /// (`LIVE_PLAYER_INTERACT_DISTANCE_UU`, `WAVE_DE_REALGAME_PARITY.md` §3).
    pub fn with_live_interact_distance(mut self) -> Self {
        self.interact_distance_uu = LIVE_PLAYER_INTERACT_DISTANCE_UU;
        self
    }

    /// Sets custom positive finite interaction distance (uu).
    pub fn set_interact_distance_uu(&mut self, dist_uu: f64) -> &mut Self {
        if dist_uu.is_finite() && dist_uu > 0.0 && self.interact_distance_uu != dist_uu {
            self.interact_distance_uu = dist_uu;
            self.bump_revision();
        }
        self
    }

    /// Current interaction distance (uu).
    pub const fn interact_distance_uu(&self) -> f64 {
        self.interact_distance_uu
    }

    /// Current Sanctuary gate / power-core progression phase.
    pub const fn power_core_phase(&self) -> SanctuaryPowerCorePhase {
        self.power_core_phase
    }

    /// Sets Sanctuary's gate and power-core progression phase (`UNVERIFIED`).
    pub fn set_power_core_phase(&mut self, phase: SanctuaryPowerCorePhase) -> &mut Self {
        if self.power_core_phase != phase {
            self.power_core_phase = phase;
            self.bump_revision();
        }
        self
    }

    /// Whether Claptrap's Secret Stash (`ClaptrapsSecretStash`) is unlocked.
    pub const fn secret_stash_unlocked(&self) -> bool {
        self.secret_stash_unlocked
    }

    /// Sets whether Claptrap's Secret Stash is unlocked (`Closed -> Unlocked`).
    pub fn set_secret_stash_unlocked(&mut self, unlocked: bool) -> &mut Self {
        if self.secret_stash_unlocked != unlocked {
            self.secret_stash_unlocked = unlocked;
            self.bump_revision();
        }
        self
    }

    /// Cumulative cash tipped into Moxxi's Sanctuary tip jar (`STAT_PLAYER_AMOUNT_TIPPED_MOXXI`).
    pub const fn total_tipped_moxxi(&self) -> u32 {
        self.total_tipped_moxxi
    }

    /// Number of times the Sanctuary Golden Chest has been opened in this session.
    pub const fn golden_chest_opens(&self) -> u32 {
        self.golden_chest_opens
    }

    /// Number of Sanctuary slot-machine pulls completed in this session.
    pub const fn slot_machine_spins(&self) -> u32 {
        self.slot_machine_spins
    }

    /// Monotonic revision bumped on every state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Registers or updates one named Sanctuary NPC anchor at runtime. Ignores non-finite locations.
    pub fn register_npc_anchor(
        &mut self,
        kind: SanctuaryHubNpcKind,
        actor_id: impl Into<String>,
        location_uu: [f64; 3],
    ) -> bool {
        if !all_finite_v3(location_uu) {
            return false;
        }
        self.npcs.insert(
            kind,
            SanctuaryHubNpcAnchor {
                kind,
                actor_id: actor_id.into(),
                location_uu,
            },
        );
        self.bump_revision();
        true
    }

    /// Registers one interactive Sanctuary hub station anchor at runtime (supports multiple
    /// instances of the same station kind, such as the 2 Sanctuary Slot Machines).
    pub fn register_station_anchor(
        &mut self,
        kind: SanctuaryHubStationKind,
        actor_id: impl Into<String>,
        location_uu: [f64; 3],
    ) -> bool {
        if !all_finite_v3(location_uu) {
            return false;
        }
        let id = actor_id.into();
        if let Some(existing) = self
            .stations
            .iter_mut()
            .find(|s| s.kind == kind && s.actor_id == id)
        {
            existing.location_uu = location_uu;
        } else {
            self.stations.push(SanctuaryHubStationAnchor {
                kind,
                actor_id: id,
                location_uu,
            });
        }
        self.bump_revision();
        true
    }

    /// Dynamically classifies and binds runtime-loaded Sanctuary actors into NPC and station
    /// anchors, returning `(npcs_bound, stations_bound)`. Zero real coordinates are hardcoded
    /// (`AGENTS.md` rule 1).
    pub fn resolve_from_actors(&mut self, bindings: &[SanctuaryHubActorBinding]) -> (usize, usize) {
        let mut npc_count = 0usize;
        let mut station_count = 0usize;
        for b in bindings {
            if !all_finite_v3(b.location_uu) {
                continue;
            }
            if let Some(station) = SanctuaryHubStationKind::from_actor_hint(&b.definition_hint)
                .or_else(|| SanctuaryHubStationKind::from_actor_hint(&b.actor_id))
            {
                if self.register_station_anchor(station, b.actor_id.clone(), b.location_uu) {
                    station_count += 1;
                }
                // Crazy Earl's Black Market doubles as Earl's NPC anchor.
                if station == SanctuaryHubStationKind::CrazyEarlBlackMarket
                    && self.register_npc_anchor(
                        SanctuaryHubNpcKind::CrazyEarl,
                        b.actor_id.clone(),
                        b.location_uu,
                    )
                {
                    npc_count += 1;
                }
                continue;
            }
            if let Some(npc) = SanctuaryHubNpcKind::from_actor_hint(&b.definition_hint)
                .or_else(|| SanctuaryHubNpcKind::from_actor_hint(&b.actor_id))
                && self.register_npc_anchor(npc, b.actor_id.clone(), b.location_uu)
            {
                npc_count += 1;
            }
        }
        (npc_count, station_count)
    }

    /// Lookup for a dynamically registered Sanctuary NPC anchor.
    pub fn npc_anchor(&self, kind: SanctuaryHubNpcKind) -> Option<&SanctuaryHubNpcAnchor> {
        self.npcs.get(&kind)
    }

    /// All registered Sanctuary hub stations in deterministic registration order.
    pub fn stations(&self) -> &[SanctuaryHubStationAnchor] {
        &self.stations
    }

    /// True when `station` is currently usable under the active [`SanctuaryPowerCorePhase`] and
    /// unlock flags (`UNVERIFIED` host stand-in mirroring cooked `Sanctuary_Dynamic.upk` sequences).
    pub fn is_station_usable(&self, station: SanctuaryHubStationKind) -> bool {
        match station {
            SanctuaryHubStationKind::GoldenChest
            | SanctuaryHubStationKind::SlotMachine
            | SanctuaryHubStationKind::MoxxiTipJar
            | SanctuaryHubStationKind::QuickChange
            | SanctuaryHubStationKind::FastTravel
            | SanctuaryHubStationKind::BountyBoard => true,
            SanctuaryHubStationKind::VaultBank
            | SanctuaryHubStationKind::CrazyEarlBlackMarket => matches!(
                self.power_core_phase,
                SanctuaryPowerCorePhase::ShieldOnline
                    | SanctuaryPowerCorePhase::ReplaceCoreSabotage
                    | SanctuaryPowerCorePhase::SanctuaryAirborne
            ),
            SanctuaryHubStationKind::ClaptrapsSecretStash => self.secret_stash_unlocked,
            SanctuaryHubStationKind::SanctuaryGate => {
                self.power_core_phase == SanctuaryPowerCorePhase::GateLocked
            }
            SanctuaryHubStationKind::PowerCoreSlot => matches!(
                self.power_core_phase,
                SanctuaryPowerCorePhase::PowerCoreNeeded
                    | SanctuaryPowerCorePhase::ReplaceCoreSabotage
            ),
        }
    }

    /// Computes slot-machine pull cost for `region_level` anchored at cooked
    /// [`SLOT_MACHINE_BASE_COST`] (`$463` at level 8 Sanctuary stage; `1.13^(level - 8)` scaling is
    /// an `UNVERIFIED` host stand-in).
    pub fn slot_machine_cost_for_level(region_level: u32) -> u32 {
        let lvl = region_level.clamp(1, 80);
        if lvl == 8 {
            return SLOT_MACHINE_BASE_COST;
        }
        let exp = (lvl as f64) - 8.0;
        let scaled = (f64::from(SLOT_MACHINE_BASE_COST) * pow_f64(ENCOUNTER_LEVEL_SCALE_BASE, exp))
            .max(10.0);
        round_half_even(scaled).clamp(10.0, f64::from(u32::MAX)) as u32
    }

    fn is_aimed_at(&self, eye: [f64; 3], rot: Rotator, target: [f64; 3]) -> Option<f64> {
        let dist = distance_v3(eye, target)?;
        if dist > self.interact_distance_uu {
            return None;
        }
        if dist <= 1.0e-6 {
            return Some(0.0);
        }
        let fwd = rotator_axes(rot)[0];
        if !all_finite_v3(fwd) {
            return None;
        }
        let cos_angle = ((target[0] - eye[0]) * fwd[0]
            + (target[1] - eye[1]) * fwd[1]
            + (target[2] - eye[2]) * fwd[2])
            / dist;
        (cos_angle.is_finite() && cos_angle >= GIVER_AIM_CONE_COS).then_some(dist)
    }

    /// Returns the contextual prompt for the nearest aimed-at Sanctuary hub NPC or interactive
    /// station within [`Self::interact_distance_uu`] (`UNVERIFIED` host stand-in).
    pub fn nearest_prompt(
        &self,
        eye: [f64; 3],
        rot: Rotator,
        missions: Option<&CampaignMissionRunner>,
        rpg: Option<&RockPaperGenocideState>,
    ) -> Option<SanctuaryHubPrompt> {
        let mut best: Option<SanctuaryHubPrompt> = None;

        for anchor in self.npcs.values() {
            let Some(dist) = self.is_aimed_at(eye, rot, anchor.location_uu) else {
                continue;
            };
            let primary_prompt = self.npc_prompt_label(anchor.kind, missions, rpg);
            let candidate = SanctuaryHubPrompt {
                target: SanctuaryHubTarget::Npc(anchor.kind),
                display_name: anchor.kind.display_name().to_string(),
                primary_prompt,
                secondary_prompt: None,
                usable: true,
                distance_uu: dist,
            };
            if best.as_ref().is_none_or(|b| dist < b.distance_uu) {
                best = Some(candidate);
            }
        }

        for station in &self.stations {
            let Some(dist) = self.is_aimed_at(eye, rot, station.location_uu) else {
                continue;
            };
            let usable = self.is_station_usable(station.kind);
            let (primary_prompt, secondary_prompt) = self.station_prompt_labels(station.kind, usable);
            let candidate = SanctuaryHubPrompt {
                target: SanctuaryHubTarget::Station {
                    kind: station.kind,
                    actor_id: station.actor_id.clone(),
                },
                display_name: station.kind.display_name().to_string(),
                primary_prompt,
                secondary_prompt,
                usable,
                distance_uu: dist,
            };
            if best.as_ref().is_none_or(|b| dist < b.distance_uu) {
                best = Some(candidate);
            }
        }

        best
    }

    fn npc_prompt_label(
        &self,
        npc: SanctuaryHubNpcKind,
        missions: Option<&CampaignMissionRunner>,
        rpg: Option<&RockPaperGenocideState>,
    ) -> String {
        if npc == SanctuaryHubNpcKind::Marcus
            && let Some(rpg_state) = rpg
            && !rpg_state.all_trials_complete()
        {
            return match rpg_state.active_stage() {
                SanctuaryFireMissionStage::NotStarted => "Accept Mission".to_string(),
                SanctuaryFireMissionStage::ReadyToTurnIn => "Turn In Mission".to_string(),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => {
                    format!("Talk to {} (Refill Range Ammo)", npc.display_name())
                }
                SanctuaryFireMissionStage::Complete => {
                    format!("Talk to {}", npc.display_name())
                }
            };
        }
        if let Some(runner) = missions {
            let key = npc.mission_giver_key();
            if runner.missions().iter().any(|m| {
                m.status == CampaignMissionStatus::ReadyToTurnIn
                    && campaign_map_matches(&m.turn_in_map, "Sanctuary_P")
                    && campaign_tag_matches(&m.turn_in_npc, key)
            }) {
                return format!("Turn In Mission ({})", npc.display_name());
            }
            if runner.missions().iter().any(|m| {
                m.status == CampaignMissionStatus::Available
                    && campaign_map_matches(&m.giver_map, "Sanctuary_P")
                    && campaign_tag_matches(&m.giver_npc, key)
            }) {
                return format!("Accept Mission ({})", npc.display_name());
            }
        }
        format!("Talk to {}", npc.display_name())
    }

    fn station_prompt_labels(
        &self,
        station: SanctuaryHubStationKind,
        usable: bool,
    ) -> (String, Option<String>) {
        if !usable {
            return (format!("{} (Locked)", station.display_name()), None);
        }
        match station {
            SanctuaryHubStationKind::GoldenChest => (
                format!("Open {} ({GOLDEN_CHEST_KEY_COST} Golden Key)", station.display_name()),
                None,
            ),
            SanctuaryHubStationKind::MoxxiTipJar => (
                format!("Tip ${MOXXI_TIP_PRIMARY_AMOUNT}"),
                Some(format!("Tip ${MOXXI_TIP_SECONDARY_AMOUNT}")),
            ),
            SanctuaryHubStationKind::SlotMachine => (
                format!("Play {} (${SLOT_MACHINE_BASE_COST})", station.display_name()),
                None,
            ),
            SanctuaryHubStationKind::PowerCoreSlot => (
                match self.power_core_phase {
                    SanctuaryPowerCorePhase::ReplaceCoreSabotage => {
                        "Replace Sanctuary Power Core".to_string()
                    }
                    _ => "Install Sanctuary Power Core".to_string(),
                },
                None,
            ),
            SanctuaryHubStationKind::SanctuaryGate => ("Request Gate Clearance".to_string(), None),
            _ => (format!("Use {}", station.display_name()), None),
        }
    }

    /// Routes interaction with a named Sanctuary NPC:
    /// 1. Turns in any `ReadyToTurnIn` Sanctuary mission on `missions` matching `npc`.
    /// 2. Accepts any `Available` Sanctuary mission on `missions` matching `npc`.
    /// 3. For Marcus during active `RockPaperGenocideState`, tops up borrowed range pistol ammo.
    /// 4. Falls back to neutral own-words hub greeting (`UNVERIFIED`; zero verbatim game dialogue).
    pub fn interact_npc(
        &mut self,
        npc: SanctuaryHubNpcKind,
        missions: Option<&mut CampaignMissionRunner>,
        rpg: Option<&mut RockPaperGenocideState>,
    ) -> SanctuaryHubInteractionOutcome {
        if let Some(runner) = missions {
            let key = npc.mission_giver_key();
            if let Some(turn_in_id) = runner
                .missions()
                .iter()
                .find(|m| {
                    m.status == CampaignMissionStatus::ReadyToTurnIn
                        && campaign_map_matches(&m.turn_in_map, "Sanctuary_P")
                        && campaign_tag_matches(&m.turn_in_npc, key)
                })
                .map(|m| m.id.clone())
                && let Some(payout) = runner.turn_in_mission(&turn_in_id)
            {
                self.bump_revision();
                return SanctuaryHubInteractionOutcome::NpcMissionTurnedIn { npc, payout };
            }
            if let Some(accept_id) = runner
                .missions()
                .iter()
                .find(|m| {
                    m.status == CampaignMissionStatus::Available
                        && campaign_map_matches(&m.giver_map, "Sanctuary_P")
                        && campaign_tag_matches(&m.giver_npc, key)
                })
                .map(|m| m.id.clone())
                && let Some(toast) = runner.accept_mission(&accept_id)
            {
                self.bump_revision();
                return SanctuaryHubInteractionOutcome::NpcMissionAccepted {
                    npc,
                    mission_id: accept_id,
                    toast,
                };
            }
        }

        let ammo_refill = if npc == SanctuaryHubNpcKind::Marcus {
            rpg.and_then(RockPaperGenocideState::request_marcus_ammo_refill)
        } else {
            None
        };
        let toast = if ammo_refill.is_some() {
            "Marcus: Magazine topped off for the firing range.".to_string()
        } else {
            npc.neutral_greeting_toast().to_string()
        };
        SanctuaryHubInteractionOutcome::NpcGreeting {
            npc,
            toast,
            ammo_refill,
        }
    }

    /// Handles tipping Moxxi's Sanctuary tip jar (`$100` primary or `$1000` secondary from cooked
    /// `MO_Ep5_MoxxiTipJar`), updating `STAT_PLAYER_AMOUNT_TIPPED_MOXXI` and firing idempotent
    /// milestones at `$10,000` and `$12,000` (`UNVERIFIED` in live game).
    pub fn tip_moxxi(&mut self, secondary_large_tip: bool, player_cash: &mut u32) -> MoxxiTipOutcome {
        let cost = if secondary_large_tip {
            MOXXI_TIP_SECONDARY_AMOUNT
        } else {
            MOXXI_TIP_PRIMARY_AMOUNT
        };
        if *player_cash < cost {
            return MoxxiTipOutcome {
                accepted: false,
                amount_paid: 0,
                cumulative_tipped: self.total_tipped_moxxi,
                reached_primary_milestone: false,
                reached_secondary_milestone: false,
                toast: format!("Not enough cash to tip ${cost}."),
            };
        }
        *player_cash -= cost;
        self.total_tipped_moxxi = self.total_tipped_moxxi.saturating_add(cost);
        let reached_primary =
            !self.moxxi_primary_milestone_claimed && self.total_tipped_moxxi >= MOXXI_TIP_MILESTONE_PRIMARY;
        if reached_primary {
            self.moxxi_primary_milestone_claimed = true;
        }
        let reached_secondary = !self.moxxi_secondary_milestone_claimed
            && self.total_tipped_moxxi >= MOXXI_TIP_MILESTONE_SECONDARY;
        if reached_secondary {
            self.moxxi_secondary_milestone_claimed = true;
        }
        self.bump_revision();
        let toast = if reached_secondary {
            format!(
                "Tipped ${cost} (Total ${}) — Moxxi secondary reward milestone reached!",
                self.total_tipped_moxxi
            )
        } else if reached_primary {
            format!(
                "Tipped ${cost} (Total ${}) — Moxxi primary reward milestone reached!",
                self.total_tipped_moxxi
            )
        } else {
            format!("Tipped ${cost} to Moxxi (Total ${}).", self.total_tipped_moxxi)
        };
        MoxxiTipOutcome {
            accepted: true,
            amount_paid: cost,
            cumulative_tipped: self.total_tipped_moxxi,
            reached_primary_milestone: reached_primary,
            reached_secondary_milestone: reached_secondary,
            toast,
        }
    }

    /// Attempts to open the Sanctuary Golden Chest (`GOLDEN_CHEST_KEY_COST = 1` Golden Key from
    /// cooked `InteractiveObj_TreasureChest_Golden`; `UNVERIFIED` in live game).
    pub fn open_golden_chest(&mut self, player_golden_keys: &mut u32) -> SanctuaryHubInteractionOutcome {
        if *player_golden_keys < GOLDEN_CHEST_KEY_COST {
            return SanctuaryHubInteractionOutcome::GoldenChestDenied {
                toast: "Golden Chest requires 1 Golden Key.".to_string(),
            };
        }
        *player_golden_keys -= GOLDEN_CHEST_KEY_COST;
        self.golden_chest_opens = self.golden_chest_opens.saturating_add(1);
        self.bump_revision();
        SanctuaryHubInteractionOutcome::GoldenChestOpened {
            keys_spent: GOLDEN_CHEST_KEY_COST,
            toast: format!(
                "Opened Golden Chest (-{GOLDEN_CHEST_KEY_COST} Golden Key; {} remaining).",
                *player_golden_keys
            ),
        }
    }

    /// Spins a Sanctuary slot machine (`gd_slotmachine.SlotMachine`, cooked base cost `$463`),
    /// deducting cash and rolling a deterministic reward via xorshift64* (`UNVERIFIED` stand-in).
    pub fn spin_slot_machine(
        &mut self,
        player_cash: &mut u32,
        region_level: u32,
    ) -> SlotMachineSpinOutcome {
        let cost = Self::slot_machine_cost_for_level(region_level);
        if *player_cash < cost {
            return SlotMachineSpinOutcome {
                accepted: false,
                cost_paid: 0,
                reward: SlotMachineReward::Miss,
                spin_count: self.slot_machine_spins,
                toast: format!("Slot Machine requires ${cost}."),
            };
        }
        *player_cash -= cost;
        self.slot_machine_spins = self.slot_machine_spins.saturating_add(1);
        let roll = next_unit_f32(&mut self.slot_rng_state);
        let reward = if roll < 0.38 {
            SlotMachineReward::Miss
        } else if roll < 0.66 {
            let payout = cost.saturating_mul(2);
            *player_cash = player_cash.saturating_add(payout);
            SlotMachineReward::CashPayout(payout)
        } else if roll < 0.80 {
            SlotMachineReward::EridiumBars(4)
        } else if roll < 0.92 {
            let tier = if roll > 0.89 { 3 } else { 2 };
            SlotMachineReward::WeaponDrop { rarity_tier: tier }
        } else {
            SlotMachineReward::LiveGrenade
        };
        self.bump_revision();
        let toast = match reward {
            SlotMachineReward::Miss => "Slot Machine: No prize this pull.".to_string(),
            SlotMachineReward::CashPayout(amt) => format!("Slot Machine: Cash payout +${amt}!"),
            SlotMachineReward::EridiumBars(bars) => format!("Slot Machine: Won {bars} Eridium!"),
            SlotMachineReward::WeaponDrop { rarity_tier } => {
                format!("Slot Machine: Weapon dispensed (tier {rarity_tier})!")
            }
            SlotMachineReward::LiveGrenade => "Slot Machine: Watch out — live grenade!".to_string(),
        };
        SlotMachineSpinOutcome {
            accepted: true,
            cost_paid: cost,
            reward,
            spin_count: self.slot_machine_spins,
            toast,
        }
    }

    /// Advances Sanctuary's gate or power-core state when interacting with `SanctuaryGate` or
    /// `PowerCoreSlot` (`UNVERIFIED` host stand-in).
    pub fn interact_power_core_or_gate(
        &mut self,
        station: SanctuaryHubStationKind,
    ) -> SanctuaryHubInteractionOutcome {
        let prev = self.power_core_phase;
        let next = match (station, prev) {
            (SanctuaryHubStationKind::SanctuaryGate, SanctuaryPowerCorePhase::GateLocked) => {
                Some(SanctuaryPowerCorePhase::PowerCoreNeeded)
            }
            (SanctuaryHubStationKind::PowerCoreSlot, SanctuaryPowerCorePhase::PowerCoreNeeded) => {
                Some(SanctuaryPowerCorePhase::ShieldOnline)
            }
            (
                SanctuaryHubStationKind::PowerCoreSlot,
                SanctuaryPowerCorePhase::ReplaceCoreSabotage,
            ) => Some(SanctuaryPowerCorePhase::SanctuaryAirborne),
            _ => None,
        };
        if let Some(current) = next {
            self.power_core_phase = current;
            self.bump_revision();
            SanctuaryHubInteractionOutcome::PowerCoreUpdated {
                previous: prev,
                current,
                toast: format!(
                    "Sanctuary state updated: gate={}, power_core={}",
                    current.gate_sequence_name(),
                    current.power_supply_sequence_name()
                ),
            }
        } else {
            SanctuaryHubInteractionOutcome::StationLocked {
                station,
                toast: format!("{} cannot be operated right now.", station.display_name()),
            }
        }
    }

    /// Routes interaction with any Sanctuary hub station (`UNVERIFIED` host stand-in).
    pub fn interact_station(
        &mut self,
        station: SanctuaryHubStationKind,
        secondary_action: bool,
        player_cash: &mut u32,
        player_golden_keys: &mut u32,
        region_level: u32,
    ) -> SanctuaryHubInteractionOutcome {
        if !self.is_station_usable(station) {
            return SanctuaryHubInteractionOutcome::StationLocked {
                station,
                toast: format!("{} is currently locked.", station.display_name()),
            };
        }
        match station {
            SanctuaryHubStationKind::GoldenChest => self.open_golden_chest(player_golden_keys),
            SanctuaryHubStationKind::MoxxiTipJar => {
                SanctuaryHubInteractionOutcome::MoxxiTipped(self.tip_moxxi(secondary_action, player_cash))
            }
            SanctuaryHubStationKind::SlotMachine => SanctuaryHubInteractionOutcome::SlotMachineSpun(
                self.spin_slot_machine(player_cash, region_level),
            ),
            SanctuaryHubStationKind::SanctuaryGate | SanctuaryHubStationKind::PowerCoreSlot => {
                self.interact_power_core_or_gate(station)
            }
            SanctuaryHubStationKind::VaultBank
            | SanctuaryHubStationKind::ClaptrapsSecretStash
            | SanctuaryHubStationKind::QuickChange
            | SanctuaryHubStationKind::FastTravel
            | SanctuaryHubStationKind::BountyBoard
            | SanctuaryHubStationKind::CrazyEarlBlackMarket => {
                SanctuaryHubInteractionOutcome::StationMenuRequested {
                    station,
                    toast: format!("Opened {}.", station.display_name()),
                }
            }
        }
    }

    /// Emits tactical map landmarks for every dynamically registered, usable Sanctuary station.
    pub fn map_landmarks(&self) -> Vec<MapLandmark> {
        self.stations
            .iter()
            .filter(|s| self.is_station_usable(s.kind))
            .map(|s| MapLandmarkView {
                label: s.kind.display_name().to_string(),
                kind: s.kind.map_landmark_kind().to_string(),
                position: v3_to_f32(s.location_uu),
            })
            .collect()
    }
}

// ------------------------------------------------------------------------------------------------ Unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::mission_log::ExtractedObjectiveDef;

    fn synthetic_mission_def() -> ExtractedMissionDef {
        ExtractedMissionDef {
            id: "SynthGroup.M_RangeDrill".to_string(),
            name: "Synthetic Range Drill".to_string(),
            summary: "Verify target calibration at the courtyard range.".to_string(),
            description: "Speak with the range officer, enter the lane, and clear the dummy."
                .to_string(),
            turn_in_description: Some("Report back to the range officer for payout.".to_string()),
            teaser: Some("Range drill open.".to_string()),
            level: 8,
            xp: 395,
            credits: 120,
            objectives: vec![
                ExtractedObjectiveDef {
                    name: "ObjGoRange".to_string(),
                    progress_message: "Step into calibration lane".to_string(),
                    count: 1,
                    optional: false,
                },
                ExtractedObjectiveDef {
                    name: "ObjHitDummy".to_string(),
                    progress_message: "Destroy range dummy".to_string(),
                    count: 1,
                    optional: false,
                },
            ],
        }
    }

    #[test]
    fn full_mission_lifecycle_views_landmarks_prompts_and_rewards() {
        let giver = [1000.0, 2000.0, 100.0];
        let range = [1800.0, 2000.0, 100.0];
        let mut mission = SanctuaryFireMissionState::new(Some(synthetic_mission_def()), giver, range, 200.0);
        mission.set_player_progression(8, 45);
        let rev0 = mission.revision();

        // 1. NotStarted: hidden from active Mission Log & HUD tracker; Marcus shows eligible landmark.
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::NotStarted);
        let log0 = mission.to_mission_log_view();
        assert!(log0.tracked_missions.is_empty());
        assert_eq!(log0.player_level, 8);
        assert_eq!(log0.xp_percent, 45);
        assert!(mission.to_hud_tracker().is_none());
        let lm0 = mission.map_landmarks();
        assert_eq!(lm0.len(), 1);
        assert_eq!(lm0[0].kind, "eligible");
        assert_eq!(lm0[0].position, [1000.0, 2000.0, 100.0]);

        // Aim checks: out of range (> 350 uu) returns None.
        let far_eye = [600.0, 2000.0, 100.0]; // 400 uu away along -X
        assert_eq!(mission.aim_prompt(far_eye, Rotator::default()), None);
        assert_eq!(mission.try_interact(far_eye, Rotator::default()), None);

        // Aim checks: in range (200 uu away) but looking 180 deg away returns None.
        let near_eye = [800.0, 2000.0, 100.0]; // +X points directly at giver
        let away_rot = Rotator::new(0, 32768, 0);
        assert_eq!(mission.aim_prompt(near_eye, away_rot), None);
        assert_eq!(mission.try_interact(near_eye, away_rot), None);

        // Aim checks: in range and facing +X (toward giver) shows "Accept Mission".
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Accept Mission")
        );

        // 2. Accept: NotStarted -> GoToRange.
        let accept = mission
            .try_interact(near_eye, Rotator::default())
            .expect("accept interaction must succeed");
        assert!(accept.accepted);
        assert!(!accept.completed);
        assert_eq!(accept.reward_xp, 0);
        assert_eq!(accept.reward_credits, 0);
        assert!(accept.reward_drop_pos.is_none());
        assert!(accept.status_toast.contains("Synthetic Range Drill"));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::GoToRange);
        assert!(mission.revision() > rev0);

        // Active prompt at Marcus during GoToRange is "Talk to Marcus".
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Talk to Marcus")
        );
        let reminder = mission
            .try_interact(near_eye, Rotator::default())
            .expect("talking mid-mission returns reminder");
        assert!(!reminder.accepted && !reminder.completed);

        // HUD tracker & Map landmark during GoToRange.
        let hud1 = mission.to_hud_tracker().expect("HUD tracker active");
        assert_eq!(hud1.mission, "Synthetic Range Drill");
        assert!(!hud1.turn_in);
        assert_eq!(hud1.lines.len(), 1);
        assert_eq!(hud1.lines[0].text, "Step into calibration lane");
        assert!(!hud1.lines[0].complete);

        let lm1 = mission.map_landmarks();
        assert_eq!(lm1.len(), 1);
        assert_eq!(lm1[0].kind, "objective");
        assert_eq!(lm1[0].position, [1800.0, 2000.0, 100.0]);

        // 3. Enter range zone: outside does not advance; inside transitions GoToRange -> KillTargetWithFire.
        assert!(!mission.on_player_position([1500.0, 2000.0, 100.0]));
        assert!(!mission.on_player_position([f64::NAN, 2000.0, 100.0]));
        let rev1 = mission.revision();
        assert!(mission.on_player_position([1700.0, 2000.0, 100.0]));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.revision() > rev1);

        let hud2 = mission.to_hud_tracker().expect("HUD tracker active");
        assert_eq!(hud2.lines.len(), 3); // GoToRange done + KillTarget + optional fire bonus hint
        assert!(hud2.lines[0].complete);
        assert!(!hud2.lines[1].complete);
        assert!(hud2.lines[2].optional);

        // 4. Kill target with fire: KillTargetWithFire -> ReadyToTurnIn.
        let rev2 = mission.revision();
        assert!(mission.on_range_target_killed(true));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(mission.fire_bonus_achieved());
        assert!(mission.revision() > rev2);

        let hud3 = mission.to_hud_tracker().expect("HUD tracker turn-in");
        assert!(hud3.turn_in);
        assert!(hud3.lines.iter().all(|l| l.complete));

        let lm3 = mission.map_landmarks();
        assert_eq!(lm3.len(), 1);
        assert_eq!(lm3[0].kind, "turnin");
        assert_eq!(lm3[0].position, [1000.0, 2000.0, 100.0]);

        let log3 = mission.to_mission_log_view();
        assert_eq!(
            log3.active_mission_summary,
            "Report back to the range officer for payout."
        );
        assert_eq!(log3.tracked_missions.len(), 1);
        assert!(!log3.tracked_missions[0].completed);
        assert!(log3.tracked_missions[0].tracked);
        assert_eq!(log3.active_mission_reward_xp, 395);
        assert_eq!(log3.active_mission_reward_credits, 120);

        // 5. Turn in at Marcus: ReadyToTurnIn -> Complete with XP, credits, and reward drop pos.
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Turn In Mission")
        );
        let rev3 = mission.revision();
        let turn_in = mission
            .try_interact(near_eye, Rotator::default())
            .expect("turn-in must succeed");
        assert!(!turn_in.accepted);
        assert!(turn_in.completed);
        assert_eq!(turn_in.reward_xp, 395);
        assert_eq!(turn_in.reward_credits, 120);
        let drop_pos = turn_in.reward_drop_pos.expect("reward drop pos must exist");
        assert!(all_finite_v3(drop_pos));
        assert!(drop_pos[0] < giver[0] && drop_pos[0] > near_eye[0]);
        assert!(turn_in.status_toast.contains("+395 XP"));
        assert!(turn_in.status_toast.contains("+$120"));
        assert!(turn_in.status_toast.contains("[Incendiary Bonus]"));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::Complete);
        assert!(mission.revision() > rev3);

        // 6. Complete: no prompt, no interact, no HUD tracker, no map landmarks, completed Mission Log entry.
        assert_eq!(mission.aim_prompt(near_eye, Rotator::default()), None);
        assert_eq!(mission.try_interact(near_eye, Rotator::default()), None);
        assert!(mission.to_hud_tracker().is_none());
        assert!(mission.map_landmarks().is_empty());
        let log4 = mission.to_mission_log_view();
        assert_eq!(log4.tracked_missions.len(), 1);
        assert!(log4.tracked_missions[0].completed);
        assert!(!log4.tracked_missions[0].tracked);
    }

    #[test]
    fn fallback_labels_and_require_fire_gating_and_force_stage() {
        let mut mission = SanctuaryFireMissionState::from_definition(None)
            .with_giver_location([100.0, 0.0, 0.0])
            .with_range_zone([400.0, 0.0, 0.0], 150.0);
        assert_eq!(mission.mission_title(), FALLBACK_MISSION_TITLE);
        assert_eq!(mission.mission_level(), 1);
        assert_eq!(mission.reward_xp(), 0);
        assert!(!mission.require_fire);

        // Default require_fire = false allows non-elemental kills so Maya cannot softlock.
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(false));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!mission.fire_bonus_achieved());

        // When require_fire = true, non-fire kills do not advance; fire kills do.
        mission.set_require_fire(true);
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(!mission.on_range_target_killed(false));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(true));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(mission.fire_bonus_achieved());

        // Untracking hides the HUD tracker without losing stage.
        mission.set_tracked(false);
        assert!(mission.to_hud_tracker().is_none());
        mission.set_tracked(true);
        assert!(mission.to_hud_tracker().is_some());
    }

    #[test]
    fn range_combatants_damage_kill_loot_drop_and_pawn_snapshots() {
        let target_loc = [1850.0, 2050.0, 100.0];
        let mut combat = SanctuaryRangeCombatState::new(target_loc);
        assert_eq!(combat.combatants().len(), 1);
        assert_eq!(combat.combatants()[0].id, RANGE_TARGET_DUMMY_ID);
        assert_eq!(combat.combatants()[0].health_fraction(), 1.0);

        let snaps0 = combat.to_pawn_snapshots();
        assert_eq!(snaps0.len(), 1);
        assert_eq!(snaps0[0].actor.path, RANGE_TARGET_DUMMY_ID);
        assert_eq!(snaps0[0].role, PawnRole::Enemy);
        assert_eq!(snaps0[0].pose_state, PawnPoseState::Alive);
        assert_eq!(snaps0[0].visible, Some(true));

        // Partial damage lowers HP without killing.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 50.0, false).is_none());
        assert!((combat.combatants()[0].hp - 70.0).abs() < 1.0e-6);
        assert!(combat.combatants()[0].alive);

        // Non-finite / non-positive damage ignored safely.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, f64::NAN, true).is_none());
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, -25.0, true).is_none());
        assert!((combat.combatants()[0].hp - 70.0).abs() < 1.0e-6);

        // Lethal fire damage kills dummy and emits loot-drop event once.
        let kill = combat
            .apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 90.0, true)
            .expect("lethal damage must emit RangeKillEvent");
        assert_eq!(kill.path, RANGE_TARGET_DUMMY_ID);
        assert_eq!(kill.name, RANGE_TARGET_DUMMY_NAME);
        assert_eq!(kill.location, target_loc);
        assert!(kill.was_fire);
        assert!(kill.spawn_loot_drop);
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].health_fraction(), 0.0);

        // Further damage on dead combatant produces no duplicate kill.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 50.0, true).is_none());

        // Snapshot updates cleanly to Dead and hidden.
        let snaps1 = combat.to_pawn_snapshots();
        assert_eq!(snaps1[0].pose_state, PawnPoseState::Dead);
        assert_eq!(snaps1[0].visible, Some(false));
        let health_tbl = combat.pawn_health_table();
        assert_eq!(health_tbl[0].0, RANGE_TARGET_DUMMY_ID);
        assert_eq!(health_tbl[0].1, 0.0);
        assert_eq!(health_tbl[0].2, DEFAULT_RANGE_DUMMY_HP as f32);
    }

    #[test]
    fn hostile_skirmisher_cadence_facing_suppression_cap_and_nan_sanitization() {
        let mut combat = SanctuaryRangeCombatState::empty();
        // Inject dirty NaN/Inf combatant fields and verify sanitization.
        assert!(combat.spawn_combatant(SanctuaryRangeCombatant {
            id: RANGE_SKIRMISHER_ID.to_string(),
            name: RANGE_SKIRMISHER_NAME.to_string(),
            location: [f64::NAN, f64::INFINITY, 0.0],
            yaw_rad: f32::NAN,
            hp: f64::NAN,
            max_hp: -10.0,
            alive: true,
            hostile: true,
            attack_cooldown_sec: 0.4,
            attack_interval_sec: 0.5,
            attack_damage: 22.0,
            attack_range_uu: 500.0,
            loot_dropped: false,
            ai_behavior: EnemyAiBehavior::StationaryDummy,
            ..SanctuaryRangeCombatant::new_hostile_skirmisher(DEFAULT_RANGE_CENTER)
        }));
        let s = &combat.combatants()[0];
        assert_eq!(s.location, DEFAULT_RANGE_CENTER);
        assert_eq!(s.max_hp, DEFAULT_RANGE_SKIRMISHER_HP);
        assert_eq!(s.hp, DEFAULT_RANGE_SKIRMISHER_HP);
        assert!(s.yaw_rad.is_finite());

        // Out-of-range player suppresses attacks while still facing player.
        let far_player = [DEFAULT_RANGE_CENTER[0] + 1000.0, DEFAULT_RANGE_CENTER[1], 0.0];
        assert!(combat.step(0.25, far_player, true).is_empty());
        assert!(combat.step(0.25, far_player, true).is_empty());

        // Dead player suppresses attacks even in range.
        let near_player = [DEFAULT_RANGE_CENTER[0], DEFAULT_RANGE_CENTER[1] + 200.0, 0.0];
        assert!(combat.step(0.25, near_player, false).is_empty());
        assert!(combat.step(0.25, near_player, false).is_empty());

        // Non-finite dt / player_loc are ignored cleanly.
        assert!(combat.step(f32::NAN, near_player, true).is_empty());
        assert!(combat.step(-0.1, near_player, true).is_empty());
        assert!(combat.step(0.2, [f64::INFINITY, 0.0, 0.0], true).is_empty());

        // Alive player in range (+Y from skirmisher): faces +PI/2 and fires after cooldown expires.
        assert!(combat.step(0.2, near_player, true).is_empty());
        let expected_yaw = std::f32::consts::FRAC_PI_2;
        assert!((combat.combatants()[0].yaw_rad - expected_yaw).abs() < 1.0e-4);
        let hits = combat.step(0.25, near_player, true);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_id, RANGE_SKIRMISHER_ID);
        assert_eq!(hits[0].damage, 22.0);
        assert!(hits[0].damage.is_finite() && hits[0].damage > 0.0);

        // Enforce strict MAX_SANCTUARY_RANGE_COMBATANTS cap.
        for i in 1..MAX_SANCTUARY_RANGE_COMBATANTS {
            assert!(combat.spawn_combatant(SanctuaryRangeCombatant {
                id: format!("SanctuarySlice.Extra_{i}"),
                ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            }));
        }
        assert_eq!(combat.combatants().len(), MAX_SANCTUARY_RANGE_COMBATANTS);
        assert!(!combat.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.Overflow".to_string(),
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
    }

    #[test]
    fn review_regressions_require_fire_force_stage_and_health_table_f32_clamping() {
        let mut mission = SanctuaryFireMissionState::from_definition(Some(synthetic_mission_def()));
        assert!(!mission.require_fire());
        let rev0 = mission.revision();
        mission.set_require_fire(true);
        assert!(mission.require_fire());
        assert!(mission.revision() > rev0);

        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(true));
        assert!(mission.fire_bonus_achieved());
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(!mission.fire_bonus_achieved());

        let dead = SanctuaryRangeCombatant {
            alive: false,
            hp: 50.0,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }
        .sanitized();
        assert!(!dead.alive);
        assert_eq!(dead.hp, 0.0);

        let mut extreme = SanctuaryRangeCombatState::empty();
        assert!(extreme.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.HugeHp".to_string(),
            max_hp: f64::MAX,
            hp: f64::MAX,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
        assert!(extreme.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.TinyHp".to_string(),
            max_hp: 1.0e-300,
            hp: 1.0e-300,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
        let tbl = extreme.pawn_health_table();
        assert_eq!(tbl.len(), 2);
        assert!(tbl[0].1.is_finite() && tbl[0].2.is_finite() && tbl[0].2 == 1.0);
        assert!(tbl[1].1.is_finite() && tbl[1].2.is_finite() && tbl[1].2 == 1.0);
    }

    #[test]
    fn shield_absorption_overflow_break_flag_and_recharge_delay_rate() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let target = SanctuaryRangeCombatant::new_target_dummy([100.0, 0.0, 0.0])
            .with_shield(80.0)
            .with_shield_recharge(1.0, 40.0);
        assert!(combat.spawn_combatant(target));
        assert_eq!(combat.combatants()[0].shield_fraction(), 1.0);

        // Partial Kinetic hit (30 dmg): absorbed fully by shield, HP untouched, shield_broken = false.
        let ev1 = combat
            .apply_damage(RANGE_TARGET_DUMMY_ID, 30.0)
            .expect("kinetic hit must return CombatDamageEvent");
        assert_eq!(ev1.element, DamageElement::Kinetic);
        assert!(!ev1.shield_broken);
        assert!(!ev1.killed);
        assert!(!ev1.is_critical);
        assert!(!ev1.is_dot);
        assert!((ev1.amount - 30.0).abs() < 1.0e-4);
        assert!((combat.combatants()[0].shield - 50.0).abs() < 1.0e-6);
        assert!((combat.combatants()[0].hp - DEFAULT_RANGE_DUMMY_HP).abs() < 1.0e-6);

        // Wait 0.75 s (< 1.0 s delay): shield must NOT recharge yet.
        for _ in 0..3 {
            combat.step(0.25, [0.0, 0.0, 0.0], true);
        }
        assert!((combat.combatants()[0].shield - 50.0).abs() < 1.0e-6);

        // Wait 0.50 s more (0.25 s finishes delay, 0.25 s recharges at 40/s = +10 shield -> 60).
        combat.step(0.25, [0.0, 0.0, 0.0], true);
        combat.step(0.25, [0.0, 0.0, 0.0], true);
        assert!((combat.combatants()[0].shield - 60.0).abs() < 1.0e-4);

        // Overflow hit: 80 Kinetic breaks 60 shield and spills 20 into HP -> HP = 100, shield_broken = true.
        let ev2 = combat
            .apply_damage(RANGE_TARGET_DUMMY_ID, 80.0)
            .expect("overflow hit must succeed");
        assert!(ev2.shield_broken);
        assert!(!ev2.killed);
        assert!((ev2.amount - 80.0).abs() < 1.0e-4);
        assert_eq!(combat.combatants()[0].shield, 0.0);
        assert!((combat.combatants()[0].hp - (DEFAULT_RANGE_DUMMY_HP - 20.0)).abs() < 1.0e-6);

        // After delay expires again, shield recharges smoothly and clamps at max_shield (80).
        for _ in 0..16 {
            combat.step(0.25, [0.0, 0.0, 0.0], true);
        }
        assert!((combat.combatants()[0].shield - 80.0).abs() < 1.0e-4);
    }

    #[test]
    fn elemental_effectiveness_and_slag_amplification() {
        // Card element parser & color palette sanity.
        assert_eq!(DamageElement::from_card_element(None), DamageElement::Kinetic);
        assert_eq!(
            DamageElement::from_card_element(Some("Incendiary")),
            DamageElement::Fire
        );
        assert_eq!(
            DamageElement::from_card_element(Some("SHOCK")),
            DamageElement::Shock
        );
        assert_eq!(
            DamageElement::from_card_element(Some("Corrosive")),
            DamageElement::Corrosive
        );
        assert_eq!(
            DamageElement::from_card_element(Some("Explosive")),
            DamageElement::Explosive
        );
        assert_eq!(
            DamageElement::from_card_element(Some("Slag")),
            DamageElement::Slag
        );
        for elem in [
            DamageElement::Kinetic,
            DamageElement::Fire,
            DamageElement::Shock,
            DamageElement::Corrosive,
            DamageElement::Explosive,
            DamageElement::Slag,
        ] {
            let rgb = elem.color_rgb();
            assert!(rgb.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c)));
        }

        // 1. Fire vs Flesh = 1.5x (20 -> 30).
        let mut combat = SanctuaryRangeCombatState::empty();
        let mut flesh = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Flesh);
        flesh.id = "Synth.Flesh".to_string();
        flesh.hp = 200.0;
        flesh.max_hp = 200.0;
        assert!(combat.spawn_combatant(flesh));

        let ev_fire_flesh = combat
            .apply_elemental_damage("Synth.Flesh", 20.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("fire vs flesh");
        assert!((ev_fire_flesh.amount - 30.0).abs() < 1.0e-4);
        assert!((combat.combatants()[0].hp - 170.0).abs() < 1.0e-6);

        // 2. Shock vs Shield = 2.0x; Fire vs Shield = 0.75x; Explosive vs Shield = 0.8x.
        let mut shielded = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_shield(200.0)
            .with_armor(EnemyArmorKind::Shielded);
        shielded.id = "Synth.Shielded".to_string();
        shielded.hp = 200.0;
        shielded.max_hp = 200.0;
        assert!(combat.spawn_combatant(shielded));

        let ev_shock_shield = combat
            .apply_elemental_damage("Synth.Shielded", 25.0, DamageElement::Shock, false, 0.0, 0.0, None)
            .expect("shock vs shield");
        assert!((ev_shock_shield.amount - 50.0).abs() < 1.0e-4);
        let ev_fire_shield = combat
            .apply_elemental_damage("Synth.Shielded", 40.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("fire vs shield");
        assert!((ev_fire_shield.amount - 30.0).abs() < 1.0e-4);
        let ev_exp_shield = combat
            .apply_elemental_damage(
                "Synth.Shielded",
                25.0,
                DamageElement::Explosive,
                false,
                0.0,
                0.0,
                None,
            )
            .expect("explosive vs shield");
        assert!((ev_exp_shield.amount - 20.0).abs() < 1.0e-4);
        let shield_rem = combat
            .combatants()
            .iter()
            .find(|c| c.id == "Synth.Shielded")
            .unwrap()
            .shield;
        assert!((shield_rem - 100.0).abs() < 1.0e-5);

        // 3. Corrosive vs Armor = 1.5x; Fire vs Armor = 0.75x.
        let mut armored = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Armored);
        armored.id = "Synth.Armored".to_string();
        armored.hp = 200.0;
        armored.max_hp = 200.0;
        assert!(combat.spawn_combatant(armored));

        let ev_corr_armor = combat
            .apply_elemental_damage(
                "Synth.Armored",
                20.0,
                DamageElement::Corrosive,
                false,
                0.0,
                0.0,
                None,
            )
            .expect("corrosive vs armor");
        assert!((ev_corr_armor.amount - 30.0).abs() < 1.0e-4);
        let ev_fire_armor = combat
            .apply_elemental_damage("Synth.Armored", 40.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("fire vs armor");
        assert!((ev_fire_armor.amount - 30.0).abs() < 1.0e-4);

        // 4. Slag applies debuff without self-amplifying, then amplifies subsequent Kinetic (2x)
        //    and Fire vs Flesh (2x * 1.5x = 3x).
        let ev_slag = combat
            .apply_elemental_damage("Synth.Flesh", 10.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("slag hit");
        assert!((ev_slag.amount - 10.0).abs() < 1.0e-4);
        assert!(combat.combatants()[0].is_slagged());

        let ev_slag_again = combat
            .apply_elemental_damage("Synth.Flesh", 10.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("second slag hit does not self-amp");
        assert!((ev_slag_again.amount - 10.0).abs() < 1.0e-4);

        let ev_kin_slagged = combat
            .apply_elemental_damage("Synth.Flesh", 15.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("slagged kinetic hit");
        assert!((ev_kin_slagged.amount - 30.0).abs() < 1.0e-4);

        let ev_fire_slagged = combat
            .apply_elemental_damage("Synth.Flesh", 10.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("slagged fire vs flesh");
        assert!((ev_fire_slagged.amount - 30.0).abs() < 1.0e-4);
    }

    #[test]
    fn elemental_dots_tick_periodically_kill_cleanly_and_clamp_non_finite_inputs() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let mut target = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Flesh);
        target.hp = 60.0;
        target.max_hp = 60.0;
        assert!(combat.spawn_combatant(target));

        // Non-finite / negative damage and non-finite DoT DPS must be ignored / clamped safely.
        assert!(
            combat
                .apply_elemental_damage(
                    RANGE_TARGET_DUMMY_ID,
                    f64::NAN,
                    DamageElement::Fire,
                    false,
                    30.0,
                    1.0,
                    None,
                )
                .is_none()
        );
        assert!(
            combat
                .apply_elemental_damage(
                    RANGE_TARGET_DUMMY_ID,
                    f64::INFINITY,
                    DamageElement::Fire,
                    false,
                    30.0,
                    1.0,
                    None,
                )
                .is_none()
        );
        // Valid direct hit with NaN status_dps must not poison burn_dot.
        let _ = combat
            .apply_elemental_damage(
                RANGE_TARGET_DUMMY_ID,
                10.0,
                DamageElement::Fire,
                false,
                f64::NAN,
                1.0,
                None,
            )
            .expect("direct hit succeeds even with NaN status_dps");
        assert!(!combat.combatants()[0].is_burning());
        // Fire vs Flesh: 10 * 1.5 = 15 -> 45 HP remaining.
        assert!((combat.combatants()[0].hp - 45.0).abs() < 1.0e-5);

        // Apply Burn DoT (30 DPS, 100% chance) with 10 raw direct Fire dmg (15 HP -> 30 HP left).
        let _ = combat
            .apply_elemental_damage(
                RANGE_TARGET_DUMMY_ID,
                10.0,
                DamageElement::Fire,
                false,
                30.0,
                1.0,
                None,
            )
            .expect("burn application");
        assert!(combat.combatants()[0].is_burning());
        assert!((combat.combatants()[0].hp - 30.0).abs() < 1.0e-5);

        // Step 0.20 s (< 0.333 s): no DoT tick yet.
        combat.step(0.20, [0.0, 0.0, 0.0], true);
        assert!((combat.combatants()[0].hp - 30.0).abs() < 1.0e-5);

        // Step 0.15 s (total 0.35 s >= 0.333 s): 1 Burn tick deals 30 * 0.333 * 1.5 = 14.985 dmg!
        combat.step(0.15, [0.0, 0.0, 0.0], true);
        let expected_tick = 30.0 * f64::from(DOT_TICK_INTERVAL_SEC) * 1.5;
        assert!((combat.combatants()[0].hp - (30.0 - expected_tick)).abs() < 1.0e-4);
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.is_dot && e.element == DamageElement::Fire && !e.killed)
        );

        // Step enough ticks for Burn DoT to finish the target off cleanly.
        for _ in 0..8 {
            combat.step(0.15, [0.0, 0.0, 0.0], true);
        }
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].hp, 0.0);
        assert!(!combat.combatants()[0].is_burning());
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.is_dot && e.killed && e.element == DamageElement::Fire)
        );
        let kills = combat.drain_kill_events();
        assert_eq!(kills.len(), 1);
        assert_eq!(kills[0].path, RANGE_TARGET_DUMMY_ID);
        assert!(kills[0].was_fire);
        assert!(kills[0].spawn_loot_drop);

        // Verify Electrocute and Corrode DoTs also tick periodically on alive targets.
        let mut multi = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_armor(EnemyArmorKind::Armored);
        multi.id = "Synth.MultiDot".to_string();
        multi.hp = 500.0;
        multi.max_hp = 500.0;
        assert!(combat.spawn_combatant(multi));
        let _ = combat.apply_elemental_damage(
            "Synth.MultiDot",
            10.0,
            DamageElement::Shock,
            false,
            24.0,
            1.0,
            None,
        );
        let _ = combat.apply_elemental_damage(
            "Synth.MultiDot",
            10.0,
            DamageElement::Corrosive,
            false,
            24.0,
            1.0,
            None,
        );
        combat.step(0.20, [0.0, 0.0, 0.0], true);
        combat.step(0.20, [0.0, 0.0, 0.0], true);
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.target_id == "Synth.MultiDot" && e.is_dot && e.element == DamageElement::Shock)
        );
        assert!(
            combat
                .recent_damage_events()
                .iter()
                .any(|e| e.target_id == "Synth.MultiDot" && e.is_dot && e.element == DamageElement::Corrosive)
        );
    }

    #[test]
    fn headshot_detection_crit_multiplier_and_stagger_pauses_attack_cooldown() {
        let loc = [300.0, 0.0, 100.0];
        let mut skirm = SanctuaryRangeCombatant::new_hostile_skirmisher(loc)
            .with_ai_behavior(EnemyAiBehavior::StationaryDummy);
        skirm.attack_interval_sec = 0.40;
        skirm.attack_cooldown_sec = 0.10;
        skirm.attack_damage = 25.0;

        // Capsule centered at Z=100, half_height=82 -> top=182, head_min=141 (top 25%).
        let head_hit = [300.0, 0.0, 165.0];
        let torso_hit = [300.0, 0.0, 110.0];
        let far_hit = [450.0, 0.0, 165.0];
        let nan_hit = [f64::NAN, 0.0, 165.0];
        assert!(is_headshot_hit(&skirm, head_hit));
        assert!(!is_headshot_hit(&skirm, torso_hit));
        assert!(!is_headshot_hit(&skirm, far_hit));
        assert!(!is_headshot_hit(&skirm, nan_hit));

        let mut combat = SanctuaryRangeCombatState::empty();
        assert!(combat.spawn_combatant(skirm));

        // Torso hit (is_critical = false) deals 1x damage and does not stagger.
        let body_ev = combat
            .apply_elemental_damage(
                RANGE_SKIRMISHER_ID,
                20.0,
                DamageElement::Kinetic,
                false,
                0.0,
                0.0,
                Some(torso_hit),
            )
            .expect("body hit");
        assert!(!body_ev.is_critical);
        assert!((body_ev.amount - 20.0).abs() < 1.0e-4);
        assert!(!combat.combatants()[0].is_staggered());

        // Headshot auto-detected via hit_world_pos deals 2x damage (40) and triggers 0.22 s stagger!
        let head_ev = combat
            .apply_elemental_damage(
                RANGE_SKIRMISHER_ID,
                20.0,
                DamageElement::Kinetic,
                false,
                0.0,
                0.0,
                Some(head_hit),
            )
            .expect("headshot hit");
        assert!(head_ev.is_critical);
        assert!((head_ev.amount - 40.0).abs() < 1.0e-4);
        assert!(combat.combatants()[0].is_staggered());
        assert!((combat.combatants()[0].stagger_sec - DEFAULT_HEADSHOT_STAGGER_SEC).abs() < 1.0e-5);

        // Cooldown is 0.10 s, but enemy is staggered for 0.22 s: stepping 0.15 s must NOT fire!
        let player_loc = [0.0, 0.0, 100.0];
        let attacks_during_stagger = combat.step(0.15, player_loc, true);
        assert!(attacks_during_stagger.is_empty());
        assert!((combat.combatants()[0].attack_cooldown_sec - 0.10).abs() < 1.0e-5);

        // Step 0.10 s finishes the remaining 0.07 s stagger (still paused on the step stagger finishes).
        let attacks_end_stagger = combat.step(0.10, player_loc, true);
        assert!(attacks_end_stagger.is_empty());
        assert!(!combat.combatants()[0].is_staggered());

        // Next 0.15 s step: no longer staggered, cooldown (0.10 s) expires and enemy fires!
        let attacks_after = combat.step(0.15, player_loc, true);
        assert_eq!(attacks_after.len(), 1);
        assert_eq!(attacks_after[0].damage, 25.0);
    }

    #[test]
    fn bounded_locomotion_phaselock_pause_health_bars_and_event_decay_cap() {
        fn assert_send_clone_eq<T: Send + Clone + PartialEq>() {}
        assert_send_clone_eq::<CombatDamageEvent>();
        assert_send_clone_eq::<EnemyHealthBarSnapshot>();

        let mut combat = SanctuaryRangeCombatState::empty();

        // 1. Default dummy is StationaryDummy; default skirmisher is SkirmisherStrafe.
        let dummy = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0]);
        assert_eq!(dummy.ai_behavior, EnemyAiBehavior::StationaryDummy);
        let skirm = SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 0.0, 100.0])
            .with_tether_radius(60.0)
            .with_move_speed(150.0)
            .with_shield(50.0)
            .with_level(11);
        assert_eq!(skirm.ai_behavior, EnemyAiBehavior::SkirmisherStrafe);

        let mut rusher = SanctuaryRangeCombatant::new_hostile_skirmisher([400.0, 200.0, 100.0])
            .with_ai_behavior(EnemyAiBehavior::RusherChase)
            .with_tether_radius(75.0)
            .with_move_speed(200.0);
        rusher.id = "SanctuarySlice.Rusher".to_string();
        rusher.name = "Range Rusher".to_string();

        assert!(combat.spawn_combatant(skirm));
        assert!(combat.spawn_combatant(rusher));

        let player_loc = [0.0, 0.0, 100.0];
        for _ in 0..20 {
            combat.step(0.10, player_loc, true);
            for c in combat.combatants() {
                let dx = c.location[0] - c.spawn_location[0];
                let dy = c.location[1] - c.spawn_location[1];
                let dist = sqrt_f64(dx * dx + dy * dy);
                assert!(
                    dist <= c.tether_radius_uu + 1.0e-6,
                    "{} escaped tether: dist={} > {}",
                    c.id,
                    dist,
                    c.tether_radius_uu
                );
            }
        }
        // Skirmisher strafed off spawn; Rusher closed toward player up to its tether cap.
        let skirm_after = &combat.combatants()[0];
        assert!((skirm_after.location[1] - skirm_after.spawn_location[1]).abs() > 1.0);
        let rusher_after = &combat.combatants()[1];
        assert!(rusher_after.location[0] < rusher_after.spawn_location[0] - 20.0);

        // 2. Phaselock pauses locomotion & hostile attacks completely.
        assert!(combat.set_phaselocked(RANGE_SKIRMISHER_ID, true));
        let locked_pos = combat.combatants()[0].location;
        let locked_cd = combat.combatants()[0].attack_cooldown_sec;
        for _ in 0..5 {
            let atks = combat.step(0.15, player_loc, true);
            assert!(atks.iter().all(|a| a.source_id != RANGE_SKIRMISHER_ID));
        }
        assert_eq!(combat.combatants()[0].location, locked_pos);
        assert_eq!(combat.combatants()[0].attack_cooldown_sec, locked_cd);

        // 3. Apply Burn + Slag to skirmisher and verify EnemyHealthBarSnapshot contents.
        let _ = combat.apply_elemental_damage(
            RANGE_SKIRMISHER_ID,
            10.0,
            DamageElement::Slag,
            false,
            0.0,
            1.0,
            None,
        );
        let _ = combat.apply_elemental_damage(
            RANGE_SKIRMISHER_ID,
            10.0,
            DamageElement::Fire,
            false,
            15.0,
            1.0,
            None,
        );
        let bars = combat.enemy_health_bars();
        assert_eq!(bars.len(), 2);
        let skirm_bar = bars
            .iter()
            .find(|b| b.actor_id == RANGE_SKIRMISHER_ID)
            .expect("skirmisher bar");
        assert_eq!(skirm_bar.display_name, RANGE_SKIRMISHER_NAME);
        assert_eq!(skirm_bar.level, 11);
        assert!(skirm_bar.has_shield);
        assert!(skirm_bar.shield_frac < 1.0);
        assert!(skirm_bar.slagged);
        assert!(skirm_bar.burning);
        assert!(!skirm_bar.electrocuted);
        assert!(!skirm_bar.corroding);
        assert!(skirm_bar.phaselocked);
        assert!(skirm_bar.world_head_pos[2] > locked_pos[2] as f32 + 80.0);

        // 4. Killing rusher removes it from enemy_health_bars() and stops its locomotion.
        let _ = combat.apply_damage("SanctuarySlice.Rusher", 10_000.0);
        let dead_pos = combat.combatants()[1].location;
        combat.step(0.20, player_loc, true);
        assert_eq!(combat.combatants()[1].location, dead_pos);
        assert_eq!(combat.enemy_health_bars().len(), 1);

        // 5. Event cap (64), rising Z drift, and 1.1 s lifetime decay.
        let mut cap_combat = SanctuaryRangeCombatState::empty();
        let mut sponge = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0]);
        sponge.hp = 10_000.0;
        sponge.max_hp = 10_000.0;
        assert!(cap_combat.spawn_combatant(sponge));
        for _ in 0..80 {
            let _ = cap_combat.apply_damage(RANGE_TARGET_DUMMY_ID, 5.0);
        }
        assert_eq!(cap_combat.recent_damage_events().len(), MAX_RECENT_DAMAGE_EVENTS);
        let z0 = cap_combat.recent_damage_events()[0].world_pos[2];

        cap_combat.step(0.25, [0.0, 0.0, 0.0], true);
        let z1 = cap_combat.recent_damage_events()[0].world_pos[2];
        assert!(z1 > z0, "floating damage numbers must rise smoothly in Z");
        assert!((cap_combat.recent_damage_events()[0].age_sec - 0.25).abs() < 1.0e-5);

        // Step past 1.1 s lifetime -> all events expire cleanly.
        for _ in 0..4 {
            cap_combat.step(0.25, [0.0, 0.0, 0.0], true);
        }
        assert!(cap_combat.recent_damage_events().is_empty());
    }

    #[test]
    fn spawn_map_encounters_ice_glacial_southern_shelf_fallback_sanctuary_and_guards() {
        let mut range = SanctuaryRangeState::empty();

        // 1. Ice_P (Three Horns Divide): case-insensitive matching, mixed Bullymong + Bandit pack,
        //    650..1350 UU forward along player yaw, ground-relative Z, level scaling, Patrol AI.
        let player_pos = [1000.0_f32, -500.0_f32, 240.0_f32];
        let yaw = std::f32::consts::FRAC_PI_2; // facing +Y
        let ice_count = range.spawn_map_encounters("ice_p", player_pos, yaw, 8);
        assert_eq!(ice_count, 4);
        assert_eq!(range.combatants().len(), 4);

        let names: Vec<&str> = range.combatants().iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"Bullymong Slinger"));
        assert!(names.contains(&"Bullymong Brute"));
        assert!(names.contains(&"Bandit Marauder"));
        assert!(names.contains(&"Badass Marauder"));

        for c in range.combatants() {
            assert!(c.alive && c.hostile);
            assert!((c.location[2] - f64::from(player_pos[2])).abs() < 1.0e-5);
            // Forward projection along +Y must be within 650..=1350 UU.
            let fwd_proj = c.location[1] - f64::from(player_pos[1]);
            assert!(
                (650.0..=1350.0).contains(&fwd_proj),
                "{} forward projection {} out of 650..1350 UU",
                c.name,
                fwd_proj
            );
            let dist_xy = sqrt_f64(
                (c.location[0] - f64::from(player_pos[0]))
                    * (c.location[0] - f64::from(player_pos[0]))
                    + fwd_proj * fwd_proj,
            );
            assert!(
                (650.0..=1350.0).contains(&dist_xy),
                "{} horizontal distance {} out of 650..1350 UU",
                c.name,
                dist_xy
            );
        }

        let slinger = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bullymong Slinger")
            .unwrap();
        let brute = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bullymong Brute")
            .unwrap();
        let marauder = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Marauder")
            .unwrap();
        let badass = range
            .combatants()
            .iter()
            .find(|c| c.name == "Badass Marauder")
            .unwrap();
        assert_eq!(slinger.armor_kind, EnemyArmorKind::Flesh);
        assert_eq!(slinger.ai_behavior, EnemyAiBehavior::SkirmisherStrafe);
        assert_eq!(brute.armor_kind, EnemyArmorKind::Flesh);
        assert_eq!(brute.ai_behavior, EnemyAiBehavior::RusherChase);
        assert!(brute.max_hp > slinger.max_hp * 1.5);
        assert_eq!(marauder.armor_kind, EnemyArmorKind::Shielded);
        assert_eq!(marauder.ai_behavior, EnemyAiBehavior::Patrol);
        assert!(marauder.max_shield > 0.0);
        assert_eq!(badass.armor_kind, EnemyArmorKind::Armored);
        assert_eq!(badass.ai_behavior, EnemyAiBehavior::Patrol);
        assert!(badass.max_shield > 0.0);
        assert_eq!(badass.level, 9);

        // Verify Patrol AI moves smoothly within tether and health_bar_snapshots / floating_damage_events work.
        let badass_id = badass.id.clone();
        let badass_spawn = badass.spawn_location;
        for _ in 0..8 {
            range.step(
                0.15,
                [
                    f64::from(player_pos[0]),
                    f64::from(player_pos[1]),
                    f64::from(player_pos[2]),
                ],
                true,
            );
        }
        let badass_moved = range
            .combatants()
            .iter()
            .find(|c| c.id == badass_id)
            .unwrap();
        let moved_dist = sqrt_f64(
            (badass_moved.location[0] - badass_spawn[0])
                * (badass_moved.location[0] - badass_spawn[0])
                + (badass_moved.location[1] - badass_spawn[1])
                    * (badass_moved.location[1] - badass_spawn[1]),
        );
        assert!(moved_dist > 1.0 && moved_dist <= badass_moved.tether_radius_uu + 1.0e-5);
        assert_eq!(range.health_bar_snapshots().len(), 4);
        let shock_ev = range
            .apply_elemental_damage(&badass_id, 20.0, DamageElement::Shock, false, 0.0, 0.0, None)
            .expect("shock hit on badass shield");
        assert!((shock_ev.amount - 40.0).abs() < 1.0e-3);
        assert!(!range.floating_damage_events().is_empty());

        // Level scaling: Lv 12 Ice_P has strictly higher HP than Lv 1 Ice_P.
        let mut lv1_range = SanctuaryRangeState::empty();
        assert_eq!(lv1_range.spawn_map_encounters("ICE_P.upk", [0.0, 0.0, 0.0], 0.0, 1), 4);
        let mut lv12_range = SanctuaryRangeState::empty();
        assert_eq!(lv12_range.spawn_map_encounters("Ice_P", [0.0, 0.0, 0.0], 0.0, 12), 4);
        assert!(lv12_range.combatants()[0].max_hp > lv1_range.combatants()[0].max_hp * 3.0);

        // 2. Glacial_P (Windshear Waste): starter Bullymong Monglet / Adult Bullymong, Lv 1-2, Flesh.
        let glacial_count = range.spawn_map_encounters("Glacial_P", [0.0, 0.0, 50.0], 0.0, 10);
        assert_eq!(glacial_count, 3);
        assert!(range.combatants().iter().all(|c| {
            c.armor_kind == EnemyArmorKind::Flesh
                && (1..=2).contains(&c.level)
                && matches!(
                    c.ai_behavior,
                    EnemyAiBehavior::RusherChase | EnemyAiBehavior::SkirmisherStrafe
                )
        }));
        assert!(range.combatants().iter().any(|c| c.name == "Bullymong Monglet"));
        assert!(range.combatants().iter().any(|c| c.name == "Adult Bullymong"));

        // 3. SouthernShelf_P (Southern Shelf): Lv 3-5 Shielded Marauder + Rusher Psycho + Armored Bruiser.
        let shelf_count = range.spawn_map_encounters("southernshelf_p", [0.0, 0.0, 0.0], 0.0, 4);
        assert_eq!(shelf_count, 3);
        assert!(range.combatants().iter().all(|c| (3..=5).contains(&c.level)));
        let shelf_marauder = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Marauder")
            .expect("shielded marauder");
        assert!(shelf_marauder.max_shield > 0.0);
        let shelf_psycho = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Psycho")
            .expect("rusher psycho");
        assert_eq!(shelf_psycho.ai_behavior, EnemyAiBehavior::RusherChase);
        let shelf_bruiser = range
            .combatants()
            .iter()
            .find(|c| c.name == "Bandit Bruiser")
            .expect("armored bruiser");
        assert_eq!(shelf_bruiser.armor_kind, EnemyArmorKind::Armored);

        // 4. Unknown non-Sanctuary map fallback -> 3-enemy Pandora Skirmisher pack.
        let fallback_count = range.spawn_map_encounters("Frost_P", [10.0, 20.0, 30.0], 0.0, 6);
        assert_eq!(fallback_count, 3);
        let fb_names: Vec<&str> = range.combatants().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(fb_names, vec!["Marauder", "Psycho", "Armored Nomad"]);
        assert!(range.combatants().iter().all(|c| c.level == 6));

        // 5. Sanctuary_P: delegates to target dummy when coming from outdoor map, then preserves intact.
        let sanc_spawn = range.spawn_map_encounters("Sanctuary_P", [100.0, 0.0, 0.0], 0.0, 8);
        assert_eq!(sanc_spawn, 1);
        assert_eq!(range.combatants().len(), 1);
        assert_eq!(range.combatants()[0].id, RANGE_TARGET_DUMMY_ID);
        let orig_dummy_loc = range.combatants()[0].location;
        assert!(range.spawn_hostile_skirmisher([500.0, 100.0, 0.0]));
        let sanc_preserved = range.spawn_map_encounters("SANCTUARY_P", [999.0, 999.0, 0.0], 1.0, 8);
        assert_eq!(sanc_preserved, 2);
        assert_eq!(range.combatants()[0].location, orig_dummy_loc);

        // 6. NaN / Inf position and yaw guards refuse spawn without corrupting existing combatants.
        let before = range.combatants().to_vec();
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [f32::NAN, 0.0, 0.0], 0.0, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, f32::INFINITY, 0.0], 0.0, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, 0.0, f32::NEG_INFINITY], 0.0, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, 0.0, 0.0], f32::NAN, 5),
            0
        );
        assert_eq!(
            range.spawn_map_encounters("Ice_P", [0.0, 0.0, 0.0], f32::INFINITY, 5),
            0
        );
        assert_eq!(range.combatants(), before.as_slice());
    }

    #[test]
    fn action_skill_sabre_turret_autonomous_firing_and_early_reclaim_refund() {
        let mut range = SanctuaryRangeState::empty();
        // Spawn one target inside 1600 UU range and one far outside range.
        let mut near = SanctuaryRangeCombatant::new_target_dummy([600.0, 0.0, 100.0]);
        near.id = "Synth.NearBandit".to_string();
        near.hp = 60.0;
        near.max_hp = 60.0;
        let mut far = SanctuaryRangeCombatant::new_target_dummy([3000.0, 0.0, 100.0]);
        far.id = "Synth.FarBandit".to_string();
        far.hp = 100.0;
        far.max_hp = 100.0;
        assert!(range.spawn_combatant(near));
        assert!(range.spawn_combatant(far));

        let mut rt = ActionSkillRuntime::new(ActiveActionSkillKind::SabreTurret);
        let player_pos = [100.0_f32, 0.0_f32, 100.0_f32];
        let ev = rt
            .activate(ActiveActionSkillKind::SabreTurret, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Sabre Turret");
        assert_eq!(ev.duration_s, SABRE_TURRET_DURATION_SEC);
        assert_eq!(ev.cooldown_s, SABRE_TURRET_COOLDOWN_SEC);
        let turret_pos = ev.deployable_pos.expect("turret deployable_pos");
        assert!((turret_pos[0] - (player_pos[0] + SABRE_TURRET_DEPLOY_DISTANCE_UU)).abs() < 1.0e-3);
        assert!((turret_pos[1] - player_pos[1]).abs() < 1.0e-3);
        assert!((turret_pos[2] - player_pos[2]).abs() < 1.0e-3);

        // Cannot re-activate while already active.
        assert!(
            rt.activate(ActiveActionSkillKind::SabreTurret, player_pos, 0.0, 1.0, 0.0)
                .is_err()
        );

        // Step 0.35 s -> 1 burst (24 dmg) on near target + 1 tracer `[turret_pos, target_pos]`.
        let rep1 = rt.step(0.35, player_pos, &mut range);
        assert_eq!(rep1.shots_fired, 1);
        assert!((rep1.damage_dealt - 24.0).abs() < 1.0e-3);
        assert_eq!(rep1.kills, 0);
        assert_eq!(rep1.tracers.len(), 1);
        assert_eq!(rep1.tracers[0][0], turret_pos);
        assert_eq!(rep1.tracers[0][1], [600.0, 0.0, 100.0]);

        // Step 0.70 s -> 2 more bursts (48 dmg total) killing the 60 HP near target; far target untouched.
        let rep2 = rt.step(0.70, player_pos, &mut range);
        assert_eq!(rep2.shots_fired, 2);
        assert_eq!(rep2.kills, 1);
        assert_eq!(rt.shots_fired, 3);
        assert_eq!(rt.kills_during_skill, 1);
        assert!(!range.combatants()[0].alive);
        assert_eq!(range.combatants()[1].hp, 100.0);

        // Step to exactly 10.0 s remaining (halfway through 20.0 s duration), then reclaim early!
        let to_halfway = rt.active_remaining_s - 10.0;
        let _ = rt.step(to_halfway, player_pos, &mut range);
        assert!((rt.active_remaining_s - 10.0).abs() < 1.0e-4);

        let refunded = rt.reclaim_deployable().expect("reclaim must refund cooldown");
        // Expected refund: (10 / 20) * 0.70 * 42.0 = 14.7 s -> cooldown_remaining = 27.3 s.
        let expected_refund = 0.5 * SABRE_TURRET_RECLAIM_REFUND_MAX * SABRE_TURRET_COOLDOWN_SEC;
        assert!((refunded - expected_refund).abs() < 1.0e-3);
        assert!(!rt.is_active());
        assert!(rt.is_on_cooldown());
        assert!(rt.deployable_pos.is_none());
        assert!(
            (rt.cooldown_remaining_s - (SABRE_TURRET_COOLDOWN_SEC - expected_refund)).abs()
                < 1.0e-3
        );
        // Second reclaim while inactive returns None.
        assert!(rt.reclaim_deployable().is_none());
    }

    #[test]
    fn action_skill_gunzerking_deception_deathtrap_buzz_axe_and_phaselock() {
        let mut range = SanctuaryRangeState::empty();
        let player_pos = [0.0_f32, 0.0_f32, 100.0_f32];

        // 1. Gunzerking (Salvador): +50% instant heal, +45% fire rate, +25% gun damage, ammo/health regen.
        let mut salv = ActionSkillRuntime::new(ActiveActionSkillKind::Gunzerking);
        let gz_ev = salv
            .activate(ActiveActionSkillKind::Gunzerking, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Gunzerking");
        assert_eq!(gz_ev.duration_s, 20.0);
        assert_eq!(gz_ev.cooldown_s, 42.0);
        assert!((gz_ev.instant_heal_fraction - 0.50).abs() < 1.0e-5);
        assert!(salv.is_dual_wielding());
        assert!((salv.fire_rate_multiplier() - 1.45).abs() < 1.0e-5);
        assert!((salv.gun_damage_multiplier() - 1.25).abs() < 1.0e-5);
        let gz_rep = salv.step(2.0, player_pos, &mut range);
        assert!((gz_rep.ammo_regen_delta - 3.0).abs() < 1.0e-4);
        assert!((gz_rep.health_regen_fraction - 0.07).abs() < 1.0e-4);
        // Expire remaining 18 s -> buffs return to 1.0 and cooldown starts.
        let _ = salv.step(10.0, player_pos, &mut range);
        let end_rep = salv.step(8.0, player_pos, &mut range);
        assert!(end_rep.skill_ended);
        assert!(!salv.is_dual_wielding());
        assert_eq!(salv.fire_rate_multiplier(), 1.0);
        assert_eq!(salv.gun_damage_multiplier(), 1.0);
        assert!((salv.cooldown_fraction() - 1.0).abs() < 1.0e-5);

        // 2. Decepti0n (Zer0): decoy at player_pos, stealth cloak, 1->3x gun / 1->6.5x melee ramp, break on attack.
        let mut zero = ActionSkillRuntime::new(ActiveActionSkillKind::Decepti0n);
        let z_ev = zero
            .activate(ActiveActionSkillKind::Decepti0n, [25.0, 50.0, 100.0], 0.5, 1.0, 0.0)
            .expect("activate Decepti0n");
        assert_eq!(z_ev.duration_s, 5.0);
        assert_eq!(z_ev.cooldown_s, 15.0);
        assert!(z_ev.stealth_entered);
        assert_eq!(z_ev.deployable_pos, Some([25.0, 50.0, 100.0]));
        assert!(zero.stealth_active());
        assert_eq!(zero.deception_damage_multipliers(), (1.0, 1.0));

        // Step 2.5 s (halfway): gun = 2.0x, melee = 3.75x.
        let _ = zero.step(2.5, [100.0, 50.0, 100.0], &mut range);
        let (gun_half, melee_half) = zero.deception_damage_multipliers();
        assert!((gun_half - 2.0).abs() < 1.0e-4);
        assert!((melee_half - 3.75).abs() < 1.0e-4);

        // Step 2.0 s more (90% elapsed): gun = 2.8x, melee = 5.95x; break stealth immediately on attack!
        let _ = zero.step(2.0, [150.0, 50.0, 100.0], &mut range);
        let (gun_brk, melee_brk) = zero.break_deception_on_attack();
        assert!((gun_brk - 2.8).abs() < 1.0e-3);
        assert!((melee_brk - 5.95).abs() < 1.0e-3);
        assert!(!zero.stealth_active());
        assert!(zero.deployable_pos.is_none());
        assert!(zero.is_on_cooldown());
        assert!((zero.cooldown_remaining_s - 15.0).abs() < 1.0e-4);
        // Breaking again while inactive returns neutral (1.0, 1.0).
        assert_eq!(zero.break_deception_on_attack(), (1.0, 1.0));

        // 3. Deathtrap (Gaige): deploys 180 UU ahead, chases/orbits target, strikes with Shock every 0.9 s.
        let mut dt_range = SanctuaryRangeState::empty();
        let mut shielded_foe = SanctuaryRangeCombatant::new_target_dummy([700.0, 0.0, 100.0])
            .with_shield(200.0)
            .with_armor(EnemyArmorKind::Shielded);
        shielded_foe.id = "Synth.ShieldedFoe".to_string();
        assert!(dt_range.spawn_combatant(shielded_foe));

        let mut gaige = ActionSkillRuntime::new(ActiveActionSkillKind::Deathtrap);
        let g_ev = gaige
            .activate(ActiveActionSkillKind::Deathtrap, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Deathtrap");
        assert_eq!(g_ev.duration_s, 40.0);
        assert_eq!(g_ev.cooldown_s, 60.0);
        let start_dt_pos = g_ev.deployable_pos.expect("deathtrap pos");
        assert!((start_dt_pos[0] - 180.0).abs() < 1.0e-3);

        let g_rep = gaige.step(0.95, player_pos, &mut dt_range);
        assert_eq!(g_rep.shots_fired, 1);
        // Shock 2.0x vs Shield: 55 * 2.0 = 110 shield damage!
        assert!((g_rep.damage_dealt - 110.0).abs() < 1.0e-2);
        assert_eq!(g_rep.tracers.len(), 1);
        let moved_dt_pos = gaige.deployable_pos.expect("deathtrap still active");
        assert!(moved_dt_pos[0] > start_dt_pos[0] + 100.0);
        assert!(dt_range.combatants()[0].is_electrocuted());
        assert!(
            dt_range
                .floating_damage_events()
                .iter()
                .any(|e| e.element == DamageElement::Shock)
        );

        // 4. Buzz Axe Rampage (Krieg): +250% melee (3.5x), +33% move speed (1.33x), kill full-heal, damage cooldown reduction.
        let mut krieg = ActionSkillRuntime::new(ActiveActionSkillKind::BuzzAxeRampage);
        let k_ev = krieg
            .activate(ActiveActionSkillKind::BuzzAxeRampage, player_pos, 0.0, 1.0, 0.0)
            .expect("activate Buzz Axe Rampage");
        assert_eq!(k_ev.duration_s, 15.0);
        assert_eq!(k_ev.cooldown_s, 120.0);
        assert!((krieg.melee_damage_multiplier() - 3.5).abs() < 1.0e-5);
        assert!((krieg.move_speed_multiplier() - 1.33).abs() < 1.0e-5);
        assert!(krieg.on_kill_during_skill());
        assert_eq!(krieg.kills_during_skill, 1);

        // Expire 15 s active duration -> enters 120 s cooldown; kills no longer heal.
        let _ = krieg.step(10.0, player_pos, &mut range);
        let k_end = krieg.step(5.0, player_pos, &mut range);
        assert!(k_end.skill_ended);
        assert!(!krieg.on_kill_during_skill());
        assert_eq!(krieg.melee_damage_multiplier(), 1.0);
        assert_eq!(krieg.move_speed_multiplier(), 1.0);

        // Taking damage reduces cooldown; NaN / negative damage ignored.
        let cd_before = krieg.cooldown_remaining_s;
        assert_eq!(krieg.on_player_damaged(f32::NAN), 0.0);
        assert_eq!(krieg.on_player_damaged(-50.0), 0.0);
        let reduced = krieg.on_player_damaged(100.0);
        assert!((reduced - 15.0).abs() < 1.0e-4);
        assert!((krieg.cooldown_remaining_s - (cd_before - 15.0)).abs() < 1.0e-4);

        // 5. Phaselock (Maya): unified HUD active_fraction / cooldown_fraction reporting with bonuses.
        let mut maya = ActionSkillRuntime::new(ActiveActionSkillKind::Phaselock);
        assert!(maya.is_ready());
        assert_eq!(maya.active_fraction(), None);
        assert_eq!(maya.cooldown_fraction(), 0.0);

        let m_ev = maya
            .activate(ActiveActionSkillKind::Phaselock, player_pos, 0.0, 0.8, 1.0)
            .expect("activate Phaselock");
        assert!((m_ev.duration_s - 6.0).abs() < 1.0e-4);
        assert!((m_ev.cooldown_s - 10.4).abs() < 1.0e-4);
        assert_eq!(maya.active_fraction(), Some(1.0));
        assert_eq!(maya.cooldown_fraction(), 0.0);
        // Maya kill during skill increments kills_during_skill but does not trigger Krieg full-heal.
        assert!(!maya.on_kill_during_skill());
        assert_eq!(maya.kills_during_skill, 1);

        let _ = maya.step(3.0, player_pos, &mut range);
        assert!((maya.active_fraction().unwrap() - 0.5).abs() < 1.0e-4);

        let m_end = maya.step(3.0, player_pos, &mut range);
        assert!(m_end.skill_ended);
        assert_eq!(maya.active_fraction(), None);
        assert!((maya.cooldown_fraction() - 1.0).abs() < 1.0e-4);

        let _ = maya.step(5.2, player_pos, &mut range);
        assert!((maya.cooldown_fraction() - 0.5).abs() < 1.0e-4);

        let m_ready = maya.step(5.2, player_pos, &mut range);
        assert!(m_ready.cooldown_ready);
        assert!(maya.is_ready());
        assert_eq!(maya.cooldown_fraction(), 0.0);

        // 6. Non-finite guards on activate & step.
        assert!(
            maya.activate(
                ActiveActionSkillKind::Phaselock,
                [f32::NAN, 0.0, 0.0],
                0.0,
                1.0,
                0.0
            )
            .is_err()
        );
        assert!(
            maya.activate(
                ActiveActionSkillKind::Phaselock,
                player_pos,
                f32::INFINITY,
                1.0,
                0.0
            )
            .is_err()
        );
        let noop = maya.step(f32::NAN, player_pos, &mut range);
        assert_eq!(noop, ActionSkillStepReport::default());
    }

    #[test]
    fn dynamic_enemy_ai_aggro_chase_melee_windup_and_strike_window() {
        let mut combat = SanctuaryRangeCombatState::empty();
        // Spawn melee-only enemy at x = 600, aggro radius = 800, melee range = 300, speed = 400 uu/s.
        let enemy = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.MeleePsycho",
            "Melee Psycho",
            [600.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(false, false)
        .with_aggro_radius(800.0)
        .with_melee_params(300.0, 0.40, 0.30);
        assert!(combat.spawn_combatant(enemy));
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);

        // 1. Player outside aggro radius (dist = 1500 > 800) -> stays Idle with zero chase velocity.
        let far_player = [-900.0, 0.0, 0.0];
        assert!(combat.step(0.20, far_player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);
        assert_eq!(combat.combatants()[0].chase_velocity, [0.0; 3]);
        assert_eq!(
            enemy_anim_clip(combat.combatants()[0].behavior_phase),
            EnemyAnimClipKind::Idle
        );

        // 2. Player enters aggro radius at x = 0 (dist = 600 <= 800) -> Chasing toward player (-X).
        let player = [0.0, 0.0, 0.0];
        assert!(combat.step(0.20, player, true).is_empty());
        let c = &combat.combatants()[0];
        assert_eq!(c.behavior_phase, EnemyBehaviorPhase::Chasing);
        assert!(c.chase_velocity[0] < -300.0, "expected -X chase velocity, got {:?}", c.chase_velocity);
        assert!(c.location[0] < 600.0);
        assert_eq!(c.enemy_anim_clip(), EnemyAnimClipKind::Run);

        // 3. Continue chasing until inside melee_range_uu (300 uu) -> enters MeleeWindup.
        let mut saw_windup = false;
        let mut saw_strike = false;
        let mut melee_hits = Vec::new();
        for _ in 0..20 {
            let atks = combat.step(0.15, player, true);
            melee_hits.extend(atks);
            match combat.combatants()[0].behavior_phase {
                EnemyBehaviorPhase::MeleeWindup => {
                    saw_windup = true;
                    assert_eq!(
                        enemy_anim_clip(EnemyBehaviorPhase::MeleeWindup),
                        EnemyAnimClipKind::MeleeWindup
                    );
                }
                EnemyBehaviorPhase::MeleeStrike => {
                    saw_strike = true;
                    assert_eq!(
                        enemy_anim_clip(EnemyBehaviorPhase::MeleeStrike),
                        EnemyAnimClipKind::MeleeStrike
                    );
                }
                _ => {}
            }
            if !melee_hits.is_empty() {
                break;
            }
        }
        assert!(saw_windup, "enemy must pass through MeleeWindup before striking");
        assert!(saw_strike, "enemy must enter MeleeStrike window");
        assert_eq!(melee_hits.len(), 1, "strike window must deliver exactly one hit");
        assert_eq!(melee_hits[0].source_id, "Synth.MeleePsycho");
        assert!(melee_hits[0].damage > 0.0);
    }

    #[test]
    fn bullymong_leap_and_rock_throw_cooldown_timers() {
        // 1. Bullymong Leap at 1400 uu (inside 1024..=2048 leap band).
        let mut leap_combat = SanctuaryRangeCombatState::empty();
        let leaper = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.BullymongLeaper",
            "Adult Bullymong",
            [1400.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(true, false)
        .with_aggro_radius(2500.0);
        assert!(leap_combat.spawn_combatant(leaper));

        let player = [0.0, 0.0, 0.0];
        let _ = leap_combat.step(0.10, player, true);
        assert_eq!(leap_combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Leaping);
        assert_eq!(leap_combat.combatants()[0].enemy_anim_clip(), EnemyAnimClipKind::Leap);

        // Step through leap duration (1.65 s) -> closes distance, completes leap, sets cooldown > 0.
        for _ in 0..10 {
            let _ = leap_combat.step(0.20, player, true);
            if leap_combat.combatants()[0].behavior_phase != EnemyBehaviorPhase::Leaping {
                break;
            }
        }
        let after_leap = &leap_combat.combatants()[0];
        assert!(after_leap.location[0] < 1000.0, "leaper must advance toward player");
        assert!(
            after_leap.leap_cooldown_sec > 4.0,
            "leap cooldown must be armed after landing, got {}",
            after_leap.leap_cooldown_sec
        );

        // 2. Bullymong Rock Throw at 1200 uu (leap disabled, throw enabled -> ThrowingRock + release hit + cooldown).
        let mut throw_combat = SanctuaryRangeCombatState::empty();
        let slinger = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.BullymongSlinger",
            "Bullymong Slinger",
            [1200.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(false, true)
        .with_aggro_radius(2500.0);
        assert!(throw_combat.spawn_combatant(slinger));

        assert!(throw_combat.step(0.10, player, true).is_empty());
        assert_eq!(
            throw_combat.combatants()[0].behavior_phase,
            EnemyBehaviorPhase::ThrowingRock
        );
        assert_eq!(
            throw_combat.combatants()[0].enemy_anim_clip(),
            EnemyAnimClipKind::ThrowRock
        );

        let mut rock_hits = Vec::new();
        for _ in 0..12 {
            rock_hits.extend(throw_combat.step(0.20, player, true));
            if throw_combat.combatants()[0].behavior_phase != EnemyBehaviorPhase::ThrowingRock {
                break;
            }
        }
        assert_eq!(rock_hits.len(), 1, "rock throw must emit one hit at release time");
        assert!(
            throw_combat.combatants()[0].throw_rock_cooldown_sec > 3.0,
            "rock throw cooldown must be set after clip finishes, got {}",
            throw_combat.combatants()[0].throw_rock_cooldown_sec
        );
        // Stepping while on cooldown decays timer without immediately re-entering ThrowingRock.
        let cd_before = throw_combat.combatants()[0].throw_rock_cooldown_sec;
        let _ = throw_combat.step(0.25, player, true);
        assert!(throw_combat.combatants()[0].throw_rock_cooldown_sec < cd_before);
        assert_ne!(
            throw_combat.combatants()[0].behavior_phase,
            EnemyBehaviorPhase::ThrowingRock
        );
    }

    #[test]
    fn phaselock_and_hit_stagger_interrupt_active_attacks() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let enemy = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.InterruptTarget",
            "Adult Bullymong",
            [200.0, 0.0, 0.0],
        )
        .with_bullymong_abilities(false, false)
        .with_melee_params(300.0, 0.45, 0.30);
        assert!(combat.spawn_combatant(enemy));

        let player = [0.0, 0.0, 0.0];
        // Enter MeleeWindup immediately (distance 200 <= 300).
        assert!(combat.step(0.10, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::MeleeWindup);

        // 1. Hit stagger interrupt cancels windup and suppresses attack delivery.
        assert!(combat.notify_enemy_hit_stagger("Synth.InterruptTarget", 0.35));
        assert!(!combat.notify_enemy_hit_stagger("Synth.InterruptTarget", f32::NAN));
        assert!(!combat.notify_enemy_hit_stagger("Synth.InterruptTarget", -1.0));
        assert!(!combat.notify_enemy_hit_stagger("Synth.Missing", 0.5));
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Staggered);
        assert_eq!(combat.combatants()[0].enemy_anim_clip(), EnemyAnimClipKind::HitStagger);

        assert!(combat.step(0.20, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Staggered);
        assert!(combat.step(0.20, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);

        // Re-enter MeleeWindup, then suspend with Phaselock -> interrupts attack and holds PhaselockLifted.
        assert!(combat.step(0.10, player, true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::MeleeWindup);

        assert!(combat.set_phaselocked("Synth.InterruptTarget", true));
        assert_eq!(
            combat.combatants()[0].behavior_phase,
            EnemyBehaviorPhase::PhaselockLifted
        );
        assert_eq!(
            combat.combatants()[0].enemy_anim_clip(),
            EnemyAnimClipKind::PhaselockLifted
        );
        // Hit stagger is ignored while suspended in Phaselock.
        assert!(!combat.notify_enemy_hit_stagger("Synth.InterruptTarget", 0.5));
        for _ in 0..5 {
            assert!(combat.step(0.20, player, true).is_empty());
            assert_eq!(
                combat.combatants()[0].behavior_phase,
                EnemyBehaviorPhase::PhaselockLifted
            );
        }
        // Releasing Phaselock returns enemy to Idle.
        assert!(combat.set_phaselocked("Synth.InterruptTarget", false));
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Idle);
    }

    #[test]
    fn crit_hit_position_helper_and_nan_guards() {
        let enemy_pos = [100.0_f32, 50.0, 0.0];
        let enemy_height = 160.0_f32;
        // Top 25% of 160 uu is [120.0 ..= 160.0], horizontal radius max(42, 48) = 48.
        assert!(is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 145.0]));
        assert!(is_crit_hit_position(enemy_pos, enemy_height, [120.0, 60.0, 125.0]));
        // Torso / legs are not crits.
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 80.0]));
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 15.0]));
        // Above head or outside horizontal radius are not crits.
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, 50.0, 180.0]));
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [200.0, 50.0, 145.0]));
        // NaN / Inf / non-positive height guards.
        assert!(!is_crit_hit_position([f32::NAN, 0.0, 0.0], enemy_height, [0.0, 0.0, 140.0]));
        assert!(!is_crit_hit_position(enemy_pos, f32::NAN, [100.0, 50.0, 145.0]));
        assert!(!is_crit_hit_position(enemy_pos, 0.0, [100.0, 50.0, 0.0]));
        assert!(!is_crit_hit_position(enemy_pos, -100.0, [100.0, 50.0, 145.0]));
        assert!(!is_crit_hit_position(enemy_pos, enemy_height, [100.0, f32::INFINITY, 145.0]));
    }

    #[test]
    fn death_phase_transitions_and_animated_snapshots() {
        let mut combat = SanctuaryRangeCombatState::empty();
        let enemy = SanctuaryRangeCombatant::new_bullymong_enemy(
            "Synth.DyingFoe",
            "Bullymong",
            [400.0, 0.0, 0.0],
        )
        .with_death_duration(0.60);
        assert!(combat.spawn_combatant(enemy));

        // Kill enemy -> enters Dying with death_elapsed_s == 0.0 and Death clip.
        let kill = combat.apply_damage_by_path("Synth.DyingFoe", 10_000.0, false);
        assert!(kill.is_some());
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Dying);
        assert_eq!(combat.combatants()[0].death_elapsed_s, 0.0);
        assert_eq!(enemy_anim_clip(EnemyBehaviorPhase::Dying), EnemyAnimClipKind::Death);

        // Animated snapshot stays visible while Dying and carries Death clip + elapsed time.
        let dying_snaps = combat.to_animated_pawn_snapshots();
        assert_eq!(dying_snaps.len(), 1);
        assert_eq!(dying_snaps[0].enemy_clip(), Some(EnemyAnimClipKind::Death));
        assert_eq!(dying_snaps[0].visible, Some(true));

        // Legacy to_pawn_snapshots() preserves exact PawnPoseState::Dead backwards compatibility.
        let legacy_snaps = combat.to_pawn_snapshots();
        assert_eq!(legacy_snaps[0].pose_state, PawnPoseState::Dead);

        // Advance 0.25 s -> still Dying with death_elapsed_s == 0.25.
        assert!(combat.step(0.25, [0.0, 0.0, 0.0], true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Dying);
        assert!((combat.combatants()[0].death_elapsed_s - 0.25).abs() < 1e-5);

        // Advance past 0.60 s -> settles into Dead and animated snapshot hides corpse.
        assert!(combat.step(0.25, [0.0, 0.0, 0.0], true).is_empty());
        assert!(combat.step(0.25, [0.0, 0.0, 0.0], true).is_empty());
        assert_eq!(combat.combatants()[0].behavior_phase, EnemyBehaviorPhase::Dead);
        assert!(combat.combatants()[0].death_elapsed_s >= 0.60);
        let dead_snaps = combat.to_animated_pawn_snapshots();
        assert_eq!(dead_snaps[0].enemy_clip(), Some(EnemyAnimClipKind::Death));
        assert_eq!(dead_snaps[0].visible, Some(false));
    }

    #[test]
    fn play_slice_link_ordering_and_partial_failure_report() {
        assert_eq!(PlaySliceLink::ALL.len(), 14);
        assert_eq!(PlaySliceLink::ALL[0], PlaySliceLink::L1SpawnMaya);
        assert_eq!(PlaySliceLink::ALL[13], PlaySliceLink::L14SaveAndFastTravelReady);
        for (idx, &link) in PlaySliceLink::ALL.iter().enumerate() {
            assert_eq!(link.index(), idx);
            assert_eq!(link.number(), idx + 1);
            assert_eq!(link.code(), format!("L{}", idx + 1));
            assert!(!link.id().is_empty());
            assert!(!link.label().is_empty());
            assert!(link.to_string().contains(link.code()));
            assert!(link.to_string().contains(link.id()));
        }

        let mut obs = PlaySliceGateObserver::new();
        // Non-finite view and fly-camera views must never credit L1 or L2.
        let mut bad_snap = Snapshot::default();
        bad_snap.view = Some(crate::sim::ViewPose {
            eye: [f32::NAN, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        obs.observe_snapshot(&bad_snap);
        let mut fly_snap = Snapshot::default();
        fly_snap.view = Some(crate::sim::ViewPose {
            eye: [500.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: true,
        });
        obs.observe_snapshot(&fly_snap);
        assert_eq!(obs.observed_steps(), 2);
        assert!(!obs.is_passed(PlaySliceLink::L1SpawnMaya));

        // Feed only L1 (spawn) and L3 (ADS) -> 2/14 partial failure report.
        let mut s1 = Snapshot::default();
        s1.view = Some(crate::sim::ViewPose {
            eye: [0.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        obs.observe_snapshot(&s1);

        let mut s2 = Snapshot::default();
        s2.view = s1.view;
        s2.effective_fov_deg = Some(50.0);
        obs.observe_snapshot(&s2);

        let report = obs.finish();
        assert_eq!(report.total_count(), 14);
        assert_eq!(report.passed_count(), 2);
        assert!(!report.all_passed());
        assert_eq!(report.failed_links().len(), 12);
        assert!(report.outcome(PlaySliceLink::L1SpawnMaya).unwrap().passed);
        assert!(report.outcome(PlaySliceLink::L3AimAndAds).unwrap().passed);
        assert!(!report.outcome(PlaySliceLink::L2WalkAndCollide).unwrap().passed);

        let summary = report.format_summary();
        assert!(summary.contains("2/14 FAIL"));
        assert!(summary.contains("UNVERIFIED"));
        assert!(summary.contains("[PASS]  L1 spawn_maya"));
        assert!(summary.contains("[FAIL]  L2 walk_and_collide"));
        assert!(summary.contains("[PASS]  L3 aim_and_ads"));
    }

    #[test]
    fn play_slice_gate_observer_tracks_all_14_synthetic_links_to_full_pass() {
        let mut obs = PlaySliceGateObserver::new();

        // L1: Spawn Maya at [0, 0, 152].
        let mut s1 = Snapshot::default();
        s1.view = Some(crate::sim::ViewPose {
            eye: [0.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        s1.active_weapon_slot = Some(0);
        s1.loadout_revision = 1;
        obs.observe_snapshot(&s1);

        // L2: Walk forward 120 uu + L3: ADS + L4: Fire weapon.
        let mut s2 = Snapshot::default();
        s2.view = Some(crate::sim::ViewPose {
            eye: [120.0, 0.0, 152.0],
            rotation: Rotator::default(),
            fly: false,
        });
        s2.effective_fov_deg = Some(48.0);
        s2.arms_action = Some(ArmsAction::Fire);
        obs.observe_snapshot(&s2);

        // L5: Phaselock + L4: Kill confirmation + L9: Mission Accept.
        let mut s3 = Snapshot::default();
        s3.arms_action = Some(ArmsAction::PhaselockCast);
        s3.extra_audio_cues.push(PlayAudioCue::EnemyDeath);
        s3.extra_audio_cues.push(PlayAudioCue::MissionAccept);
        obs.observe_snapshot(&s3);

        // L6: Open container + pickup + L7: Equip weapon + L8: Vendor + L10: Mission Complete.
        let mut s4 = Snapshot::default();
        s4.world_audio_cues.push(WorldAudioCue::ChestOpen);
        s4.world_audio_cues.push(WorldAudioCue::PickupWeapon);
        s4.world_audio_cues.push(WorldAudioCue::InventoryEquip);
        s4.world_audio_cues.push(WorldAudioCue::VendorOpen);
        s4.world_audio_cues.push(WorldAudioCue::VendorBuy);
        s4.loadout_revision = 2;
        s4.extra_audio_cues.push(PlayAudioCue::MissionComplete);
        obs.observe_snapshot(&s4);

        // L11: Enter FFYL.
        let mut s5 = Snapshot::default();
        s5.down_phase = DownPhase::Downed;
        s5.ffyl_remaining_ratio = Some(0.9);
        obs.observe_snapshot(&s5);

        // L12: Second Wind + later Bleed-Out.
        let mut s6 = Snapshot::default();
        s6.down_phase = DownPhase::Alive;
        s6.second_wind_active = true;
        obs.observe_snapshot(&s6);

        let mut s7 = Snapshot::default();
        s7.down_phase = DownPhase::BleedingOut;
        obs.observe_snapshot(&s7);

        // L13: New-U Respawning -> Alive.
        let mut s8 = Snapshot::default();
        s8.down_phase = DownPhase::Respawning;
        s8.down_post_process.new_u_tunnel_alpha = 0.8;
        obs.observe_snapshot(&s8);

        let mut s9 = Snapshot::default();
        s9.down_phase = DownPhase::Alive;
        obs.observe_snapshot(&s9);

        // L14: Synthetic OWSV v1 save round-trip + Fast Travel ready.
        let mut save = PlayerSaveGame::new(0);
        save.character.character_class = "Siren".to_string();
        save.character.character_name = "SynthMaya".to_string();
        save.world.last_map_name = "Sanctuary".to_string();
        obs.observe_save_and_fast_travel_ready(&save, true);

        let report = obs.finish();
        assert_eq!(report.total_count(), 14);
        assert_eq!(report.passed_count(), 14, "summary:\n{}", report.format_summary());
        assert!(report.all_passed());
        assert!(report.failed_links().is_empty());

        let summary = report.format_summary();
        assert!(summary.contains("14/14 PASS"));
        assert!(summary.contains("L14 save_and_fast_travel_ready"));
    }

    #[test]
    fn campaign_opening_chain_full_progression_markers_waypoints_rejection_and_payouts() {
        let mut runner = CampaignMissionRunner::new();

        // Initial campaign state: my_first_gun & rock_paper_genocide_fire Available; rest Locked.
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(
            runner.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            runner.mission("cleaning_up_the_berg").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            runner.mission("best_minion_ever").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            runner.mission("rock_paper_genocide_fire").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(runner.active_mission_id(), Some("my_first_gun"));

        // Locked / unaccepted missions reject accept, kills, and turn-ins.
        assert!(runner.accept_mission("blindsided").is_none());
        assert!(runner.accept_mission("unknown_mission").is_none());
        assert!(runner.turn_in_mission("my_first_gun").is_none());
        assert!(runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        assert!(runner.record_kill("bandit", "SouthernShelf_P").is_empty());

        // Before accept: Claptrap has `!` on Glacial_P; no active objective waypoint diamond yet.
        let glacial_markers0 = runner.npc_markers_for_map("Glacial_P");
        assert_eq!(glacial_markers0.len(), 1);
        assert_eq!(glacial_markers0[0].mission_id, "my_first_gun");
        assert_eq!(glacial_markers0[0].npc_name, "Claptrap");
        assert_eq!(glacial_markers0[0].kind, NpcMarkerKind::AvailableExclamation);
        assert_eq!(glacial_markers0[0].kind.symbol(), "!");
        assert!(runner.active_waypoint_for_map("Glacial_P").is_none());

        // --- Mission 1: my_first_gun ---
        let accept1 = runner
            .accept_mission("my_first_gun")
            .expect("accept my_first_gun");
        assert!(accept1.contains("Mission Accepted:"));
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Active
        );
        // Accepting twice is rejected.
        assert!(runner.accept_mission("my_first_gun").is_none());
        // `!` disappears while Active, and waypoint diamond points to Obj 1 (cabinet).
        assert!(runner.npc_markers_for_map("Glacial_P").is_empty());
        let (wp1, lbl1) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("cabinet waypoint");
        assert_eq!(wp1, [360.0, 120.0, 120.0]);
        assert!(!lbl1.is_empty());
        assert!(runner.active_waypoint_for_map("SouthernShelf_P").is_none());

        // Out-of-order kill / collect and wrong-map interact must be rejected.
        assert!(runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        assert!(runner.record_collect("starter_pistol", 1, "Glacial_P").is_empty());
        assert!(runner.record_interact("claptrap_cabinet", "Sanctuary_P").is_empty());
        assert_eq!(runner.mission("my_first_gun").unwrap().objectives[2].progress, 0);

        // Obj 1: Interact cabinet -> waypoint switches to Obj 2 (starter pistol).
        let t_cab = runner.record_interact("claptrap_cabinet", "Glacial_P");
        assert_eq!(t_cab.len(), 1);
        assert!(t_cab[0].contains("[1/1]"));
        assert!(runner.record_interact("claptrap_cabinet", "Glacial_P").is_empty());
        let (wp2, _) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("pistol waypoint");
        assert_eq!(wp2, [380.0, 120.0, 120.0]);

        // Obj 2: Collect starter pistol (zero count rejected; valid count advances to Obj 3).
        assert!(runner.record_collect("starter_pistol", 0, "Glacial_P").is_empty());
        let t_pistol = runner.record_collect("starter_pistol", 1, "Glacial_P");
        assert_eq!(t_pistol.len(), 1);
        let (wp3, _) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("boss waypoint");
        assert_eq!(wp3, [1450.0, -240.0, 140.0]);
        assert!(runner.turn_in_mission("my_first_gun").is_none());

        // Obj 3: Kill Knuckle Dragger -> ReadyToTurnIn, `?` appears on Claptrap, waypoint moves to turn-in.
        let t_boss = runner.record_kill("knuckle_dragger", "Glacial_P");
        assert_eq!(t_boss.len(), 2); // objective complete + ready to turn in dialog toast
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::ReadyToTurnIn
        );
        // Duplicate kill after ReadyToTurnIn is rejected.
        assert!(runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        let glacial_turnin = runner.npc_markers_for_map("Glacial_P");
        assert_eq!(glacial_turnin.len(), 1);
        assert_eq!(glacial_turnin[0].mission_id, "my_first_gun");
        assert_eq!(glacial_turnin[0].kind, NpcMarkerKind::TurnInQuestion);
        assert_eq!(glacial_turnin[0].kind.symbol(), "?");
        let (wp_turnin, turnin_lbl) = runner
            .active_waypoint_for_map("Glacial_P")
            .expect("turn-in waypoint");
        assert_eq!(wp_turnin, [420.0, 180.0, 120.0]);
        assert!(turnin_lbl.contains("Claptrap"));

        // Turn in Mission 1 -> payout + unlocks blindsided + auto-tracks blindsided + `?` -> `!`.
        let payout1 = runner
            .turn_in_mission("my_first_gun")
            .expect("turn in my_first_gun");
        assert_eq!(payout1.mission_id, "my_first_gun");
        assert_eq!(payout1.xp, 150);
        assert_eq!(payout1.money, 45);
        assert_eq!(payout1.eridium, 0);
        assert_eq!(payout1.reward_weapon_query.as_deref(), Some("Pistol"));
        assert_eq!(payout1.unlocked_missions, vec!["blindsided".to_string()]);
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Completed
        );
        assert_eq!(
            runner.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(runner.active_mission_id(), Some("blindsided"));
        // Duplicate turn-in rejected.
        assert!(runner.turn_in_mission("my_first_gun").is_none());
        let glacial_next = runner.npc_markers_for_map("Glacial_P");
        assert_eq!(glacial_next.len(), 1);
        assert_eq!(glacial_next[0].mission_id, "blindsided");
        assert_eq!(glacial_next[0].kind, NpcMarkerKind::AvailableExclamation);

        // --- Mission 2: blindsided ---
        assert!(runner.accept_mission("blindsided").is_some());
        assert_eq!(
            runner.active_waypoint_for_map("Glacial_P").unwrap().0,
            [2200.0, 0.0, 140.0]
        );
        assert!(runner.active_waypoint_for_map("SouthernShelf_P").is_none());
        // Out-of-order talk before map arrival rejected; wrong map arrival rejected.
        assert!(
            runner
                .record_talk_to_npc("Sir Hammerlock", "SouthernShelf_P")
                .is_empty()
        );
        assert!(runner.record_map_arrival("Sanctuary_P").is_empty());

        // Arrive at SouthernShelf_P -> waypoint switches across maps to Sir Hammerlock.
        let t_arr = runner.record_map_arrival("SouthernShelf_P");
        assert_eq!(t_arr.len(), 1);
        assert!(runner.active_waypoint_for_map("Glacial_P").is_none());
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [640.0, -320.0, 150.0]
        );

        // Speak with Sir Hammerlock via record_interact -> ReadyToTurnIn.
        let t_talk = runner.record_interact("Sir Hammerlock", "SouthernShelf_P");
        assert_eq!(t_talk.len(), 2);
        assert_eq!(
            runner.mission("blindsided").unwrap().status,
            CampaignMissionStatus::ReadyToTurnIn
        );
        let shelf_q = runner.npc_markers_for_map("SouthernShelf_P");
        assert_eq!(shelf_q.len(), 1);
        assert_eq!(shelf_q[0].npc_name, "Sir Hammerlock");
        assert_eq!(shelf_q[0].kind, NpcMarkerKind::TurnInQuestion);

        let payout2 = runner
            .turn_in_mission("blindsided")
            .expect("turn in blindsided");
        assert_eq!(payout2.xp, 220);
        assert_eq!(payout2.money, 65);
        assert_eq!(payout2.unlocked_missions, vec!["cleaning_up_the_berg".to_string()]);
        assert_eq!(runner.active_mission_id(), Some("cleaning_up_the_berg"));

        // --- Mission 3: cleaning_up_the_berg ---
        assert!(runner.accept_mission("cleaning_up_the_berg").is_some());
        // Out-of-order power switch before kills rejected.
        assert!(
            runner
                .record_interact("town_power_switch", "SouthernShelf_P")
                .is_empty()
        );
        // Wrong-tag and wrong-map kills rejected.
        assert!(runner.record_kill("bullymong", "SouthernShelf_P").is_empty());
        assert!(runner.record_kill("bandit", "Glacial_P").is_empty());

        assert_eq!(runner.record_kill("bandit", "SouthernShelf_P").len(), 1);
        assert_eq!(runner.record_kill("BANDIT", "SouthernShelf_P").len(), 1);
        let (hud_title, hud_lines) = runner.hud_tracker_lines();
        assert_eq!(hud_title, runner.mission("cleaning_up_the_berg").unwrap().title);
        assert!(hud_lines[0].contains("[2/4]"), "got lines: {:?}", hud_lines);
        assert!(hud_lines[1].contains("[0/1]"));

        assert_eq!(runner.record_kill("bandit", "SouthernShelf_P").len(), 1);
        assert_eq!(runner.record_kill("bandit", "SouthernShelf_P").len(), 1);
        // Duplicate/excess 5th bandit kill rejected without overflowing progress!
        assert!(runner.record_kill("bandit", "SouthernShelf_P").is_empty());
        assert_eq!(
            runner.mission("cleaning_up_the_berg").unwrap().objectives[0].progress,
            4
        );
        // Waypoint switches to power switch.
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [1920.0, 510.0, 180.0]
        );

        let t_pwr = runner.record_interact("town_power_switch", "SouthernShelf_P");
        assert_eq!(t_pwr.len(), 2);
        let payout3 = runner
            .turn_in_mission("cleaning_up_the_berg")
            .expect("turn in cleaning_up_the_berg");
        assert_eq!(payout3.xp, 360);
        assert_eq!(payout3.money, 110);
        assert_eq!(payout3.eridium, 1);
        assert_eq!(payout3.reward_weapon_query.as_deref(), Some("Shotgun"));
        assert_eq!(payout3.unlocked_missions, vec!["best_minion_ever".to_string()]);
        assert_eq!(runner.active_mission_id(), Some("best_minion_ever"));

        // --- Mission 4: best_minion_ever ---
        let shelf_m4 = runner.npc_markers_for_map("SouthernShelf_P");
        assert_eq!(shelf_m4.len(), 1);
        assert_eq!(shelf_m4[0].mission_id, "best_minion_ever");
        assert_eq!(shelf_m4[0].kind, NpcMarkerKind::AvailableExclamation);

        assert!(runner.accept_mission("best_minion_ever").is_some());
        // Out-of-order boss kill before cannon breach rejected!
        assert!(
            runner
                .record_kill("captain_flynt", "SouthernShelf_P")
                .is_empty()
        );
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [3100.0, 820.0, 220.0]
        );
        assert_eq!(
            runner
                .record_interact("shipyard_cannon", "SouthernShelf_P")
                .len(),
            1
        );
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [4450.0, 1140.0, 320.0]
        );
        assert_eq!(
            runner.record_kill("captain_flynt", "SouthernShelf_P").len(),
            2
        );
        assert_eq!(
            runner.active_waypoint_for_map("SouthernShelf_P").unwrap().0,
            [4800.0, 1200.0, 320.0]
        );

        let payout4 = runner
            .turn_in_mission("best_minion_ever")
            .expect("turn in best_minion_ever");
        assert_eq!(payout4.xp, 640);
        assert_eq!(payout4.money, 240);
        assert_eq!(payout4.eridium, 2);
        assert_eq!(payout4.reward_weapon_query.as_deref(), Some("SMG"));
        assert!(payout4.unlocked_missions.is_empty());

        assert_eq!(
            runner.export_completed_ids(),
            vec![
                "my_first_gun".to_string(),
                "blindsided".to_string(),
                "cleaning_up_the_berg".to_string(),
                "best_minion_ever".to_string(),
            ]
        );
        // Buffered dialog/subtitle toasts were emitted throughout the chain.
        assert!(!runner.drain_dialog_toasts().is_empty());
        assert!(runner.drain_dialog_toasts().is_empty());
    }

    #[test]
    fn campaign_runner_sanctuary_fire_mission_coexists_with_campaign_chain() {
        let mut runner = CampaignMissionRunner::new();

        // Marcus shows `!` in Sanctuary_P while Claptrap shows `!` in Glacial_P.
        let sanc_markers = runner.npc_markers_for_map("Sanctuary_P");
        assert_eq!(sanc_markers.len(), 1);
        assert_eq!(sanc_markers[0].mission_id, "rock_paper_genocide_fire");
        assert_eq!(sanc_markers[0].npc_name, "Marcus");
        assert_eq!(sanc_markers[0].kind, NpcMarkerKind::AvailableExclamation);

        assert!(runner.accept_mission("rock_paper_genocide_fire").is_some());
        assert_eq!(runner.active_mission_id(), Some("rock_paper_genocide_fire"));
        assert_eq!(
            runner.active_waypoint_for_map("Sanctuary_P").unwrap().0,
            DEFAULT_RANGE_CENTER
        );
        let hud = runner.to_hud_tracker().expect("active fire mission HUD");
        assert!(!hud.turn_in);
        assert_eq!(hud.lines.len(), 2);

        let landmarks = runner.map_landmarks_for_map("Sanctuary_P");
        assert_eq!(landmarks.len(), 1);
        assert_eq!(landmarks[0].kind, "objective");

        // Out-of-order range kill before entering range is rejected.
        assert!(runner.record_kill("range_target", "Sanctuary_P").is_empty());
        assert_eq!(
            runner
                .record_interact("sanctuary_firing_range", "Sanctuary_P")
                .len(),
            1
        );
        assert_eq!(
            runner.record_kill("range_target", "Sanctuary_P").len(),
            2
        );
        let hud_turnin = runner.to_hud_tracker().expect("turn-in HUD");
        assert!(hud_turnin.turn_in);

        let sanc_q = runner.npc_markers_for_map("Sanctuary_P");
        assert_eq!(sanc_q.len(), 1);
        assert_eq!(sanc_q[0].kind, NpcMarkerKind::TurnInQuestion);

        let payout = runner
            .turn_in_mission("rock_paper_genocide_fire")
            .expect("turn in fire mission");
        assert_eq!(payout.xp, 395);
        assert_eq!(payout.reward_weapon_query.as_deref(), Some("Fire Pistol"));
        // Opening campaign chain remains cleanly available and auto-tracked.
        assert_eq!(
            runner.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(runner.active_mission_id(), Some("my_first_gun"));
    }

    #[test]
    fn campaign_runner_save_restore_completed_ids_round_trip() {
        let mut runner = CampaignMissionRunner::new();

        // Complete my_first_gun + blindsided.
        assert!(runner.accept_mission("my_first_gun").is_some());
        assert!(!runner.record_interact("claptrap_cabinet", "Glacial_P").is_empty());
        assert!(!runner.record_collect("starter_pistol", 1, "Glacial_P").is_empty());
        assert!(!runner.record_kill("knuckle_dragger", "Glacial_P").is_empty());
        assert!(runner.turn_in_mission("my_first_gun").is_some());

        assert!(runner.accept_mission("blindsided").is_some());
        assert!(!runner.record_map_arrival("SouthernShelf_P").is_empty());
        assert!(!runner.record_talk_to_npc("Sir Hammerlock", "SouthernShelf_P").is_empty());
        assert!(runner.turn_in_mission("blindsided").is_some());

        let saved = runner.export_completed_ids();
        assert_eq!(saved, vec!["my_first_gun".to_string(), "blindsided".to_string()]);

        // Restore into a fresh runner (also including an unknown/stale ID that must be ignored).
        let mut restored = CampaignMissionRunner::new();
        let mut with_unknown = saved.clone();
        with_unknown.push("nonexistent_dlc_mission".to_string());
        restored.import_completed_ids(&with_unknown);

        assert_eq!(restored.export_completed_ids(), saved);
        assert_eq!(
            restored.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Completed
        );
        assert!(restored.mission("my_first_gun").unwrap().all_objectives_complete());
        assert_eq!(
            restored.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Completed
        );
        assert_eq!(
            restored.mission("cleaning_up_the_berg").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(
            restored.mission("cleaning_up_the_berg").unwrap().objectives[0].progress,
            0
        );
        assert_eq!(
            restored.mission("best_minion_ever").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(
            restored.mission("rock_paper_genocide_fire").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(restored.active_mission_id(), Some("cleaning_up_the_berg"));

        let shelf_markers = restored.npc_markers_for_map("SouthernShelf_P");
        assert_eq!(shelf_markers.len(), 1);
        assert_eq!(shelf_markers[0].mission_id, "cleaning_up_the_berg");
        assert_eq!(shelf_markers[0].kind, NpcMarkerKind::AvailableExclamation);

        // Importing an empty list cleanly resets the chain back to initial unlock state.
        restored.import_completed_ids(&[]);
        assert!(restored.export_completed_ids().is_empty());
        assert_eq!(
            restored.mission("my_first_gun").unwrap().status,
            CampaignMissionStatus::Available
        );
        assert_eq!(
            restored.mission("blindsided").unwrap().status,
            CampaignMissionStatus::Locked
        );
        assert_eq!(restored.active_mission_id(), Some("my_first_gun"));
    }

    #[test]
    fn campaign_runner_hydrates_from_synthetic_cooked_package_and_gracefully_falls_back() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let pkg_game = b.add_import("Core", "Package", 0, "SyntheticGame");
        let cls_mission = b.add_import("Core", "Class", pkg_game, "MissionDefinition");
        let cls_obj = b.add_import("Core", "Class", pkg_game, "MissionObjectiveDefinition");

        let grp = b.add_export(cls_pkg, "GD_Episode01", Vec::new());

        let mut obj_payload = Vec::new();
        obj_payload.extend_from_slice(&0i32.to_le_bytes());
        obj_payload.extend_from_slice(&b.str_tag("ObjectiveName", "SynthOpenLocker"));
        obj_payload.extend_from_slice(&b.str_tag("ProgressMessage", "Unlock synthetic locker"));
        obj_payload.extend_from_slice(&b.int_tag("ObjectiveCount", 1));
        obj_payload.extend_from_slice(&b.none());
        let obj1 = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_obj, "Obj_SynthOpenLocker", obj_payload)
        });

        let mut mission_payload = Vec::new();
        mission_payload.extend_from_slice(&0i32.to_le_bytes());
        mission_payload.extend_from_slice(&b.str_tag("MissionName", "Synthetic Opening Trial"));
        mission_payload.extend_from_slice(&b.str_tag("MissionSummary", "Synthetic glacier summary."));
        mission_payload.extend_from_slice(&b.str_tag("TurnInDescription", "Return to synthetic guide."));
        mission_payload.extend_from_slice(&b.int_tag("GameStage", 2));
        mission_payload.extend_from_slice(&b.int_tag("RewardExperience", 185));
        mission_payload.extend_from_slice(&b.int_tag("RewardCredits", 70));
        mission_payload.extend_from_slice(&b.array_tag("ObjectiveDefs", 1, &obj1.to_le_bytes()));
        mission_payload.extend_from_slice(&b.none());
        let _m = b.add_export_with(Export {
            outer: grp,
            ..Export::new(cls_mission, "M_Ep1_Champion", mission_payload)
        });

        let unique_dir = std::env::temp_dir().join(format!(
            "ow_campaign_hydrate_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&unique_dir);
        std::fs::create_dir_all(&unique_dir).expect("create temp cooked dir");
        std::fs::write(unique_dir.join("Startup.upk"), b.build()).expect("write synthetic Startup.upk");

        let mut runner = CampaignMissionRunner::new();
        let rev_before = runner.revision();
        let hydrated = runner.hydrate_from_cooked(&unique_dir);
        assert_eq!(hydrated, 1);
        assert!(runner.revision() > rev_before);

        let m1 = runner.mission("my_first_gun").unwrap();
        assert!(m1.hydrated_from_game_data);
        assert_eq!(m1.title, "Synthetic Opening Trial");
        assert_eq!(m1.summary, "Synthetic glacier summary.");
        assert_eq!(m1.turn_in_summary, "Return to synthetic guide.");
        assert_eq!(m1.level, 2);
        assert_eq!(m1.reward_xp, 185);
        assert_eq!(m1.reward_money, 70);
        assert_eq!(m1.objectives[0].label, "Unlock synthetic locker");
        // Waypoints and objective kinds stay intact after hydration.
        assert_eq!(m1.objectives[0].waypoint_uu, Some([360.0, 120.0, 120.0]));

        // Unmatched missions cleanly keep neutral fallbacks.
        let m2 = runner.mission("blindsided").unwrap();
        assert!(!m2.hydrated_from_game_data);
        assert_eq!(m2.title, "Glacier Passage");

        // Missing cooked folder gracefully returns 0 without panicking.
        let missing_dir = unique_dir.join("does_not_exist");
        let mut fallback_runner = CampaignMissionRunner::new();
        assert_eq!(fallback_runner.hydrate_from_cooked(&missing_dir), 0);
        assert!(!fallback_runner.mission("my_first_gun").unwrap().hydrated_from_game_data);

        let _ = std::fs::remove_dir_all(&unique_dir);
    }

    #[test]
    fn campaign_map_aliases_and_no_duplicate_turnin_objective_landmark() {
        let mut runner = CampaignMissionRunner::new();
        // Map aliases match canonical cooked names across Windows/Linux/host labels.
        assert!(!runner.npc_markers_for_map("GlacialIntro_P").is_empty());
        assert!(!runner.npc_markers_for_map("GlacialIntro.UPK").is_empty());
        assert!(!runner.npc_markers_for_map("Sanctuary").is_empty());
        assert!(campaign_map_matches("SouthernShelf_P", "SouthernShelf"));
        assert!(campaign_map_matches("Ice_P", "ThreeHornsDivide_P"));

        // Accepting and finishing `rock_paper_genocide_fire` while `active_mission_id`
        // points to an `Available` mission (`my_first_gun`) must NOT emit a duplicate
        // "objective" landmark alongside the "turnin" landmark.
        assert!(runner.accept_mission("rock_paper_genocide_fire").is_some());
        runner.record_interact("sanctuary_firing_range", "Sanctuary");
        runner.record_kill("range_target", "Sanctuary");
        assert_eq!(
            runner.mission("rock_paper_genocide_fire").unwrap().status,
            CampaignMissionStatus::ReadyToTurnIn
        );
        let _ = runner.set_active_mission("my_first_gun");
        let landmarks = runner.map_landmarks_for_map("Sanctuary");
        let turnins = landmarks.iter().filter(|l| l.kind == "turnin").count();
        let objectives = landmarks.iter().filter(|l| l.kind == "objective").count();
        assert_eq!(turnins, 1);
        assert_eq!(objectives, 0, "ReadyToTurnIn fallback must not emit duplicate objective landmark");
    }

    #[test]
    fn rock_paper_genocide_all_four_elemental_stages_dots_and_turn_in_idempotency() {
        let giver = [100.0, 200.0, 50.0];
        let range_center = [700.0, 200.0, 50.0];
        let eye_facing_marcus = [-50.0, 200.0, 50.0]; // +X faces Marcus at 150 uu
        let face_plus_x = Rotator::default();

        let mut rpg = RockPaperGenocideState::new(giver, range_center, 220.0);
        let mut range = SanctuaryRangeCombatState::empty();

        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::NotStarted);
        assert_eq!(rpg.completed_trial_count(), 0);
        assert!(!rpg.all_trials_complete());
        assert_eq!(rpg.map_landmarks()[0].kind, "eligible");

        // --- Stage 1: Fire (Flesh dummy, 1.5x multiplier, Burn DoT) ---
        let acc1 = rpg
            .try_interact_marcus(eye_facing_marcus, face_plus_x)
            .expect("accept Fire trial");
        assert!(acc1.accepted && !acc1.completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::GoToRange);
        assert!(rpg.on_player_position(range_center));
        assert_eq!(
            rpg.active_stage(),
            SanctuaryFireMissionStage::KillTargetWithFire
        );
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));

        // Wrong element (Corrosive vs Flesh) does not advance strict Fire trial.
        let wrong_fire = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Corrosive, false, 0.0, 0.0, None)
            .expect("wrong element hit still registers");
        assert!(!wrong_fire.is_effective_match);
        assert!(!wrong_fire.objective_completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        // Matching Fire hit with Burn DoT proc triggers 1.5x effectiveness and completes Fire stage.
        let good_fire = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Fire, false, 15.0, 1.0, None)
            .expect("Fire hit registers");
        assert!(good_fire.is_effective_match);
        assert!((good_fire.effectiveness_multiplier - 1.5).abs() < 1.0e-6);
        assert!((good_fire.damage_dealt - 30.0).abs() < 1.0e-3);
        assert!(good_fire.dot_or_slag_applied);
        assert!(good_fire.objective_completed);
        assert_eq!(rpg.dummy_state(), RangeDummyTrialState::ObjectiveComplete);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert_eq!(rpg.map_landmarks()[0].kind, "turnin");
        assert!(rpg.to_hud_tracker().expect("turn-in tracker").turn_in);

        // Turn in Fire at Marcus -> awards Fire XP/cash and advances active_element to Shock.
        let pay_fire = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Fire turn-in payout");
        assert_eq!(pay_fire.element, RockPaperGenocideElement::Fire);
        assert_eq!(pay_fire.reward_xp, RockPaperGenocideElement::Fire.default_reward_xp());
        assert_eq!(
            pay_fire.reward_credits,
            RockPaperGenocideElement::Fire.default_reward_credits()
        );
        assert_eq!(pay_fire.next_element, Some(RockPaperGenocideElement::Shock));
        assert!(!pay_fire.all_trials_complete);
        // Immediate duplicate try_turn_in must be rejected (idempotency: Shock is NotStarted).
        assert!(rpg.try_turn_in(eye_facing_marcus, face_plus_x).is_none());
        assert_eq!(rpg.total_xp_awarded(), pay_fire.reward_xp);
        assert_eq!(rpg.total_credits_awarded(), pay_fire.reward_credits);

        // --- Stage 2: Shock (Shielded dummy, 2.0x vs shield, Electrocute DoT) ---
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position(range_center));
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));
        let shock_dummy = range
            .combatant_by_id(RANGE_DUMMY_SHOCK_ID)
            .expect("Shock dummy spawned");
        assert_eq!(shock_dummy.armor_kind, EnemyArmorKind::Shielded);
        assert_eq!(shock_dummy.max_shield, DEFAULT_SHOCK_DUMMY_SHIELD);

        // Fire vs Shield is 0.75x and does not complete Shock trial.
        let wrong_shock = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("Fire vs shield registers");
        assert!(!wrong_shock.is_effective_match);
        assert!((wrong_shock.effectiveness_multiplier - 0.75).abs() < 1.0e-6);
        assert!(!wrong_shock.objective_completed);

        // Shock vs Shield is 2.0x and completes Shock trial with Electrocute DoT.
        let good_shock = rpg
            .register_dummy_hit(&mut range, 30.0, DamageElement::Shock, false, 18.0, 1.0, None)
            .expect("Shock hit registers");
        assert!(good_shock.is_effective_match);
        assert!((good_shock.effectiveness_multiplier - 2.0).abs() < 1.0e-6);
        assert!((good_shock.damage_dealt - 60.0).abs() < 1.0e-3);
        assert!(good_shock.dot_or_slag_applied);
        assert!(good_shock.objective_completed);
        let pay_shock = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Shock turn-in");
        assert_eq!(pay_shock.element, RockPaperGenocideElement::Shock);
        assert_eq!(pay_shock.next_element, Some(RockPaperGenocideElement::Corrosive));

        // --- Stage 3: Corrosive (Armored dummy, 1.5x vs armor, Corrode DoT) ---
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position(range_center));
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));
        let corr_dummy = range
            .combatant_by_id(RANGE_DUMMY_CORROSIVE_ID)
            .expect("Corrosive dummy spawned");
        assert_eq!(corr_dummy.armor_kind, EnemyArmorKind::Armored);

        let wrong_corr = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("Fire vs armor registers");
        assert!(!wrong_corr.is_effective_match);
        assert!((wrong_corr.effectiveness_multiplier - 0.75).abs() < 1.0e-6);
        assert!(!wrong_corr.objective_completed);

        let good_corr = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Corrosive, false, 14.0, 1.0, None)
            .expect("Corrosive hit registers");
        assert!(good_corr.is_effective_match);
        assert!((good_corr.effectiveness_multiplier - 1.5).abs() < 1.0e-6);
        assert!((good_corr.damage_dealt - 30.0).abs() < 1.0e-3);
        assert!(good_corr.dot_or_slag_applied);
        assert!(good_corr.objective_completed);
        let pay_corr = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Corrosive turn-in");
        assert_eq!(pay_corr.element, RockPaperGenocideElement::Corrosive);
        assert_eq!(pay_corr.next_element, Some(RockPaperGenocideElement::Slag));

        // --- Stage 4: Slag (Slag priming -> non-Slag 2.0x amplified follow-up) ---
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position(range_center));
        assert!(rpg.spawn_active_dummy(&mut range, range_center, Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)));

        // Non-Slag before slagging does NOT complete Slag trial.
        let unslagged_hit = rpg
            .register_dummy_hit(&mut range, 15.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged kinetic hit");
        assert!(!unslagged_hit.slag_amp_triggered);
        assert!(!unslagged_hit.objective_completed);

        // Slag hit primes SlagPrimed without completing yet.
        let slag_prime = rpg
            .register_dummy_hit(&mut range, 10.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("Slag prime hit");
        assert!(slag_prime.is_effective_match);
        assert!(slag_prime.dot_or_slag_applied);
        assert!(!slag_prime.objective_completed);
        assert_eq!(slag_prime.dummy_state, RangeDummyTrialState::SlagPrimed);
        assert!(rpg.to_hud_tracker().unwrap().lines.iter().any(|l| l.optional));

        // Non-Slag follow-up hit gets 2.0x Slag amplification and completes Slag trial!
        let slag_followup = rpg
            .register_dummy_hit(&mut range, 25.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("Slag amplified follow-up");
        assert!(slag_followup.slag_amp_triggered);
        assert!((slag_followup.effectiveness_multiplier - SLAG_DAMAGE_MULTIPLIER).abs() < 1.0e-6);
        assert!((slag_followup.damage_dealt - 50.0).abs() < 1.0e-3);
        assert!(slag_followup.objective_completed);

        let pay_slag = rpg
            .try_turn_in(eye_facing_marcus, face_plus_x)
            .expect("Slag turn-in");
        assert_eq!(pay_slag.element, RockPaperGenocideElement::Slag);
        assert_eq!(pay_slag.next_element, None);
        assert!(pay_slag.all_trials_complete);
        assert_eq!(rpg.completed_trial_count(), 4);
        assert!(rpg.all_trials_complete());
        assert!(rpg.map_landmarks().is_empty());

        // Turn-in idempotency after all 4 stages complete: repeated interactions yield None and
        // never double-credit XP or cash.
        let xp_after = rpg.total_xp_awarded();
        let cash_after = rpg.total_credits_awarded();
        assert_eq!(xp_after, 225 + 250 + 275 + 300);
        assert_eq!(cash_after, 75 + 100 + 125 + 150);
        assert!(rpg.try_turn_in(eye_facing_marcus, face_plus_x).is_none());
        assert!(rpg.try_interact_marcus(eye_facing_marcus, face_plus_x).is_none());
        assert_eq!(rpg.total_xp_awarded(), xp_after);
        assert_eq!(rpg.total_credits_awarded(), cash_after);

        // Single-stage SanctuaryFireMissionState turn-in idempotency & elemental hit helper.
        let mut single = SanctuaryFireMissionState::new(Some(synthetic_mission_def()), giver, range_center, 220.0)
            .with_require_fire(true);
        assert!(single.try_interact(eye_facing_marcus, face_plus_x).unwrap().accepted);
        assert!(single.on_player_position(range_center));
        assert!(!single.on_elemental_range_hit(DamageElement::Kinetic, false, true));
        assert!(single.on_elemental_range_hit(DamageElement::Fire, true, false));
        let first_turnin = single.try_interact(eye_facing_marcus, face_plus_x).unwrap();
        assert!(first_turnin.completed);
        assert!(single.turn_in_claimed());
        assert_eq!(single.claimed_rewards(), (395, 120));
        assert!(single.try_interact(eye_facing_marcus, face_plus_x).is_none());
    }

    #[test]
    fn range_target_auto_respawn_invulnerable_mode_and_ray_hit_registration_with_nan_guards() {
        let dummy_loc = [500.0, 0.0, 100.0];
        let mut range = SanctuaryRangeCombatState::empty();
        assert!(range.spawn_elemental_trial_dummy(
            RockPaperGenocideElement::Shock,
            dummy_loc,
            Some(1.0),
        ));

        // 1. Ray hit registration: headshot band (top 25% of capsule [18..182], top is z=182 -> z=170 is headshot).
        let headshot = range
            .register_ray_hit(
                [0.0, 0.0, 170.0],
                [1.0, 0.0, 0.0],
                1000.0,
                40.0,
                DamageElement::Shock,
                20.0,
                1.0,
            )
            .expect("ray must hit Shock dummy head");
        assert_eq!(headshot.target_id, RANGE_DUMMY_SHOCK_ID);
        assert!(headshot.is_headshot);
        assert!(headshot.damage_event.is_critical);
        assert!(headshot.damage_event.shield_broken); // 40 * 2.0 crit * 2.0 shock vs 100 shield breaks shield!
        assert!(range.total_hits_registered() >= 1);

        // 2. Lethal body shot kills dummy; dead dummy refuses further hits and clears active DoTs.
        let kill_shot = range
            .register_ray_hit(
                [0.0, 0.0, 100.0],
                [1.0, 0.0, 0.0],
                1000.0,
                500.0,
                DamageElement::Fire,
                30.0,
                1.0,
            )
            .expect("lethal body ray hit");
        assert!(!kill_shot.is_headshot);
        assert!(kill_shot.damage_event.killed);
        assert!(kill_shot.kill_event.is_some());
        let dead_dummy = range.combatant_by_id(RANGE_DUMMY_SHOCK_ID).unwrap();
        assert!(!dead_dummy.can_take_hits());
        assert!(!dead_dummy.is_burning() && !dead_dummy.is_electrocuted());
        // Dead dummy takes no ray hits while waiting to respawn.
        assert!(
            range
                .register_ray_hit(
                    [0.0, 0.0, 100.0],
                    [1.0, 0.0, 0.0],
                    1000.0,
                    50.0,
                    DamageElement::Kinetic,
                    0.0,
                    0.0,
                )
                .is_none()
        );

        // 3. Stepping past respawn_delay_sec (1.0 s in 0.25 s steps) revives dummy with full HP/shield
        //    and zero residual DoTs.
        for _ in 0..4 {
            range.step(0.25, [0.0, 0.0, 100.0], true);
        }
        let revived = range.combatant_by_id(RANGE_DUMMY_SHOCK_ID).unwrap();
        assert!(revived.can_take_hits());
        assert_eq!(revived.hp, revived.max_hp);
        assert_eq!(revived.shield, revived.max_shield);
        assert_eq!(revived.respawn_count, 1);
        assert_eq!(range.total_respawns(), 1);
        assert!(!revived.is_burning() && !revived.is_electrocuted());

        // 4. Invulnerable range-test mode preserves HP/shield while still emitting damage events.
        let invuln_dummy = SanctuaryRangeCombatant::new_target_dummy([800.0, 0.0, 100.0])
            .with_shield(50.0)
            .with_invulnerable(true);
        assert!(range.spawn_combatant(invuln_dummy));
        let ev = range
            .apply_elemental_damage(
                RANGE_TARGET_DUMMY_ID,
                200.0,
                DamageElement::Fire,
                true,
                0.0,
                0.0,
                None,
            )
            .expect("invulnerable target still emits damage event");
        assert!(!ev.killed);
        assert!(ev.amount > 0.0);
        let after_invuln = range.combatant_by_id(RANGE_TARGET_DUMMY_ID).unwrap();
        assert!(after_invuln.alive);
        assert_eq!(after_invuln.hp, after_invuln.max_hp);
        assert_eq!(after_invuln.shield, after_invuln.max_shield);

        // 5. NaN / Inf / zero-dir / non-positive range guards.
        assert!(
            range
                .register_ray_hit([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 500.0, 10.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        assert!(
            range
                .register_ray_hit([0.0, 0.0, 100.0], [0.0, 0.0, 0.0], 500.0, 10.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        assert!(
            range
                .register_ray_hit([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], f64::INFINITY, 10.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        assert!(
            range
                .register_ray_hit([0.0, 0.0, 100.0], [1.0, 0.0, 0.0], 500.0, -5.0, DamageElement::Kinetic, 0.0, 0.0)
                .is_none()
        );
        // Non-finite respawn delay is sanitized to None.
        let bad_respawn = SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            .with_respawn_delay(f32::NAN)
            .sanitized();
        assert_eq!(bad_respawn.respawn_delay_sec, None);
    }

    #[test]
    fn play_slice_live_telemetry_milestones_elemental_trials_and_fall_revocation() {
        let mut obs = PlaySliceGateObserver::new();
        let t0 = obs.telemetry_snapshot();
        assert_eq!(t0.passed_count, 0);
        assert_eq!(t0.total_count, 14);
        assert_eq!(t0.next_pending_link, Some(PlaySliceLink::L1SpawnMaya));
        assert_eq!(t0.last_completed_link, None);
        assert!(t0.compact_hud_line().contains("SLICE 0/14"));

        // Step 1: spawn Maya (L1)
        let mut snap = Snapshot::default();
        snap.view = Some(crate::sim::ViewPose {
            eye: [0.0, 0.0, 100.0],
            rotation: Rotator::default(),
            fly: false,
        });
        obs.observe_snapshot(&snap);
        let ev1 = obs.drain_milestone_events();
        assert_eq!(ev1.len(), 1);
        assert_eq!(ev1[0].link, PlaySliceLink::L1SpawnMaya);
        assert_eq!(ev1[0].step, 1);

        // Step 2: walk 50 uu (L2)
        snap.view.as_mut().unwrap().eye = [50.0, 0.0, 100.0];
        obs.observe_snapshot(&snap);
        let ev2 = obs.drain_milestone_events();
        assert_eq!(ev2.len(), 1);
        assert_eq!(ev2[0].link, PlaySliceLink::L2WalkAndCollide);
        assert_eq!(ev2[0].step, 2);

        // Feed firing-range & elemental trial progress into live telemetry.
        let mut range = SanctuaryRangeCombatState::empty();
        range.spawn_elemental_trial_dummy(RockPaperGenocideElement::Fire, [300.0, 0.0, 100.0], Some(0.25));
        let mut rpg = RockPaperGenocideState::new([0.0, 0.0, 100.0], [300.0, 0.0, 100.0], 200.0);
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position([300.0, 0.0, 100.0]));
        assert!(rpg.register_dummy_hit(&mut range, 250.0, DamageElement::Fire, false, 20.0, 1.0, None).is_some());
        range.step(0.25, [0.0, 0.0, 100.0], true); // dummy respawns
        assert!(rpg.try_turn_in([-100.0, 0.0, 100.0], Rotator::default()).is_some());

        obs.observe_range_state(&range);
        obs.observe_elemental_trials(&rpg);
        let t_mid = obs.telemetry_snapshot();
        assert_eq!(t_mid.passed_count, 4); // L1, L2, L9, L10
        assert_eq!(t_mid.elemental_trials_completed, 1);
        assert_eq!(t_mid.range_hits_recorded, 1);
        assert_eq!(t_mid.range_respawns_recorded, 1);
        assert!(t_mid.compact_hud_line().contains("SLICE 4/14"));
        assert!(t_mid.compact_hud_line().contains("elem: 1/4"));
        assert!(t_mid.format_milestone_log().contains("L9 mission_accept"));

        // Fall-through must revoke L2 from live telemetry & completed order.
        snap.view.as_mut().unwrap().eye = [50.0, 0.0, (PLAY_SLICE_FALL_FLOOR_Z_UU - 10.0) as f32];
        obs.observe_snapshot(&snap);
        let t_fall = obs.telemetry_snapshot();
        assert!(t_fall.saw_fall_through);
        assert!(!obs.is_passed(PlaySliceLink::L2WalkAndCollide));
        assert!(!t_fall.completed_links_in_order.contains(&PlaySliceLink::L2WalkAndCollide));
        assert_eq!(t_fall.next_pending_link, Some(PlaySliceLink::L2WalkAndCollide));
    }

    #[test]
    fn wd8_chained_four_stage_full_playthrough_rewards_and_borrowed_weapon_cleanup() {
        // Synthetic discovered anchors (zero real Sanctuary coords; AGENTS.md rule 1).
        let marcus = [120.0, 40.0, 10.0];
        let range_booth = [520.0, 40.0, 10.0];
        let target_dummy = [920.0, 40.0, 10.0];
        let eye_facing_marcus = [-30.0, 40.0, 10.0]; // +X faces Marcus at 150 uu
        let face_plus_x = Rotator::default();

        let anchors =
            SanctuaryMissionAnchors::discovered(marcus, target_dummy, range_booth, 180.0)
                .expect("valid synthetic anchors");
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        assert!(rpg.has_discovered_anchors());
        assert_eq!(rpg.progression_mode(), RockPaperGenocideProgressionMode::ChainedFourStage);
        assert!(rpg.require_kill());
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert_eq!(rpg.stage_number(), 1);
        assert_eq!(rpg.total_stages(), 4);
        assert_eq!(rpg.stage_checklist_tag(), "1/4");
        assert!(rpg.active_borrowed_weapon().is_none());
        assert!(!rpg.completion_persisted());
        assert_eq!(
            rpg.aim_prompt(eye_facing_marcus, face_plus_x).as_deref(),
            Some("Accept Mission")
        );

        // 1. Accept at Marcus -> grants Stage 1 Fire pistol & spawns non-hostile Fire dummy.
        let accept = rpg
            .try_interact_marcus_with_range(eye_facing_marcus, face_plus_x, &mut range)
            .expect("accept at Marcus");
        assert!(accept.accepted && !accept.completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::GoToRange);
        let fire_spec = rpg
            .active_borrowed_weapon()
            .expect("Stage 1 borrowed Fire pistol active");
        assert_eq!(fire_spec.item_id, BORROWED_WEAPON_FIRE_ID);
        assert_eq!(fire_spec.element, DamageElement::Fire);
        assert_eq!(fire_spec.balance_path, Some(SANCTUARY_FIRE_MISSION_WEAPON_PATH));
        assert!(!fire_spec.requires_non_slag_swap);
        let fire_slot = fire_spec.to_loadout_slot(8);
        assert!(fire_slot.mission_weapon);
        assert_eq!(fire_slot.card_element.as_deref(), Some("fire"));
        assert_eq!(
            fire_slot.stats.firing_profile.element,
            FiringDamageElement::Fire
        );
        let actions_accept = rpg.drain_borrowed_weapon_actions();
        assert_eq!(actions_accept.len(), 1);
        assert!(matches!(
            actions_accept[0],
            BorrowedWeaponAction::Grant(ref s) if s.item_id == BORROWED_WEAPON_FIRE_ID
        ));

        // Enter firing range booth -> activates Stage 1 Fire (1/4).
        assert!(rpg.on_player_position_with_range(range_booth, &mut range));
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        let d_fire = range
            .combatant_by_id(RANGE_DUMMY_FIRE_ID)
            .expect("Fire dummy spawned at anchor");
        assert_eq!(d_fire.location, target_dummy);
        assert_eq!(d_fire.armor_kind, EnemyArmorKind::Flesh);
        assert!(!d_fire.hostile && !d_fire.can_attack);

        // Stage 1: Non-lethal Fire hit does NOT complete (require_kill == true); Fire kill advances to Shock (2/4).
        let fire_chip = rpg
            .register_dummy_hit(&mut range, 40.0, DamageElement::Fire, false, 18.0, 1.0, None)
            .expect("Fire chip hit");
        assert!(fire_chip.is_effective_match);
        assert!(!fire_chip.objective_completed);
        assert!(!fire_chip.dummy_killed);
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);

        let fire_kill = rpg
            .register_dummy_hit(&mut range, 100.0, DamageElement::Fire, false, 18.0, 1.0, None)
            .expect("Fire kill hit");
        assert!(fire_kill.objective_completed);
        assert!(fire_kill.dummy_killed);
        assert_eq!(
            fire_kill.advanced_to_next_element,
            Some(RockPaperGenocideElement::Shock)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        assert_eq!(rpg.stage_number(), 2);
        assert_eq!(rpg.stage_checklist_tag(), "2/4");
        assert_eq!(rpg.completed_stage_count(), 1);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        let swap_1_to_2 = rpg.drain_borrowed_weapon_actions();
        assert_eq!(swap_1_to_2.len(), 2);
        assert!(matches!(
            swap_1_to_2[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_FIRE_ID,
                trial: RockPaperGenocideElement::Fire
            }
        ));
        assert!(matches!(
            swap_1_to_2[1],
            BorrowedWeaponAction::Grant(ref s) if s.item_id == BORROWED_WEAPON_SHOCK_ID
        ));
        assert_eq!(range.combatants().len(), 1);
        let d_shock = range
            .combatant_by_id(RANGE_DUMMY_SHOCK_ID)
            .expect("Shock dummy spawned");
        assert_eq!(d_shock.armor_kind, EnemyArmorKind::Shielded);
        assert_eq!(d_shock.max_shield, DEFAULT_SHOCK_DUMMY_SHIELD);
        assert!(!d_shock.hostile && !d_shock.can_attack);

        // Stage 2: Shock strips shield first, then Shock kill advances to Corrosive (3/4).
        let shock_break = rpg
            .register_dummy_hit(&mut range, 60.0, DamageElement::Shock, false, 18.0, 1.0, None)
            .expect("Shock shield-break hit");
        assert!(shock_break.is_effective_match);
        assert!(shock_break.shield_broken);
        assert!(!shock_break.objective_completed);
        assert!(!shock_break.dummy_killed);
        assert_eq!(rpg.record(RockPaperGenocideElement::Shock).shield_breaks, 1);

        let shock_kill = rpg
            .register_dummy_hit(&mut range, 150.0, DamageElement::Shock, false, 18.0, 1.0, None)
            .expect("Shock kill hit");
        assert!(shock_kill.objective_completed);
        assert!(shock_kill.dummy_killed);
        assert_eq!(
            shock_kill.advanced_to_next_element,
            Some(RockPaperGenocideElement::Corrosive)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Corrosive);
        assert_eq!(rpg.stage_checklist_tag(), "3/4");
        assert_eq!(rpg.completed_stage_count(), 2);

        let swap_2_to_3 = rpg.drain_borrowed_weapon_actions();
        assert_eq!(swap_2_to_3.len(), 2);
        assert!(matches!(
            swap_2_to_3[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_SHOCK_ID,
                ..
            }
        ));
        assert!(matches!(
            swap_2_to_3[1],
            BorrowedWeaponAction::Grant(ref s) if s.item_id == BORROWED_WEAPON_CORROSIVE_ID
        ));
        let d_corr = range
            .combatant_by_id(RANGE_DUMMY_CORROSIVE_ID)
            .expect("Corrosive dummy spawned");
        assert_eq!(d_corr.armor_kind, EnemyArmorKind::Armored);
        assert!(!d_corr.hostile && !d_corr.can_attack);

        // Stage 3: Corrosive armor kill advances to Slag (4/4).
        let corr_chip = rpg
            .register_dummy_hit(&mut range, 40.0, DamageElement::Corrosive, false, 16.0, 1.0, None)
            .expect("Corrosive chip hit");
        assert!(corr_chip.is_effective_match);
        assert!((corr_chip.effectiveness_multiplier - 1.5).abs() < 1.0e-6);
        assert!(!corr_chip.objective_completed);

        let corr_kill = rpg
            .register_dummy_hit(&mut range, 100.0, DamageElement::Corrosive, false, 16.0, 1.0, None)
            .expect("Corrosive kill hit");
        assert!(corr_kill.objective_completed);
        assert!(corr_kill.dummy_killed);
        assert_eq!(
            corr_kill.advanced_to_next_element,
            Some(RockPaperGenocideElement::Slag)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Slag);
        assert_eq!(rpg.stage_checklist_tag(), "4/4");
        assert_eq!(rpg.completed_stage_count(), 3);

        let swap_3_to_4 = rpg.drain_borrowed_weapon_actions();
        assert_eq!(swap_3_to_4.len(), 2);
        assert!(matches!(
            swap_3_to_4[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_CORROSIVE_ID,
                ..
            }
        ));
        assert!(matches!(
            swap_3_to_4[1],
            BorrowedWeaponAction::Grant(ref s)
                if s.item_id == BORROWED_WEAPON_SLAG_ID && s.requires_non_slag_swap
        ));
        let slag_spec = rpg.active_borrowed_weapon().expect("Stage 4 Slag pistol");
        assert!(slag_spec.requires_non_slag_swap);
        assert!(slag_spec.usage_instruction.to_ascii_lowercase().contains("swap"));

        // Stage 4: Slag prime -> non-Slag amplified follow-up kill -> ReadyToTurnIn.
        let slag_prime = rpg
            .register_dummy_hit(&mut range, slag_spec.base_damage, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("Slag prime hit");
        assert!(slag_prime.is_effective_match);
        assert!(slag_prime.dot_or_slag_applied);
        assert!(!slag_prime.objective_completed);
        assert_eq!(slag_prime.dummy_state, RangeDummyTrialState::SlagPrimed);

        let slag_kill = rpg
            .register_dummy_hit(&mut range, 100.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("Slag amplified follow-up kill");
        assert!(slag_kill.slag_amp_triggered);
        assert!((slag_kill.effectiveness_multiplier - SLAG_DAMAGE_MULTIPLIER).abs() < 1.0e-6);
        assert!(slag_kill.dummy_killed);
        assert!(slag_kill.objective_completed);
        assert_eq!(slag_kill.advanced_to_next_element, None);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert_eq!(rpg.completed_stage_count(), 4);
        assert!(!rpg.completion_persisted());

        let checklist = rpg.stage_checklist();
        assert_eq!(checklist.len(), 4);
        assert!(checklist.iter().all(|c| c.completed));
        let hud = rpg.to_hud_tracker().expect("turn-in HUD tracker");
        assert!(hud.turn_in);
        assert!(hud.mission.contains("4/4"));
        let log_view = rpg.to_mission_log_view();
        assert_eq!(log_view.objectives.len(), 5); // 4 stages + Turn In
        assert_eq!(log_view.active_mission_reward_xp, 225 + 250 + 275 + 300);
        assert_eq!(log_view.active_mission_reward_credits, 75 + 100 + 125 + 150);

        // Turn In at Marcus -> awards combined XP/cash, reclaims borrowed Slag pistol, persists completion.
        let payout = rpg
            .try_turn_in_with_range(eye_facing_marcus, face_plus_x, &mut range)
            .expect("final Marcus turn-in");
        assert_eq!(payout.reward_xp, 1050);
        assert_eq!(payout.reward_credits, 450);
        assert!(payout.all_trials_complete);
        assert_eq!(payout.reclaimed_weapon_id, Some(BORROWED_WEAPON_SLAG_ID));
        assert!(rpg.all_trials_complete());
        assert!(rpg.completion_persisted());
        assert!(rpg.turn_in_claimed());
        assert_eq!(rpg.claimed_rewards(), (1050, 450));
        assert!(rpg.active_borrowed_weapon().is_none());
        let reclaim_final = rpg.drain_borrowed_weapon_actions();
        assert_eq!(reclaim_final.len(), 1);
        assert!(matches!(
            reclaim_final[0],
            BorrowedWeaponAction::Reclaim {
                item_id: BORROWED_WEAPON_SLAG_ID,
                trial: RockPaperGenocideElement::Slag
            }
        ));
        assert!(range.combatants().is_empty());
        assert!(rpg.active_waypoint().is_none());
        assert!(rpg.to_hud_tracker().is_none());
        assert!(rpg.map_landmarks().is_empty());

        // Persistence round-trip preserves completion_persisted and prevents re-accept/double payout.
        let exported = rpg.export_save_records();
        assert_eq!(exported.len(), 4);
        let mut restored = RockPaperGenocideState::new_chained_four_stage(
            SanctuaryMissionAnchors::synthetic_fallback(),
        );
        assert!(restored.restore_from_save_records(&exported));
        assert!(restored.all_trials_complete());
        assert!(restored.completion_persisted());
        assert!(restored.active_borrowed_weapon().is_none());
        assert!(!restored.accept_active_trial());
        assert!(restored.try_interact_marcus(eye_facing_marcus, face_plus_x).is_none());
    }

    #[test]
    fn wd8_wrong_element_hits_and_kills_emit_hint_without_advancing_or_stalling() {
        let anchors = SanctuaryMissionAnchors::synthetic_fallback();
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position_with_range(anchors.range_zone_center, &mut range));
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);

        // 1. Non-lethal wrong-element hit (Shock during Fire stage) emits hint and never advances.
        let bad_hit = rpg
            .register_dummy_hit(&mut range, 25.0, DamageElement::Shock, false, 15.0, 1.0, None)
            .expect("wrong-element chip hit");
        assert!(!bad_hit.is_effective_match);
        assert!(!bad_hit.objective_completed);
        assert!(bad_hit.wrong_element_hint.is_some());
        assert!(rpg.last_hint().is_some());
        assert_eq!(rpg.record(RockPaperGenocideElement::Fire).wrong_element_hits, 1);
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert!(
            rpg.to_hud_tracker()
                .expect("HUD tracker shows corrective hint")
                .lines
                .iter()
                .any(|l| l.optional && l.text.contains("Wrong element"))
        );

        // 2. Lethal wrong-element kill (Kinetic 500 during Fire stage) must NOT advance AND must
        //    reset the Fire dummy cleanly so the range never stalls.
        let bad_kill = rpg
            .register_dummy_hit(&mut range, 500.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("wrong-element lethal hit");
        assert!(!bad_kill.is_effective_match);
        assert!(!bad_kill.objective_completed);
        assert!(bad_kill.dummy_killed);
        assert!(bad_kill.dummy_reset_for_retry);
        assert!(bad_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        let revived_fire = range
            .combatant_by_id(RANGE_DUMMY_FIRE_ID)
            .expect("Fire dummy reset immediately");
        assert!(revived_fire.alive && revived_fire.can_take_hits());
        assert_eq!(revived_fire.hp, revived_fire.max_hp);
        assert!(!revived_fire.is_electrocuted());
        assert!(
            range.drain_kill_events().is_empty(),
            "rejected wrong-element dummy kill must not leak a stale RangeKillEvent"
        );

        // 3. Burn DoT kill via `range.step` + `on_range_kill` cleanly advances Fire -> Shock!
        let _ = rpg.register_dummy_hit(&mut range, 75.0, DamageElement::Fire, false, 120.0, 1.0, None);
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Fire);
        let mut dot_kills = Vec::new();
        for _ in 0..8 {
            let attacks = range.step(0.25, [0.0, 0.0, 0.0], true);
            assert!(attacks.is_empty());
            dot_kills.extend(range.drain_kill_events());
            if !dot_kills.is_empty() {
                break;
            }
        }
        assert_eq!(dot_kills.len(), 1);
        assert_eq!(dot_kills[0].killing_element, DamageElement::Fire);
        let dot_fb = rpg
            .on_range_kill(&mut range, &dot_kills[0])
            .expect("Burn DoT kill completes Fire stage");
        assert!(dot_fb.objective_completed);
        assert_eq!(
            dot_fb.advanced_to_next_element,
            Some(RockPaperGenocideElement::Shock)
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        // Re-delivering the same kill event is strictly idempotent.
        assert!(rpg.on_range_kill(&mut range, &dot_kills[0]).is_none());

        // 4. Wrong-element lethal kill on Stage 2 (Fire vs Shielded Shock dummy) resets shield + HP.
        let bad_shock_kill = rpg
            .register_dummy_hit(&mut range, 600.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("wrong Fire kill on Shock dummy");
        assert!(!bad_shock_kill.objective_completed);
        assert!(bad_shock_kill.dummy_reset_for_retry);
        assert!(bad_shock_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Shock);
        let revived_shock = range
            .combatant_by_id(RANGE_DUMMY_SHOCK_ID)
            .expect("Shock dummy reset");
        assert!(revived_shock.alive);
        assert_eq!(revived_shock.shield, DEFAULT_SHOCK_DUMMY_SHIELD);
        assert_eq!(revived_shock.hp, revived_shock.max_hp);
    }

    #[test]
    fn wd8_slag_stage_rejects_unslagged_and_pure_slag_kills_until_primed_followup() {
        let anchors = SanctuaryMissionAnchors::synthetic_fallback();
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();
        rpg.force_stage(
            RockPaperGenocideElement::Slag,
            SanctuaryFireMissionStage::KillTargetWithFire,
        );
        assert!(rpg.spawn_active_dummy_at_anchor(&mut range, None));

        // 1. Single unslagged non-Slag shot does NOT complete Slag stage.
        let unslagged_chip = rpg
            .register_dummy_hit(&mut range, 30.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged chip");
        assert!(!unslagged_chip.slag_amp_triggered);
        assert!(!unslagged_chip.objective_completed);
        assert!(unslagged_chip.wrong_element_hint.is_some());
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        // 2. Massive unslagged one-shot kill does NOT complete Slag stage and resets dummy cleanly.
        let unslagged_kill = rpg
            .register_dummy_hit(&mut range, 1000.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged lethal shot");
        assert!(!unslagged_kill.slag_amp_triggered);
        assert!(!unslagged_kill.objective_completed);
        assert!(unslagged_kill.dummy_killed);
        assert!(unslagged_kill.dummy_reset_for_retry);
        assert!(unslagged_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(range.combatant_by_id(RANGE_DUMMY_SLAG_ID).unwrap().alive);

        // 3. Killing the dummy with pure Slag (without swapping to non-Slag) does NOT complete.
        let pure_slag_kill = rpg
            .register_dummy_hit(&mut range, 1000.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("pure slag lethal shot");
        assert!(!pure_slag_kill.slag_amp_triggered);
        assert!(!pure_slag_kill.objective_completed);
        assert!(pure_slag_kill.dummy_reset_for_retry);
        assert!(pure_slag_kill.wrong_element_hint.is_some());
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::KillTargetWithFire);

        // 4. Slag prime -> expire Slag debuff -> `sync_with_range` clears `SlagPrimed` cleanly.
        let prime1 = rpg
            .register_dummy_hit(&mut range, 24.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("first slag prime");
        assert_eq!(prime1.dummy_state, RangeDummyTrialState::SlagPrimed);
        assert!(!prime1.objective_completed);
        for _ in 0..36 {
            let _ = range.step(0.25, [0.0, 0.0, 0.0], true);
        }
        rpg.sync_with_range(&mut range);
        assert_eq!(
            rpg.dummy_state(),
            RangeDummyTrialState::ElementalActive(RockPaperGenocideElement::Slag)
        );

        // 5. Re-prime with Slag -> non-Slag amplified non-lethal hit -> non-Slag amplified kill completes!
        let prime2 = rpg
            .register_dummy_hit(&mut range, 24.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("second slag prime");
        assert_eq!(prime2.dummy_state, RangeDummyTrialState::SlagPrimed);
        let amp_chip = rpg
            .register_dummy_hit(&mut range, 20.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("amplified non-lethal hit");
        assert!(amp_chip.slag_amp_triggered);
        assert!((amp_chip.damage_dealt - 40.0).abs() < 1.0e-3);
        assert!(!amp_chip.objective_completed);

        let amp_kill = rpg
            .register_dummy_hit(&mut range, 80.0, DamageElement::Fire, false, 0.0, 0.0, None)
            .expect("amplified follow-up kill");
        assert!(amp_kill.slag_amp_triggered);
        assert!((amp_kill.effectiveness_multiplier - 3.0).abs() < 1.0e-6); // 1.5 Fire vs Flesh * 2.0 Slag
        assert!(amp_kill.dummy_killed);
        assert!(amp_kill.objective_completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
    }

    #[test]
    fn wd8_target_dummy_strictly_non_hostile_across_all_four_stages_and_sanctuary_safe_hub() {
        let anchors = SanctuaryMissionAnchors::synthetic_fallback();
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        // Seed a stray hostile skirmisher and verify Sanctuary safe-hub cleanup removes it.
        assert!(range.spawn_hostile_skirmisher([650.0, 0.0, 0.0]));
        assert!(range.has_hostile_combatants());
        assert!(rpg.accept_active_trial());
        assert!(rpg.on_player_position_with_range(anchors.range_zone_center, &mut range));
        assert!(!range.has_hostile_combatants());

        // Tampering with a non-hostile target dummy's attack fields is scrubbed by `sanitized()`.
        let mut tampered = SanctuaryRangeCombatant::new_elemental_trial_dummy(
            RockPaperGenocideElement::Fire,
            anchors.target_dummy,
        );
        tampered.can_attack = true;
        tampered.attack_damage = 99.0;
        tampered.melee_combat_ai = true;
        tampered.can_leap = true;
        tampered.can_throw_rock = true;
        let scrubbed = tampered.sanitized();
        assert!(!scrubbed.hostile);
        assert!(!scrubbed.can_attack);
        assert!(scrubbed.is_non_hostile_dummy());
        assert_eq!(scrubbed.attack_damage, 0.0);
        assert!(!scrubbed.melee_combat_ai && !scrubbed.can_leap && !scrubbed.can_throw_rock);

        // Verify strictly non-hostile (`can_attack == false`) and zero emitted attacks across all 4 stages.
        for expected_elem in RockPaperGenocideElement::ALL {
            assert_eq!(rpg.active_element(), expected_elem);
            let dummy = range
                .combatant_by_id(expected_elem.dummy_id())
                .expect("active stage dummy present");
            assert!(!dummy.hostile, "stage {:?} dummy must not be hostile", expected_elem);
            assert!(!dummy.can_attack, "stage {:?} dummy must have can_attack == false", expected_elem);
            assert!(dummy.is_non_hostile_dummy());
            assert_eq!(dummy.attack_damage, 0.0);
            assert_eq!(dummy.ai_behavior, EnemyAiBehavior::StationaryDummy);

            // Stand right beside the dummy for 5 full seconds: zero attacks ever emitted.
            let point_blank = [dummy.location[0] - 40.0, dummy.location[1], dummy.location[2]];
            for _ in 0..20 {
                let attacks = range.step(0.25, point_blank, true);
                assert!(
                    attacks.is_empty(),
                    "Sanctuary dummy {:?} must never attack player",
                    expected_elem
                );
            }

            // Advance cleanly to next stage.
            if expected_elem == RockPaperGenocideElement::Slag {
                let _ = rpg.register_dummy_hit(&mut range, 20.0, DamageElement::Slag, false, 0.0, 1.0, None);
                let _ = rpg.register_dummy_hit(&mut range, 250.0, DamageElement::Kinetic, false, 0.0, 0.0, None);
            } else {
                let elem = expected_elem.required_element();
                let _ = rpg.register_dummy_hit(&mut range, 400.0, elem, false, 0.0, 0.0, None);
            }
        }
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!range.has_hostile_combatants());
    }

    #[test]
    fn wd8_deterministic_anchor_wiring_nan_guards_and_waypoint_switching() {
        // Invalid anchor coordinates / non-positive radius are rejected cleanly.
        let origin = [0.0, 0.0, 0.0];
        let sample_dummy = [100.0, 0.0, 0.0];
        let sample_booth = [50.0, 0.0, 0.0];
        assert!(SanctuaryMissionAnchors::discovered([f64::NAN, 0.0, 0.0], sample_dummy, sample_booth, 200.0).is_none());
        assert!(SanctuaryMissionAnchors::discovered(origin, [f64::INFINITY, 0.0, 0.0], sample_booth, 200.0).is_none());
        assert!(SanctuaryMissionAnchors::discovered(origin, sample_dummy, sample_booth, 0.0).is_none());
        assert!(SanctuaryMissionAnchors::from_marcus_and_dummy(origin, sample_dummy, -10.0).is_none());

        let fallback = SanctuaryMissionAnchors::synthetic_fallback();
        assert!(!fallback.discovered);
        assert!(fallback.is_valid());

        // Distinct synthetic discovered anchors for Marcus counter, firing booth, and TargetDummy rail.
        let marcus_pos = [1000.0, -500.0, 200.0];
        let booth_pos = [1400.0, -500.0, 200.0];
        let dummy_pos = [1850.0, -500.0, 200.0];
        let eye_facing_marcus = [850.0, -500.0, 200.0];
        let face_plus_x = Rotator::default();

        let anchors = SanctuaryMissionAnchors::discovered(marcus_pos, dummy_pos, booth_pos, 150.0)
            .expect("discovered anchors");
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors);
        let mut range = SanctuaryRangeCombatState::empty();

        assert_eq!(rpg.giver_location(), marcus_pos);
        assert_eq!(rpg.range_center(), booth_pos);
        assert_eq!(rpg.target_dummy_location(), dummy_pos);
        assert_eq!(rpg.range_radius(), 150.0);

        // 1. Before accept: waypoint points to Marcus counter (`MarcusAccept`, "eligible").
        let wp_accept = rpg.active_waypoint().expect("accept waypoint");
        assert_eq!(wp_accept.target, RockPaperGenocideWaypointTarget::MarcusAccept);
        assert_eq!(wp_accept.world_pos, marcus_pos);
        assert_eq!(wp_accept.landmark_kind, "eligible");
        assert_eq!(
            rpg.active_waypoint_world_uu(),
            Some([1000.0_f32, -500.0, 200.0])
        );

        // 2. After accept (`GoToRange`): waypoint points to firing booth (`range_zone_center`).
        assert!(rpg.try_interact_marcus_with_range(eye_facing_marcus, face_plus_x, &mut range).is_some());
        let wp_booth = rpg.active_waypoint().expect("go-to-range waypoint");
        assert_eq!(
            wp_booth.target,
            RockPaperGenocideWaypointTarget::TargetDummy(RockPaperGenocideElement::Fire)
        );
        assert_eq!(wp_booth.world_pos, booth_pos);
        assert_eq!(wp_booth.landmark_kind, "objective");

        // 3. Inside range (`KillTargetWithFire`): waypoint pins directly onto TargetDummy across all 4 stages!
        assert!(rpg.on_player_position_with_range(booth_pos, &mut range));
        for elem in RockPaperGenocideElement::ALL {
            let wp_dummy = rpg.active_waypoint().expect("target dummy waypoint");
            assert_eq!(
                wp_dummy.target,
                RockPaperGenocideWaypointTarget::TargetDummy(elem)
            );
            assert_eq!(wp_dummy.world_pos, dummy_pos);
            assert_eq!(wp_dummy.landmark_kind, "objective");
            assert_eq!(
                range.combatant_by_id(elem.dummy_id()).unwrap().location,
                dummy_pos
            );
            if elem == RockPaperGenocideElement::Slag {
                let _ = rpg.register_dummy_hit(&mut range, 20.0, DamageElement::Slag, false, 0.0, 1.0, None);
                let _ = rpg.register_dummy_hit(&mut range, 250.0, DamageElement::Kinetic, false, 0.0, 0.0, None);
            } else {
                let _ = rpg.register_dummy_hit(&mut range, 400.0, elem.required_element(), false, 0.0, 0.0, None);
            }
        }

        // 4. ReadyToTurnIn: waypoint switches back to Marcus counter (`MarcusTurnIn`, "turnin").
        let wp_turnin = rpg.active_waypoint().expect("turn-in waypoint");
        assert_eq!(wp_turnin.target, RockPaperGenocideWaypointTarget::MarcusTurnIn);
        assert_eq!(wp_turnin.world_pos, marcus_pos);
        assert_eq!(wp_turnin.landmark_kind, "turnin");
        assert_eq!(rpg.map_landmarks()[0].kind, "turnin");

        // 5. Mid-save restore check using `SANCTUARY_SLAG_MISSION_AMP_ALIAS` (stock BL2 Amp path).
        let mut partial_save = rpg.export_save_records();
        partial_save[3].mission_path = SANCTUARY_SLAG_MISSION_AMP_ALIAS.to_string();
        let mut resumed = RockPaperGenocideState::new_chained_four_stage(anchors);
        assert!(resumed.restore_from_save_records(&partial_save));
        assert_eq!(resumed.active_element(), RockPaperGenocideElement::Slag);
        assert_eq!(resumed.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!resumed.completion_persisted());
        assert_eq!(
            resumed.active_waypoint().unwrap().target,
            RockPaperGenocideWaypointTarget::MarcusTurnIn
        );

        // 6. After Turn In: waypoint clears (`None`).
        assert!(rpg.try_turn_in_with_range(eye_facing_marcus, face_plus_x, &mut range).is_some());
        assert!(rpg.active_waypoint().is_none());
        assert!(rpg.active_waypoint_world_uu().is_none());
    }

    // --------------------------------------------------------------------------------------------
    // Wave 5B (lane P5-18) Synthetic Unit Tests: Sanctuary Hub Director & RPG Ground-Truth Polish
    // --------------------------------------------------------------------------------------------

    #[test]
    fn p5_18_rpg_cooked_weapon_paths_dynamic_anchors_and_turn_in_gate() {
        // Every stage exposes its cooked Startup.upk MissionWeaponBalanceDefinition path and
        // Sanctuary_Dynamic.upk dummy archetype + damage type comparison path.
        assert_eq!(
            RockPaperGenocideElement::Fire.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_FIRE_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Shock.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_SHOCK_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Corrosive.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_CORROSIVE_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Slag.borrowed_weapon_spec().balance_path,
            Some(SANCTUARY_SLAG_MISSION_WEAPON_PATH)
        );
        assert_eq!(
            RockPaperGenocideElement::Shock.dummy_archetype_path(),
            "GD_TargetDummy_Shield.Character.Pawn_TargetDummy_Shield"
        );
        assert_eq!(
            RockPaperGenocideElement::Corrosive.dummy_archetype_path(),
            "GD_TargetDummyBot.Character.Pawn_TargetDummyBot"
        );
        assert_eq!(
            RockPaperGenocideElement::Slag.required_damage_type_path(),
            "GD_Amp.DamageType.DmgType_Amp_Impact"
        );

        // Dynamic anchor discovery from synthetic runtime actor candidates (zero hardcoded map coords).
        let synthetic_actors = vec![
            SanctuaryAnchorCandidate {
                object_or_archetype: "GD_Marcus.Character.Pawn_Marcus".to_string(),
                location_uu: [200.0, 100.0, 50.0],
                trigger_radius_uu: None,
            },
            SanctuaryAnchorCandidate {
                object_or_archetype: "GD_Z1_RockPaperGenocideData.IO_RockPaperGenocide_TargetHolder"
                    .to_string(),
                location_uu: [900.0, 100.0, 50.0],
                trigger_radius_uu: None,
            },
            SanctuaryAnchorCandidate {
                object_or_archetype: "WillowWaypoint_9.RockPaper_GoToRange".to_string(),
                location_uu: [560.0, 100.0, 50.0],
                trigger_radius_uu: None,
            },
        ];
        let resolved = SanctuaryMissionAnchors::resolve_from_world_actors(&synthetic_actors)
            .expect("dynamic anchors resolved");
        assert!(resolved.discovered);
        assert_eq!(resolved.marcus_counter, [200.0, 100.0, 50.0]);
        assert_eq!(resolved.target_dummy, [900.0, 100.0, 50.0]);
        assert_eq!(resolved.range_zone_center, [560.0, 100.0, 50.0]);
        assert!(
            (resolved.range_zone_radius - COOKED_RANGE_TRIGGER_RADIUS_UU).abs() < 1e-6,
            "default range radius should match cooked WillowWaypoint_9 cylinder"
        );

        // Explicit turn-in gate checks every precondition cleanly.
        let mut rpg = RockPaperGenocideState::from_anchors(resolved);
        let eye_near_facing = [50.0, 100.0, 50.0];
        let eye_far = [-500.0, 100.0, 50.0];
        let face_plus_x = Rotator::default();
        let face_minus_x = Rotator::new(0, 32768, 0);

        assert!(matches!(
            rpg.evaluate_turn_in_gate(eye_near_facing, face_plus_x),
            RockPaperGenocideTurnInGate::ObjectiveIncomplete {
                element: RockPaperGenocideElement::Fire,
                stage: SanctuaryFireMissionStage::NotStarted
            }
        ));
        rpg.force_stage(
            RockPaperGenocideElement::Fire,
            SanctuaryFireMissionStage::ReadyToTurnIn,
        );
        assert!(matches!(
            rpg.evaluate_turn_in_gate(eye_far, face_plus_x),
            RockPaperGenocideTurnInGate::NotInRange { .. }
        ));
        assert_eq!(
            rpg.evaluate_turn_in_gate(eye_near_facing, face_minus_x),
            RockPaperGenocideTurnInGate::NotAimingAtGiver
        );
        assert!(matches!(
            rpg.evaluate_turn_in_gate(eye_near_facing, face_plus_x),
            RockPaperGenocideTurnInGate::Ready {
                element: RockPaperGenocideElement::Fire,
                ..
            }
        ));
    }

    #[test]
    fn p5_18_rpg_elemental_immunity_and_automatic_marcus_ammo_refill() {
        let marcus = [100.0, 0.0, 0.0];
        let booth = [420.0, 0.0, 0.0];
        let dummy_pos = [760.0, 0.0, 0.0];
        let eye_facing_marcus = [-50.0, 0.0, 0.0];
        let face_plus_x = Rotator::default();

        let anchors =
            SanctuaryMissionAnchors::discovered(marcus, dummy_pos, booth, COOKED_RANGE_TRIGGER_RADIUS_UU)
                .expect("anchors");
        let mut rpg = RockPaperGenocideState::new_chained_four_stage(anchors)
            .with_elemental_immunity_mode(true);
        let mut range = SanctuaryRangeCombatState::empty();

        assert!(rpg.elemental_immunity_mode());
        assert!(rpg.try_interact_marcus_with_range(eye_facing_marcus, face_plus_x, &mut range).is_some());
        assert!(rpg.on_player_position_with_range(booth, &mut range));

        // 1. In immunity mode, massive wrong-element damage deals 0 damage and keeps Fire dummy intact.
        let initial_hp = range.combatant_by_id(RANGE_DUMMY_FIRE_ID).unwrap().hp;
        let immune_hit = rpg
            .register_dummy_hit(&mut range, 9999.0, DamageElement::Shock, true, 50.0, 1.0, None)
            .expect("immune feedback");
        assert!(!immune_hit.is_effective_match);
        assert_eq!(immune_hit.damage_dealt, 0.0);
        assert_eq!(immune_hit.effectiveness_multiplier, 0.0);
        assert!(!immune_hit.dummy_killed);
        assert!(immune_hit.feedback_toast.contains("IMMUNE"));
        assert_eq!(
            range.combatant_by_id(RANGE_DUMMY_FIRE_ID).unwrap().hp,
            initial_hp
        );
        assert_eq!(rpg.record(RockPaperGenocideElement::Fire).wrong_element_hits, 1);

        // 2. Low-ammo safeguard automatically queues Marcus ammo top-up during active stages.
        assert!(rpg.on_borrowed_weapon_ammo_state(4, 24).is_none());
        let auto_refill = rpg
            .on_borrowed_weapon_ammo_state(0, 0)
            .expect("low ammo triggers automatic refill");
        assert_eq!(auto_refill.item_id, BORROWED_WEAPON_FIRE_ID);
        assert_eq!(auto_refill.trial, RockPaperGenocideElement::Fire);
        assert_eq!(auto_refill.magazine_rounds, 12);
        assert_eq!(auto_refill.reserve_rounds, 120);
        assert_eq!(rpg.drain_ammo_refills().len(), 1);

        // Re-interacting with Marcus during an active range stage also queues a free ammo refill.
        let talk = rpg
            .try_interact_marcus(eye_facing_marcus, face_plus_x)
            .expect("in-progress Marcus interaction");
        assert!(talk.status_toast.contains("Ammo Refilled"));
        assert_eq!(rpg.drain_ammo_refills().len(), 1);

        // 3. Matching Fire kill advances to Shock; test Stage 4 Slag immunity + non-lethal priming.
        assert!(
            rpg.register_dummy_hit(&mut range, 400.0, DamageElement::Fire, false, 18.0, 1.0, None)
                .unwrap()
                .objective_completed
        );
        assert!(
            rpg.register_dummy_hit(&mut range, 600.0, DamageElement::Shock, false, 18.0, 1.0, None)
                .unwrap()
                .objective_completed
        );
        assert!(
            rpg.register_dummy_hit(&mut range, 600.0, DamageElement::Corrosive, false, 16.0, 1.0, None)
                .unwrap()
                .objective_completed
        );
        assert_eq!(rpg.active_element(), RockPaperGenocideElement::Slag);

        // Unslagged Kinetic shot is IMMUNE (0 dmg).
        let unslagged_immune = rpg
            .register_dummy_hit(&mut range, 9999.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("unslagged immune");
        assert_eq!(unslagged_immune.damage_dealt, 0.0);
        assert!(!unslagged_immune.dummy_killed);
        assert!(unslagged_immune.feedback_toast.contains("IMMUNE"));

        // Overpowered Slag shot coats the dummy (`SlagPrimed`) WITHOUT prematurely killing it!
        let slag_prime = rpg
            .register_dummy_hit(&mut range, 9999.0, DamageElement::Slag, false, 0.0, 1.0, None)
            .expect("slag coating");
        assert!(!slag_prime.dummy_killed);
        assert_eq!(slag_prime.dummy_state, RangeDummyTrialState::SlagPrimed);
        assert!(range.combatant_by_id(RANGE_DUMMY_SLAG_ID).unwrap().alive);

        // Non-Slag follow-up now kills and completes Stage 4 cleanly!
        let slag_finish = rpg
            .register_dummy_hit(&mut range, 200.0, DamageElement::Kinetic, false, 0.0, 0.0, None)
            .expect("amplified finish");
        assert!(slag_finish.slag_amp_triggered);
        assert!(slag_finish.dummy_killed);
        assert!(slag_finish.objective_completed);
        assert_eq!(rpg.active_stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
    }

    #[test]
    fn p5_18_sanctuary_hub_director_npcs_stations_power_core_golden_chest_moxxi_and_slots() {
        let mut hub = SanctuaryHubDirector::new().with_live_interact_distance();
        assert_eq!(hub.interact_distance_uu(), LIVE_PLAYER_INTERACT_DISTANCE_UU);

        // Dynamically bind synthetic Sanctuary hub actors (all 10 NPCs + core hub stations).
        let bindings = vec![
            SanctuaryHubActorBinding {
                actor_id: "WillowAIPawn_Roland".to_string(),
                definition_hint: "GD_RolandNPC.Character.Pawn_RolandNPC".to_string(),
                location_uu: [200.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowAIPawn_Lilith".to_string(),
                definition_hint: "GD_LilithNPC.Character.Pawn_LilithNPC".to_string(),
                location_uu: [240.0, 80.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowAIPawn_Marcus".to_string(),
                definition_hint: "GD_Marcus.Character.Pawn_Marcus".to_string(),
                location_uu: [150.0, 400.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Golden".to_string(),
                definition_hint:
                    "GD_Balance_Treasure.InteractiveObjects.InteractiveObj_TreasureChest_Golden"
                        .to_string(),
                location_uu: [500.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_TipJar".to_string(),
                definition_hint: "GD_Episode05Data.BalanceDefs.MO_Ep5_MoxxiTipJar".to_string(),
                location_uu: [800.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Slot0".to_string(),
                definition_hint: "gd_slotmachine.SlotMachine".to_string(),
                location_uu: [850.0, 60.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Slot1".to_string(),
                definition_hint: "gd_slotmachine.SlotMachine".to_string(),
                location_uu: [850.0, -60.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Bank".to_string(),
                definition_hint: "GD_GameSystemMachines.InteractiveObjects.Bank".to_string(),
                location_uu: [1100.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Stash".to_string(),
                definition_hint:
                    "GD_GameSystemMachines.InteractiveObjects.ClaptrapsSecretStash".to_string(),
                location_uu: [1200.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Earl".to_string(),
                definition_hint:
                    "GD_Balance_Shopping.VendingMachines.InteractiveObj_CrazyEarl_BlackMarket"
                        .to_string(),
                location_uu: [1400.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_Gate".to_string(),
                definition_hint: "GD_SanctuaryObjects.InteractiveObjects.SanctuaryGate".to_string(),
                location_uu: [1600.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "WillowInteractiveObject_PowerCore".to_string(),
                definition_hint: "GD_Episode03Data.InteractiveObjects.MO_Ep3_PowerSupply"
                    .to_string(),
                location_uu: [1700.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "FastTravelStation_0".to_string(),
                definition_hint: "GD_GameSystemMachines.InteractiveObjects.FastTravelMachine"
                    .to_string(),
                location_uu: [1900.0, 0.0, 0.0],
            },
            SanctuaryHubActorBinding {
                actor_id: "QuickChange_0".to_string(),
                definition_hint:
                    "GD_GameSystemMachines.InteractiveObjects.CharacterCustomizationMachine"
                        .to_string(),
                location_uu: [2000.0, 0.0, 0.0],
            },
        ];
        let (npcs_bound, stations_bound) = hub.resolve_from_actors(&bindings);
        assert_eq!(npcs_bound, 4); // Roland, Lilith, Marcus, + CrazyEarl via Black Market
        assert_eq!(stations_bound, 11);
        assert!(hub.npc_anchor(SanctuaryHubNpcKind::CrazyEarl).is_some());

        // 1. Sanctuary Gate & Power-Core state machine governs Bank/Earl/Gate/PowerCore usability.
        hub.set_power_core_phase(SanctuaryPowerCorePhase::GateLocked);
        assert!(!hub.power_core_phase().gate_open());
        assert!(!hub.is_station_usable(SanctuaryHubStationKind::VaultBank));
        assert!(!hub.is_station_usable(SanctuaryHubStationKind::CrazyEarlBlackMarket));
        assert!(hub.is_station_usable(SanctuaryHubStationKind::SanctuaryGate));
        let mut cash = 20_000u32;
        let mut keys = 2u32;
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::VaultBank, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::StationLocked {
                station: SanctuaryHubStationKind::VaultBank,
                ..
            }
        ));
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::SanctuaryGate, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::PowerCoreUpdated {
                previous: SanctuaryPowerCorePhase::GateLocked,
                current: SanctuaryPowerCorePhase::PowerCoreNeeded,
                ..
            }
        ));
        assert!(hub.is_station_usable(SanctuaryHubStationKind::PowerCoreSlot));
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::PowerCoreSlot, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::PowerCoreUpdated {
                previous: SanctuaryPowerCorePhase::PowerCoreNeeded,
                current: SanctuaryPowerCorePhase::ShieldOnline,
                ..
            }
        ));
        assert!(hub.power_core_phase().shield_powered());
        assert!(hub.is_station_usable(SanctuaryHubStationKind::VaultBank));
        assert!(hub.is_station_usable(SanctuaryHubStationKind::CrazyEarlBlackMarket));

        // Claptrap's Secret Stash starts locked (`Closed`) and unlocks cleanly (`Unlocked`).
        assert!(!hub.is_station_usable(SanctuaryHubStationKind::ClaptrapsSecretStash));
        hub.set_secret_stash_unlocked(true);
        assert!(matches!(
            hub.interact_station(
                SanctuaryHubStationKind::ClaptrapsSecretStash,
                false,
                &mut cash,
                &mut keys,
                8
            ),
            SanctuaryHubInteractionOutcome::StationMenuRequested {
                station: SanctuaryHubStationKind::ClaptrapsSecretStash,
                ..
            }
        ));

        // 2. Golden Chest consumes exactly 1 Golden Key per open and denies at 0 keys.
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::GoldenChest, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::GoldenChestOpened { keys_spent: 1, .. }
        ));
        assert_eq!(keys, 1);
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::GoldenChest, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::GoldenChestOpened { keys_spent: 1, .. }
        ));
        assert_eq!(keys, 0);
        assert!(matches!(
            hub.interact_station(SanctuaryHubStationKind::GoldenChest, false, &mut cash, &mut keys, 8),
            SanctuaryHubInteractionOutcome::GoldenChestDenied { .. }
        ));
        assert_eq!(hub.golden_chest_opens(), 2);

        // 3. Moxxi Tip Jar uses cooked $100/$1000 costs and fires cooked $10,000/$12,000 milestones once.
        let t1 = hub.tip_moxxi(false, &mut cash);
        assert!(t1.accepted && t1.amount_paid == MOXXI_TIP_PRIMARY_AMOUNT);
        assert!(!t1.reached_primary_milestone);
        for _ in 0..9 {
            let t = hub.tip_moxxi(true, &mut cash);
            assert!(t.accepted && !t.reached_primary_milestone);
        }
        // Cumulative = 9100 -> next $1000 reaches 10100 (primary milestone!).
        let t_primary = hub.tip_moxxi(true, &mut cash);
        assert!(t_primary.reached_primary_milestone);
        assert!(!t_primary.reached_secondary_milestone);
        // Next $1000 -> 11100, then $1000 -> 12100 (secondary milestone!).
        assert!(!hub.tip_moxxi(true, &mut cash).reached_secondary_milestone);
        let t_secondary = hub.tip_moxxi(true, &mut cash);
        assert!(!t_secondary.reached_primary_milestone);
        assert!(t_secondary.reached_secondary_milestone);

        // 4. Slot Machine uses cooked $463 base cost at Sanctuary L8 and produces deterministic rolls.
        assert_eq!(
            SanctuaryHubDirector::slot_machine_cost_for_level(8),
            SLOT_MACHINE_BASE_COST
        );
        let spin = hub.spin_slot_machine(&mut cash, 8);
        assert!(spin.accepted && spin.cost_paid == SLOT_MACHINE_BASE_COST);
        assert_eq!(hub.slot_machine_spins(), 1);

        // 5. Ambient prompt & NPC mission-giver routing for Marcus vs Roland.
        let mut runner = CampaignMissionRunner::new();
        let prompt_marcus = hub
            .nearest_prompt([0.0, 400.0, 0.0], Rotator::default(), Some(&runner), None)
            .expect("Marcus prompt in range");
        assert_eq!(
            prompt_marcus.target,
            SanctuaryHubTarget::Npc(SanctuaryHubNpcKind::Marcus)
        );
        assert!(prompt_marcus.primary_prompt.contains("Accept Mission"));
        // Interacting with Marcus accepts `rock_paper_genocide_fire` via CampaignMissionRunner.
        assert!(matches!(
            hub.interact_npc(SanctuaryHubNpcKind::Marcus, Some(&mut runner), None),
            SanctuaryHubInteractionOutcome::NpcMissionAccepted {
                npc: SanctuaryHubNpcKind::Marcus,
                ..
            }
        ));
        // Interacting with Roland (no available Sanctuary mission in default runner) emits neutral greeting.
        assert!(matches!(
            hub.interact_npc(SanctuaryHubNpcKind::Roland, Some(&mut runner), None),
            SanctuaryHubInteractionOutcome::NpcGreeting {
                npc: SanctuaryHubNpcKind::Roland,
                ammo_refill: None,
                ..
            }
        ));
        // Landmarks emitted for usable hub stations.
        assert!(!hub.map_landmarks().is_empty());
    }
}
