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
//!   - **Wave 14 #2 Living-World Interactive Stations & Named NPC Parity:**
//!     `MoxxiTipJarState` (`MO_Ep5_MoxxiTipJar`), `SlotMachineState` (`Pop_SlotMachine`),
//!     `GoldenChestState` (`EpicChest_Golden`, `3.6086s` open hold), `NpcChatterCoordinator`,
//!     and `MichaelMamarilSpawn` (`Pop_JohnMamaril`) — all host-tuned odds, cooldowns, and
//!     own-words descriptors are `UNVERIFIED` stand-ins ready for Wave 14C live-glue.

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


mod combat;
mod trials;
mod encounters;
mod campaign_npcs;
#[cfg(test)]
mod tests;

pub use combat::*;
pub use trials::*;
pub use encounters::*;
pub use campaign_npcs::*;
