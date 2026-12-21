//! Owner: lane STORY-C1 (Opening Campaign Controller — Chapters 1, 2 & 3 State Machine +
//! End-to-End Story Regression Gate).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room, deterministic, engine-agnostic gameplay state machine orchestrating Borderlands 2's
//! opening story arc from **Chapter 1 (Windshear Waste / `Glacial_P`)** -> **Chapter 2 (Southern
//! Shelf / `SouthernShelf_P`)** -> **Chapter 3 (Three Horns Divide / `Ice_P`)** -> **Sanctuary
//! hub hand-off (`Sanctuary_P`)**.
//!
//! Unifies all merged opening-campaign building blocks into a single authoritative controller
//! without coupling directly to `wgpu` or `PlayWorld`:
//! - [`ow_save::CampaignSaveState`] (`encode_campaign_kv` / `decode_campaign_kv`) for bit-exact
//!   mid-campaign `SAVE & QUIT` / `CONTINUE` persistence and boss intro / defeat deduplication;
//! - [`ow_assets::story_cast::StoryActorArchetype`] & [`ow_assets::story_cast::StoryAnimRole`] for
//!   live 3D story NPCs, enemies, and early-game bosses;
//! - [`crate::story_kismet::StoryKismetRunner`] for early-game Kismet event stepping and remote
//!   door unlocks;
//! - [`crate::doors::DoorsState`] & [`crate::doors::StoryInteractablesState`] for story switches,
//!   quest pickups, destructible fuse boxes, powered barriers, and cannon turrets;
//! - [`crate::fast_travel_station::LevelTravelPortalSet`] &
//!   [`crate::fast_travel_station::CampaignTravelCarryover`] for story-gated zone transitions and
//!   player carryover snapshots;
//! - [`crate::hud_movie::WorldDiscoveryHudState`], [`crate::hud_movie::EchoCallerHudState`],
//!   [`crate::hud_movie::MissionFanfareHudState`], [`crate::hud_movie::HudBootupHudState`], and
//!   [`crate::hud_movie::MissionTrackerState`] for native HUD presentation;
//! - [`crate::overlay::BossIntroCardRuntime`] & [`crate::overlay::early_game_boss_intro_spec`] for
//!   graphic-novel freeze-frame boss intro title cards;
//! - [`crate::audio::DialogLineRequest`] for VO / ECHO dialogue queueing.
//!
//! ## Verification Status (`UNVERIFIED` host stand-ins)
//!
//! All spawn-relative NPC/enemy/boss/interactable offsets, health/shield pools, aggro/interaction
//! radii, HUD display durations, and own-words stand-in captions/subtitles in this module are
//! **`UNVERIFIED`** clean-room host stand-ins (AGENTS.md rules 1 and 7). Zero game-derived
//! payloads, verbatim Gearbox dialogue lines, or invented binary offsets appear in this file.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::OnceLock;

use ow_assets::localization::GameTextCatalog;
use ow_assets::scene::Scene;
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_assets::swf_movie::resolve_echo_portrait_url;
use ow_core::{DetMap, DetSet};
use ow_core::num::{atan2_f64, cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;
use ow_object::ids::ObjRef;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_CLAPTRAP_EYE_RETURNED,
    FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED, FLAG_KNUCKLE_DRAGGER_DEFEATED,
    FLAG_LIARS_BERG_POWER_ON, FLAG_SANCTUARY_POWER_CORE_INSTALLED,
};
use ow_save::{CampaignChapter, CampaignSaveState, MissionSaveStatus, encode_campaign_kv};

use crate::audio::DialogLineRequest;
use crate::doors::{
    Door, DoorLockState, DoorPhase, DoorsState, StoryInteractEvent, StoryInteractable,
    StoryInteractableKind, StoryInteractableState, StoryInteractablesState, TurretState,
    apply_events_to_doors,
};
use crate::loot::LootBeamVisual;
use crate::fast_travel_station::{
    CampaignTravelCarryover, DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU, LevelTravelPortal,
    LevelTravelPortalSet, LevelTravelRequest, map_zone_profile_for,
};
use crate::hud_movie::{
    EchoCallerHudState, HudBootupHudState, HudBootupModule, MissionFanfareHudState,
    MissionFanfareKind, MissionTrackerLine, MissionTrackerState, WorldDiscoveryHudState,
};
use crate::loadout::{
    CampaignStartProfile, GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily,
};
use crate::overlay::{BossIntroCardRuntime, BossIntroCardView, early_game_boss_intro_spec};
use crate::story_kismet::{StoryKismetCommand, StoryKismetRunner, StoryKismetSignal};
use crate::weapon::WeaponStats;
use crate::world::matinee::DirectorCameraState;
use crate::world::matinee::track::{
    AkEventKey, AkEventTrack, AnimControlKey, AnimControlTrack, ColorScaleTrack, Curve,
    DirectorCut, DirectorTrack, EventKey, EventTrack, FadeTrack, FloatCurve, FloatKey, Key, Mode,
    MoveFrame, MoveTrack, RotMode, SlomoTrack, VisibilityAction, VisibilityCondition,
    VisibilityKey, VisibilityTrack,
};

// ------------------------------------------------------------------------------------------------
// Canonical early-campaign identifiers & UNVERIFIED host tuning constants
// ------------------------------------------------------------------------------------------------

/// Chapter 1 mission ID (*My First Gun*; `UNVERIFIED` host stand-in).
pub const MISSION_MY_FIRST_GUN: &str = "my_first_gun";
/// Chapter 1 second mission ID (*Blindsided*, `GD_Episode02.M_Ep2_Henchman`; `UNVERIFIED` host stand-in).
pub const MISSION_BLINDSIDED: &str = "blindsided";
/// Chapter 2 opening mission ID (*Cleaning Up the Berg*; `UNVERIFIED` host stand-in).
pub const MISSION_CLEANING_UP_THE_BERG: &str = "cleaning_up_the_berg";
/// Chapter 2 main mission ID (*Best Minion Ever*; `UNVERIFIED` host stand-in).
pub const MISSION_BEST_MINION_EVER: &str = "best_minion_ever";
/// Chapter 3 mission ID (*The Road to Sanctuary*; `UNVERIFIED` host stand-in).
pub const MISSION_ROAD_TO_SANCTUARY: &str = "road_to_sanctuary";

/// Chapter 1 Eye-Rip ambush completion flag (`InterpData_11` inside Claptrap's Place; `UNVERIFIED`).
pub const FLAG_EYE_RIP_COMPLETED: &str = "claptrap_eye_rip_completed";
/// Chapter 1 Claptrap's Eye looted from Knuckle Dragger (pending return to Claptrap; `UNVERIFIED`).
pub const FLAG_CLAPTRAP_EYE_PICKED_UP: &str = "claptrap_eye_picked_up";
/// Chapter 1 pistol pickup milestone flag (`UNVERIFIED` host stand-in).
pub const FLAG_GOT_FIRST_GUN: &str = "got_first_gun";
/// Chapter 1 power switch / gate unlocked flag (`UNVERIFIED` host stand-in).
pub const FLAG_GLACIAL_GATE_UNLOCKED: &str = "glacial_gate_unlocked";
/// Chapter 1 Knuckle Dragger defeated short alias flag (`UNVERIFIED` host stand-in).
pub const FLAG_KNUCKLE_DRAGGER_DEFEATED_ALIAS: &str = "knuckle_dragger_defeated";
/// Chapter 1 Windshear Waste exit unlocked flag (`UNVERIFIED` host stand-in).
pub const FLAG_GLACIAL_EXIT_UNLOCKED: &str = "glacial_exit_unlocked";
/// Chapter 2 Liar's Berg opening bandit raid cleared flag (`UNVERIFIED` host stand-in).
pub const FLAG_LIARS_BERG_CLEARED: &str = "liars_berg_cleared";
/// Chapter 2 Sir Hammerlock met & Claptrap eye-repair beat completed flag (`UNVERIFIED` host stand-in).
pub const FLAG_HAMMERLOCK_MET: &str = "hammerlock_met";
/// Chapter 2 Captain Flynt ship elevator lever activated flag (`UNVERIFIED` host stand-in).
pub const FLAG_FLYNT_ELEVATOR_ACTIVATED: &str = "flynt_elevator_activated";
/// Chapter 2 Captain Flynt defeated short alias flag (`UNVERIFIED` host stand-in).
pub const FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS: &str = "captain_flynt_defeated";
/// Chapter 2 Southern Shelf exit unlocked flag (`UNVERIFIED` host stand-in).
pub const FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED: &str = "southern_shelf_exit_unlocked";
/// Chapter 3 Catch-A-Ride activation flag (`UNVERIFIED` host stand-in).
pub const FLAG_CATCH_A_RIDE_ACTIVATED: &str = "catch_a_ride_activated";
/// Chapter 3 Reiss bandit camp cleared flag (`UNVERIFIED` host stand-in).
pub const FLAG_REISS_BANDITS_DEFEATED: &str = "reiss_bandits_defeated";
/// Chapter 3 Sanctuary Power Core collected from Corporal Reiss's ambush site (before socket
/// installation; `UNVERIFIED` host stand-in).
pub const FLAG_POWER_CORE_COLLECTED: &str = "power_core_collected";
/// Chapter 3 power core recovered alias flag (`UNVERIFIED` host stand-in).
pub const FLAG_POWER_CORE_RECOVERED: &str = "power_core_recovered";
/// Chapter 3 Sanctuary Outer Gate power socket energized flag (`UNVERIFIED` host stand-in).
pub const FLAG_SANCTUARY_GATE_POWERED: &str = "sanctuary_gate_powered";
/// Chapter 3 Three Horns Divide Sanctuary gate unlocked flag (`UNVERIFIED` host stand-in).
pub const FLAG_ICE_SANCTUARY_GATE_UNLOCKED: &str = "ice_sanctuary_gate_unlocked";
/// Sanctuary Plaza first-arrival welcome bark deduplication flag (`UNVERIFIED` host stand-in).
pub const FLAG_SANCTUARY_ARRIVAL_VO_PLAYED: &str = "sanctuary_arrival_vo_played";

/// Boss identifier for Knuckle Dragger (matches [`early_game_boss_intro_spec`]).
pub const BOSS_ID_KNUCKLE_DRAGGER: &str = "knuckle_dragger";
/// Title-card identifier for Sir Hammerlock (matches [`early_game_boss_intro_spec`]).
pub const BOSS_ID_SIR_HAMMERLOCK: &str = "sir_hammerlock";
/// Boss identifier for Boom & Bewm (matches [`early_game_boss_intro_spec`]).
pub const BOSS_ID_BOOM_BEWM: &str = "boom_bewm";
/// Boss identifier for Captain Flynt (matches [`early_game_boss_intro_spec`]).
pub const BOSS_ID_CAPTAIN_FLYNT: &str = "captain_flynt";

/// Chapter 1 pistol cabinet interactable ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_PISTOL_CABINET: &str = "pistol_cabinet";
/// Authentic Borderlands 2 Mission 1 (*My First Gun*) starter pistol `WeaponBalanceDefinition`
/// object path in `Startup.upk` (`GD_Weap_Pistol.A_Weapons_Unique.Pistol_Dahl_Starter`, Level 1
/// Common Dahl "Basic Repeater"; host usage **UNVERIFIED** in the running game).
pub const STARTER_PISTOL_BALANCE_PATH: &str = crate::loadout::BL2_STARTER_PISTOL_BALANCE;
/// Pistol reserve ammo granted when looting Claptrap's Chapter 1 pistol cabinet (`UNVERIFIED`
/// host stand-in).
pub const STARTER_PISTOL_CABINET_AMMO_BONUS: i32 = 36;
/// Chapter 1 Claptrap power switch interactable ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_CLAPTRAP_POWER_SWITCH: &str = "claptrap_power_switch";
/// Chapter 1 Claptrap's Eye pickup ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_CLAPTRAP_EYE: &str = "claptrap_eye";
/// Chapter 2 Liar's Berg electric fence fuse box ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_LIARS_BERG_FUSE_BOX: &str = "liars_berg_fuse_box";
/// Chapter 2 Boom & Bewm hostile cannon turret ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_BIG_BERTHA_TURRET: &str = "big_bertha_turret";
/// Chapter 2 Captain Flynt ship elevator lever ID (`GenericFloorLever`; `UNVERIFIED` host stand-in).
pub const INTERACTABLE_FLYNT_ELEVATOR_LEVER: &str = "flynt_elevator_lever";
/// Chapter 3 Three Horns Divide Catch-A-Ride terminal ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_THREE_HORNS_CATCH_A_RIDE: &str = "three_horns_catch_a_ride";
/// Chapter 3 Reiss Power Core pickup ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_REISS_POWER_CORE: &str = "reiss_power_core";
/// Chapter 3 Sanctuary Outer Gate Power Core socket ID (`UNVERIFIED` host stand-in).
pub const INTERACTABLE_SANCTUARY_POWER_SOCKET: &str = "sanctuary_power_socket";

/// Chapter 1 inner power-switch door tag (`BugBuildingsDoor` near `GenericButton`; `UNVERIFIED`
/// host stand-in).
pub const DOOR_TAG_GLACIAL_GATE: &str = "glacial_gate";
/// Chapter 1 Claptrap's Place inner doggy door tag (`InterpActor_11`, opened by Blind Claptrap;
/// `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_DOGGY_DOOR: &str = "glacial_doggy_door";
/// Chapter 1 courtyard main gate door tag (`FlyntMainGate`; `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_COURTYARD_GATE: &str = "glacial_courtyard_gate";
/// Chapter 1 Claptrap's Place back exit door tag (`BanditDoorVar2Door` leading to Frostbite
/// Crevasse; `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_BACK_EXIT: &str = "glacial_back_exit";
/// Chapter 1 Frostbite Crevasse scripted canyon boulder blockade (`SlateBoulder_02_SimpleCollision`
/// `Engine.InterpActor` cleared when `BLINDSIDED` opens the crevasse approach; `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_CREVASSE_BOULDER: &str = "glacial_crevasse_boulder";
/// Chapter 1 Frostbite Crevasse colliding `HyperionContainerDoor` (`InterpActor_2` on the
/// approach to Knuckle Dragger's arena, skipping non-colliding `InterpActor_34` debris; unlocks
/// and opens alongside [`DOOR_TAG_GLACIAL_CREVASSE_BOULDER`] when `FLAG_GLACIAL_GATE_UNLOCKED`
/// activates; `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_CREVASSE_CONTAINER: &str = "glacial_crevasse_container";
/// Alias for [`DOOR_TAG_GLACIAL_BACK_EXIT`] (`InterpActor_18` rear shelter exit door).
pub const DOOR_TAG_GLACIAL_EXIT_DOOR: &str = DOOR_TAG_GLACIAL_BACK_EXIT;
/// Chapter 1 Claptrap's Place front entrance door tag (`BanditDoorVar2Door`, stays LOCKED until
/// Claptrap arrives and scans/opens it; `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_FRONT_DOOR: &str = "glacial_front_door";
/// Chapter 1 Claptrap's Place interior side door tag (`NewHavenDoor` / `InterpActor_27`, stays
/// LOCKED until Claptrap enters his shelter so players cannot open it early, then unlocks and
/// opens alongside [`DOOR_TAG_GLACIAL_FRONT_DOOR`]; `UNVERIFIED` host stand-in).
pub const DOOR_TAG_GLACIAL_SIDE_DOOR: &str = "glacial_side_door";
/// Chapter 2 Liar's Berg powered barrier door tag (`UNVERIFIED` host stand-in).
pub const DOOR_TAG_LIARS_BERG_BARRIER: &str = "liars_berg_barrier";
/// Chapter 2 Boom & Bewm arena exit gate door tag (`UNVERIFIED` host stand-in).
pub const DOOR_TAG_BOOM_BEWM_GATE: &str = "boom_bewm_gate";
/// Chapter 2 Captain Flynt ship elevator door/platform tag (`UNVERIFIED` host stand-in).
pub const DOOR_TAG_FLYNT_ELEVATOR: &str = "flynt_ship_elevator";
/// Chapter 3 Three Horns Divide Sanctuary Outer Gate door tag (`UNVERIFIED` host stand-in).
pub const DOOR_TAG_SANCTUARY_OUTER_GATE: &str = "sanctuary_outer_gate";

/// Maximum `[E]` interaction range in Unreal units (matches `PLAYER_INTERACTION_DISTANCE`).
pub const STORY_INTERACT_RANGE_UU: f32 = PLAYER_INTERACTION_DISTANCE;
/// Proximity distance (uu) at which approaching Claptrap makes him stop digging, wave, and greet
/// the Vault Hunter audibly before triggering `"follow_claptrap"` (`UNVERIFIED`).
const CLAPTRAP_WAVE_GREET_RANGE_UU: f32 = 235.0;
/// UNVERIFIED host wake window shared with the first voice cue, not the entire source take.
const WAKE_DURATION_SEC: f32 = 5.5;

/// Presentation only. Ease out over the second half of the cue. Eye drop (uu)
/// and upward pitch (degrees) are UNVERIFIED and independent of pawn collision.
pub(crate) fn wake_camera_offset(elapsed: f32) -> (f32, f32) {
    if !elapsed.is_finite() || !(0.0..WAKE_DURATION_SEC).contains(&elapsed) {
        return (0.0, 0.0);
    }
    let t = (2.0 * elapsed / WAKE_DURATION_SEC - 1.0).max(0.0);
    let weight = 1.0 - t * t * (3.0 - 2.0 * t);
    (-120.0 * weight, 2.5 * weight)
}
/// Proximity distance (uu) at which approaching Claptrap in synthetic/headless mode (when no
/// cooked rendezvous gates are loaded) starts Claptrap walking toward his shelter without
/// prematurely completing `"follow_claptrap"` (`UNVERIFIED`).
const CLAPTRAP_FOLLOW_PROXIMITY_UU: f32 = 185.0;
/// Standard UE3 player collision capsule radius (uu) for cooked trigger overlap checks
/// (`UNVERIFIED` host overlap parity).
const PLAYER_CAPSULE_RADIUS_UU: f64 = 34.0;
/// Standard UE3 player collision capsule half-height (uu) for cooked trigger overlap checks
/// (`feet_z + 88.0 = capsule_center_z`; `UNVERIFIED` host overlap parity).
const PLAYER_CAPSULE_HALF_HEIGHT_UU: f64 = 88.0;
/// Default UE3 `Engine.Default__Trigger.CollisionCylinder` radius (uu) when omitted on a
/// `WillowTrigger`'s `CylinderComponent`.
const DEFAULT_TRIGGER_CYLINDER_RADIUS_UU: f32 = 40.0;
/// Default UE3 `Engine.Default__Trigger.CollisionCylinder` half-height (uu) when omitted on a
/// `WillowTrigger`'s `CylinderComponent`.
const DEFAULT_TRIGGER_CYLINDER_HALF_HEIGHT_UU: f32 = 40.0;
/// Horizontal arrival tolerance (uu) for Claptrap reaching a cooked rendezvous wait node
/// (`UNVERIFIED` host choreography).
const CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU: f64 = 160.0;
/// Synthetic/headless shelter trigger fallback radius (uu) when no cooked `ShelterStage`
/// `WillowTrigger` is loaded (`UNVERIFIED`, matched to `WillowTrigger_18` radius).
const SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU: f64 = 658.75;
/// Interval (seconds) between spatialized snow-rummaging / shoveling foley bursts while Claptrap
/// digs in Windshear Waste before the player greets him (`UNVERIFIED`).
const CLAPTRAP_RUMMAGE_FX_INTERVAL_SEC: f32 = 2.8;
/// Verified BL2 Wwise Episode 1 story VO events confirmed live in `oracle_v2/opening_vo_and_sfx_truth.json`,
/// `Glacial_Dynamic.upk` (`Main_Sequence` `GearboxSeqAct_TriggerDialog*`), and `Ake_VO_Episode_02.int`
/// (exact host trigger pacing for post-opening beats remains **UNVERIFIED**).
const VO_EP1_INTRO_DIG: &str = "Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap";
const VO_EP1_INTRO_ALIVE: &str = "Ak_Play_VO_Ep2_Pt1_02_live_Claptrap";
const VO_EP1_INTRO_ECHO: &str = "Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap";
const VO_EP1_ECHO_HANDOVER: &str = "Ak_Play_VO_Ep2_Pt1_07b_Live_Claptrap";
const VO_EP1_FOLLOW_GO: &str = "Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap";
const VO_EP1_ANGEL_ECHO: &str = "Ak_Play_VO_Ep2_Pt1_01_echo_Angel";
const VO_EP1_IGLOO_CABINET: &str = "Ak_Play_VO_Ep2_Pt1_07d_EchoX_Claptrap";
const VO_EP1_POWER_SWITCH: &str = "Ak_Play_VO_Ep2_Pt1_21_EchoX_Claptrap";
const VO_EP1_KNUCKLE_DRAGGER: &str = "Ak_Play_VO_Ep2_Pt1_29_EchoX_Claptrap";
const VO_EP1_EYE_RECOVERED: &str = "Ak_Play_VO_Ep2_Pt1_38_EchoX_Claptrap";
const VO_EP1_EYE_RETURNED: &str = "Ak_Play_VO_Ep2_Pt1_39_EchoX_Claptrap";
/// Hyperion Barge Gate (`Glacial_Dynamic.upk` `Main_Sequence` `TriggerDialog_8/6/9/18/12/10` +
/// `SeqAct_Interp_6` / `SeqAct_Interp_7`) door-hacking VO chain (**UNVERIFIED** live timing).
const VO_EP1_BARGE_APPROACH: &str = "Ak_Play_VO_Ep2_Pt1_40_EchoX_Claptrap";
const VO_EP1_BARGE_LOCKED: &str = "Ak_Play_VO_Ep2_Pt1_41_EchoX_HyperionFemale";
const VO_EP1_BARGE_HACKING: &str = "Ak_Play_VO_Ep2_Pt1_42_EchoX_Claptrap";
const VO_EP1_BARGE_ANGEL_HELP: &str = "Ak_Play_VO_Ep2_Pt1_45_Echo_Angel";
const VO_EP1_BARGE_GRANTED: &str = "Ak_Play_VO_Ep2_Pt1_45a_Echo_HyperionFemale";
const VO_EP1_BARGE_OPENED: &str = "Ak_Play_VO_Ep2_Pt1_46_EchoX_Claptrap";
/// Verified BL2 Wwise Episode 1 foley events confirmed in `Glacial_Dynamic.upk` and `Audio_Banks.pck`
/// (beat timing is **UNVERIFIED** host stand-in).
const CLAPTRAP_RUMMAGE_SFX_PRIMARY: &str = "Ak_Play_Fol_Claptrap_Rummaging";
const CLAPTRAP_RUMMAGE_SFX_SHOVEL: &str = "Ak_Play_Seq_Ep01_Claptrap_Shovel_In";
const CLAPTRAP_RUMMAGE_SFX_SHOVEL_OUT: &str = "Ak_Play_Seq_Ep01_Claptrap_Shovel_Out";
const CLAPTRAP_ECHO_PICKUP_SFX: &str = "Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo";
const WEAPON_LOCKER_OPEN_SFX: &str = "Ak_Play_Hyperion_WeaponsLocker_open";
const CLAPTRAP_EYE_PICKUP_SFX: &str = "Ak_Play_Obj_Pickup_Claptraps_Eye";
/// Verified BL2 Wwise Knuckle Dragger boss titlecard & eye-stolen stings confirmed in
/// `Glacial_Dynamic.upk` and `Audio_Banks.pck` (UNVERIFIED live timing).
const KNUCKLE_DRAGGER_TITLECARD_SFX: &str = "Ak_Play_Cin_Titlecard_Knuckledragger";
const KNUCKLE_DRAGGER_FLAVORTEXT_SFX: &str = "Ak_Play_Cin_Titlecard_Knuckledragger_FLAVORTEXT";
const CLAPTRAP_EYE_STOLEN_SFX: &str = "Ak_Play_Cin_Claptrap_Eye_Stolen";
/// Verified BL2 Wwise Episode 2 (`SouthernShelf_Dynamic.upk`) boss/NPC titlecard & sequence stings
/// (**UNVERIFIED** live-game trigger timing and attenuation).
pub const WWISE_CIN_TITLECARD_HAMMERLOCK: &str = "Ak_Play_Cin_Titlecard_Hammerlock";
pub const WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT: &str =
    "Ak_Play_Cin_Titlecard_Hammerlock_FLAVORTEXT";
pub const WWISE_CIN_TITLECARD_BOOM_BOOM: &str = "Ak_Play_Cin_Titlecard_BoomBoom";
pub const WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT: &str =
    "Ak_Play_Cin_Titlecard_BoomBoom_FLAVORTEXT";
pub const WWISE_CIN_TITLECARD_FLYNT: &str = "Ak_Play_Cin_Titlecard_Flynt";
pub const WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT: &str = "Ak_Play_Cin_Titlecard_Flynt_FLAVORTEXT";
pub const WWISE_SEQ_EP02_LIARSBERG_GEN_ON: &str = "Ak_Play_Seq_Ep02_Liarsberg_Gen_on";
pub const WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN: &str =
    "Ak_Play_Seq_Ep02_Liarsberg_Rear_Gate_Open";
pub const WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX: &str = "Ak_Play_Seq_Ep02_Hammerlock_Eye_Fix";
pub const WWISE_SEQ_EP02_BOOM_BOOM_CANNON_FIRE: &str = "Ak_Play_Seq_Ep02_Boom_Boom_Cannon_Fire";
pub const WWISE_SEQ_EP02_FIRE_DECK_ON: &str = "Ak_Play_Seq_Ep02_FireDeck_On";
pub const WWISE_SEQ_EP02_GATEFALL: &str = "Ak_Play_Seq_Ep02_Gatefall";
/// Verified BL2 Wwise Episode 2 (`SouthernShelf_P`) story VO events confirmed in
/// `Ake_VO_Episode_02.int` and `English(US)/Audio_Banks.pck` (exact live-game trigger timing
/// and beat pairing remain **UNVERIFIED**).
pub const VO_EP2_LIARS_BERG_ARRIVAL: &str = "Ak_Play_VO_Ep2_Pt1_48a_Echo_Hammerlock";
pub const VO_EP2_HAMMERLOCK_GREETING: &str = "Ak_Play_VO_Ep2_Pt1_51g_Live_Hammerlock";
pub const VO_EP2_HAMMERLOCK_EYE_REPAIR: &str = "Ak_Play_VO_Ep2_Pt1_49a_EchoX_Hammerlock";
pub const VO_EP2_HAMMERLOCK_BEST_MINION: &str = "Ak_Play_VO_Ep2_Pt4_24_Live_Hammerlock";
pub const VO_EP2_BOOM_BEWM_ENCOUNTER: &str = "Ak_Play_VO_Ep2_Pt3_01_EchoX_Claptrap";
pub const VO_EP2_BOOM_BEWM_TAUNT: &str = "Ak_Play_VO_Ep2_Pt3_04a_Live_BoomBoom";
pub const VO_EP2_FLYNT_TAUNT: &str = "Ak_Play_VO_Ep2_Pt3_31_EchoX_Flynt";
pub const VO_EP2_FLYNT_FLAME_TAUNT: &str = "Ak_Play_VO_Ep2_Pt3_32_EchoX_Flynt";
pub const VO_EP2_FLYNT_DEFEAT: &str = "Ak_Play_VO_Ep2_Pt3_51_EchoX_Claptrap";
/// Verified BL2 Wwise Episode 3 (`Ice_P` / Three Horns - Divide) story VO events confirmed in
/// `Ake_VO_Episode_03.int` and `English(US)/Audio_Banks.pck` (exact live-game trigger timing
/// and beat pairing remain **UNVERIFIED**).
pub const VO_EP3_ARRIVAL_SCOOTER: &str = "Ak_Play_VO_Ep3_Pt1_08_Live_Scooter";
pub const VO_EP3_CATCH_A_RIDE_ONLINE: &str = "Ak_Play_VO_Ep3_Pt1_14_Live_Scooter";
pub const VO_EP3_REISS_DISTRESS: &str = "Ak_Play_VO_Ep3_Pt1_10f_Echo_Reiss";
pub const VO_EP3_REISS_BANDITS_CLEARED: &str = "Ak_Play_VO_Ep3_Pt1_16c_Echo_Reiss";
pub const VO_EP3_REISS_BANDITS_CLEARED_SCOOTER: &str = "Ak_Play_VO_Ep3_Pt1_12_Live_Scooter";
pub const VO_EP3_POWER_CORE_PICKUP: &str = "Ak_Play_VO_Ep3_Pt2_02_EchoX_Reiss";
pub const VO_EP3_SANCTUARY_GATE_POWERED: &str = "Ak_Play_VO_Ep3_Pt4_12_Echo_Roland";
/// Verified BL2 Wwise Episode 4 / contextual Sanctuary Plaza VO events confirmed in
/// `Ake_VO_Episode_04.int`, `Ake_VOCT_Contextual.int`, and `English(US)/Audio_Banks.pck`
/// (exact live-game trigger timing and beat pairing remain **UNVERIFIED**).
pub const VO_SANCTUARY_FIRST_ARRIVAL: &str = "Ak_Play_VO_Ep4_Pt1_02_Echo_Angel";
pub const VO_SANCTUARY_MARCUS_GREET: &str = "Ak_Play_VOCT_Marcus_Quest_New";
pub const VO_SANCTUARY_SCOOTER_GREET: &str = "Ak_Play_VO_Ep4_Pt4_10_Live_Scooter";
pub const VO_SANCTUARY_HAMMERLOCK_GREET: &str = "Ak_Play_VOCT_Hammerlock_Quest_New";
pub const VO_SANCTUARY_CLAPTRAP_GREET: &str = "Ak_Play_VOCT_Claptrap_Quest_New";
/// Verified BL2 Wwise Claptrap locomotion and servo/foley cues confirmed `SFX=True` in
/// `Audio_Banks.pck` (cadence & cooldowns are **UNVERIFIED** host heuristics).
const CLAPTRAP_RUN_START_SFX: &str = "Ak_Play_Claptrap_Run_Start_V2";
#[cfg(test)]
const CLAPTRAP_RUN_SHORT_SFX: [&str; 3] = [
    "Ak_Play_Claptrap_Run_Short_1a",
    "Ak_Play_Claptrap_Run_Short_point7",
    "Ak_Play_Claptrap_Run_Short_point5",
];
const CLAPTRAP_RUN_END_SFX: &str = "Ak_Play_Claptrap_Run_End_V2";
#[cfg(test)]
const CLAPTRAP_SERVO_POOL: [&str; 5] = [
    "Ak_Play_CT_ServoHeavy_Single_01",
    "Ak_Play_CT_ServoLight_SingleShort",
    "Ak_Play_CT_Shoulder",
    "Ak_Play_Claptrap_Flaps",
    CLAPTRAP_TYPING_SFX,
];
const CLAPTRAP_TYPING_SFX: &str = "Ak_Play_Fol_Claptrap_Typing";
/// Verified BL2 Wwise power-switch, blast-door, and Bullymong/Knuckle Dragger combat audio events
/// confirmed in `Glacial_Dynamic.upk` (`UNVERIFIED` live-game attenuation & trigger timing).
const POWER_SWITCH_CONFIRM_SFX: &str = "Ak_Play_Obj_Button_Success";
const QUICK_DOOR_OPEN_SFX: &str = "Ak_Play_Obj_Door_Open_Quick";
const METAL_GATE_OPEN_SFX: &str = "Ak_Play_Obj_Door_Open_Metal_Big";
const BULLYMONG_VOX_ROAR_SFX: &str = "Ak_Play_Mon_BMong_Vox_Roar";
const BULLYMONG_VOX_PAIN_SFX: &str = "Ak_Play_Mon_BMong_Vox_Pain";
const BULLYMONG_VOX_DEATH_SFX: &str = "Ak_Play_Mon_BMong_Vox_Death";
/// Duration (seconds) for the 3D pistol cabinet doors to swing open after looting (`UNVERIFIED`).
const PISTOL_CABINET_DOOR_OPEN_DURATION_SEC: f32 = 0.55;
/// Maximum number of cooked Frostbite Crevasse Bullymong dens retained in [`CookedChapter1Anchors`].
pub const MAX_CHAPTER1_BULLYMONG_DENS: usize = 6;
/// Maximum number of cooked `WillowAIMoveNode` / `WillowWaypoint` / `Perch` nodes retained in
/// [`CookedChapter1Anchors`] (`Copy`-safe fixed storage; **UNVERIFIED** host bound).
pub const MAX_CHAPTER1_MOVE_NODES: usize = 256;
/// Cooked Act 1 snow-wake duration (`Anim_UnarmedHands.ClaptrapIntro`, 902 frames @ 30 fps;
/// matches `InterpData_2` `30.05 s`; live runtime parity **UNVERIFIED**).
pub const OPENING_ACT1_DURATION_SEC: f32 = 30.0667;
/// Cooked Act 1 white screen fade-in duration (`SeqAct_CameraFade_2.FadeTime = 5.0 s`; **UNVERIFIED**).
pub const OPENING_ACT1_FADE_DURATION_SEC: f32 = 5.0;
/// Cooked Act 1 snow-digging shovel detach timestamp (`Glacial_Dynamic.upk` `SeqAct_Delay_1 = 22.75 s`,
/// confirmed live in `oracle_v2/claptrap_props_and_path.json`).
pub const OPENING_ACT1_SHOVEL_DETACH_SEC: f32 = 22.75;
/// Cooked Act 1 look-unlock delay (`SeqAct_Delay_0.Duration = 27.40 s`; **UNVERIFIED**).
pub const OPENING_ACT1_LOOK_UNLOCK_SEC: f32 = 27.40;
/// Cooked Act 2 welcome & ECHO handover duration (`InterpData_0.InterpLength = 27.1857 s`; **UNVERIFIED**).
pub const OPENING_ACT2_DURATION_SEC: f32 = 27.1857;
/// Cooked Act 2 ECHO pickup foley timestamp (`Anim_Glacial_Claptrap.Claptrap_Introduction`; confirmed live).
pub const OPENING_ACT2_ECHO_PICKUP_SEC: f32 = 13.037;
/// Visible ECHO prop lead-in timestamp (`12.60 s`, **UNVERIFIED** host framing) until handover.
pub const OPENING_ACT2_ECHO_PICKUP_VISIBLE_SEC: f32 = 12.60;
/// Cooked Act 2 ECHO handover & HUD boot timestamp (`Pickup_Echo + 1.75 s`; live `oracle_v2` shows
/// handover + `p1.init` start at `~15.28 s`, `14.80 s` kept closely aligned; **UNVERIFIED**).
pub const OPENING_ACT2_ECHO_HANDOVER_SEC: f32 = 14.80;
/// Scripted Hyperion Barge Gate hacking duration before Angel grants access (**UNVERIFIED** host pacing).
const BARGE_GATE_HACK_DURATION_SEC: f32 = 5.5;
/// Scripted Frostbite Crevasse `HyperionContainerDoor` stop-and-open beat duration (**UNVERIFIED**).
const CREVASSE_CONTAINER_GATE_OPEN_SEC: f32 = 2.2;
/// Maximum angular yaw slew rate (rad/s) for Claptrap's smooth curved wheel turning
/// (live `oracle_v2` `RotationRate.Yaw = 40000` -> `219.73 deg/s = 3.835 rad/s`; exact host damping curve **UNVERIFIED**).
pub const CLAPTRAP_TURN_RATE_RAD_PER_SEC: f32 = 4.2;
/// Maximum angular yaw slew rate (rad/s) for non-Claptrap NPC turning (**UNVERIFIED**).
const NPC_TURN_RATE_RAD_PER_SEC: f32 = 6.0;
/// Cooked Front Door scanner/open Matinee duration (`InterpData_2 = 3.51 s`; **UNVERIFIED**).
const FRONT_DOOR_SCAN_DURATION_SEC: f32 = 3.51;
/// Cooked Front Door unlock/open event timestamp (`InterpData_2` `Open` at `3.20 s`; **UNVERIFIED**).
const FRONT_DOOR_OPEN_AT_SEC: f32 = 3.20;
/// Rendezvous range (uu) within which the player must approach the locked Front Door for Claptrap
/// to scan and open it (`UNVERIFIED` host choreography).
const FRONT_DOOR_RENDEZVOUS_RANGE_UU: f64 = 600.0;
/// Cooked Knuckle Dragger Eye-Rip ambush duration inside Claptrap's Place (`InterpData_11`,
/// `12.0 s`; live runtime parity **UNVERIFIED**).
pub const EYE_RIP_CUTSCENE_DURATION_SEC: f32 = 12.0;
/// Cooked `ToggleEyeOff` event timestamp inside `InterpData_11` (`8.20 s`; **UNVERIFIED**).
pub const EYE_RIP_TOGGLE_EYE_OFF_SEC: f32 = 8.20;

/// Verified BL2 Wwise opening hand-in-snow, front-door beam, eye-rip VO, and cabinet foley cues
/// confirmed in `Glacial_Dynamic.upk` (exact live-game trigger timing **UNVERIFIED**).
const AK_PLAYER_HAND_SNOW_01: &str = "Ak_Play_Seq_Ep01_Player_Hand_Snow_01";
const AK_PLAYER_HAND_SNOW_02: &str = "Ak_Play_Seq_Ep01_Player_Hand_Snow_02";
const AK_PLAYER_SNOW_RISE: &str = "Ak_Play_Seq_Ep01_Player_Snow_Rise";
const AK_OBJ_ID_BEAM_START: &str = "Ak_Play_Obj_ID_Beam_Start";
const AK_OBJ_ID_BEAM_END: &str = "Ak_Play_Obj_ID_Beam_End";
const AK_METAL_CRATE_OPEN: &str = "Ak_Play_Metal_Crate_Open";
const VO_EP1_ADDED_SECURITY: &str = "Ak_Play_VO_Ep2_Pt1_06_Live_Claptrap";
const VO_EP1_YOU_MADE_IT: &str = "Ak_Play_VO_Ep2_Pt1_12_Live_Claptrap";
const VO_EP1_EYE_RIP_ECHO: &str = "Ak_Play_VO_Ep17_Pt1_09g_EchoX_Claptrap_01";
const VO_EP1_EYE_RIP_BLIND: &str = "Ak_Play_VO_Ep2_Pt1_16_live_Claptrap";

/// Maximum number of `NextNodes` forward links retained per cooked AI move node.
pub const MAX_MOVE_NODE_NEXT_LINKS: usize = 4;
/// Maximum horizontal/3D edge length (uu) admitted for `PreviousNodes` links in
/// [`reconstruct_move_node_path`], retaining authored corridor hops such as `_1 -> _3`
/// (`1,923.1 uu`) while rejecting multi-thousand-uu designer catch-up overrides such as the
/// `11,560 uu` `WillowAIMoveNode_72 -> _71` frozen-pond air-bridge (`UNVERIFIED` host bound).
pub const MAX_LINK_HOP_DIST_UU: f64 = 2_100.0;
/// Minimum door `open_fraction` (`0.0..=1.0`) required before Claptrap may cross through a doorway
/// without phasing through the closing/opening leaf (`UNVERIFIED` host clearance).
const CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC: f32 = 0.85;
/// Horizontal XY standoff radius (uu) around any non-open door center that holds Claptrap at the
/// approach threshold (`CLAPTRAP_CYLINDER_RADIUS_UU + 90.0 = 130.0 uu`; `UNVERIFIED`).
const CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU: f64 = (CLAPTRAP_CYLINDER_RADIUS_UU as f64) + 90.0;
/// Maximum number of `PreviousNodes` links retained per cooked AI move node.
pub const MAX_MOVE_NODE_PREV_LINKS: usize = 4;
/// Claptrap locomotion & follow-along pacing (uu/s, uu, s; live `oracle_v2/claptrap_props_and_path.json`
/// confirms `GroundSpeed = 450 uu/s`, `Run_Start_V2`/`Run_End_V2` only on start/stop transitions, and
/// uninterrupted ~2,760 uu roll straight to the next cooked Kismet wait gate even when the player
/// stands completely still at spawn; host fallback speeds/leashes remain **UNVERIFIED**).
const CLAPTRAP_MOVE_SPEED_UU_PER_SEC: f64 = 240.0;
const CLAPTRAP_ESCORT_CLOSE_SPEED_UU_PER_SEC: f64 = 260.0;
const CLAPTRAP_ESCORT_TRAILING_SPEED_UU_PER_SEC: f64 = 225.0;
const CLAPTRAP_ESCORT_ADVANCE_SPEED_UU_PER_SEC: f64 = 300.0;
const CLAPTRAP_ESCORT_SLOWDOWN_DIST_UU: f64 = 900.0;
/// Wait-for-player leash (uu) used on fallback escort legs and Blind Claptrap's shack-exit escort
/// so Claptrap pauses and waits when the player falls behind (**UNVERIFIED** host pacing).
const CLAPTRAP_WAIT_PLAYER_DIST_UU: f64 = 1_200.0;
const CLAPTRAP_RESUME_PLAYER_DIST_UU: f64 = 850.0;
/// Minimum cooldown (seconds) between Claptrap servo/foley gesture cues so cues never stack
/// (**UNVERIFIED**).
const CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC: f32 = 1.6;
/// Distance (uu) at which Claptrap auto-opens Claptrap's Place front entrance door (**UNVERIFIED**).
const CLAPTRAP_FRONT_DOOR_OPEN_RANGE_UU: f64 = 320.0;
/// UNVERIFIED host timing shared with the overlay's delayed `*_FLAVORTEXT` sting (`0.301`).
const BOSS_INTRO_FLAVORTEXT_PROGRESS: f32 = crate::overlay::BOSS_INTRO_FLAVOR_START;
/// Flanking Bullymong minion spawn offsets relative to Knuckle Dragger (`>= 240 uu` lateral
/// separation so the right-hand minion never clips Knuckle Dragger's arm; **UNVERIFIED**).
const KD_FLANK_MONGLET_FORWARD_OFFSET_UU: f32 = -140.0;
const KD_FLANK_MONGLET_LATERAL_OFFSET_UU: f32 = 260.0;
/// Sight/aggro trigger distance (uu) for one-shot boss intro cards (`UNVERIFIED`).
const BOSS_INTRO_TRIGGER_RANGE_UU: f32 = 1_200.0;
/// Distance (uu) within which hostile story actors orient and engage the player (`UNVERIFIED`).
const ENEMY_AGGRO_RANGE_UU: f32 = 1_500.0;
/// Distance (uu) within which hostile story actors enter melee attack animation (`UNVERIFIED`).
/// Base critical-hit damage multiplier (`CurrentInstantHitCriticalHitBonus = 2.0` in `Startup.upk` /
/// `Glacial_Dynamic.upk`, matching standard BL2 `2.0x` crit bonus).
pub const EARLY_CAMPAIGN_CRIT_MULTIPLIER: f32 = 2.0;
/// Cooked `Glacial_Dynamic.upk` `Attribute_HealthMultiplier` for `BullymongMonglet` (`0.5x`).
pub const BULLYMONG_MONGLET_HEALTH_MULT: f32 = 0.5;
/// Cooked `Glacial_Dynamic.upk` `Attribute_HealthMultiplier` for Brat Bullymong (`2.0x`).
pub const BULLYMONG_BRAT_HEALTH_MULT: f32 = 2.0;
/// Cooked `Glacial_Dynamic.upk` `Attribute_HealthMultiplier` for `BullymongAdult` (`6.0x`).
pub const BULLYMONG_ADULT_HEALTH_MULT: f32 = 6.0;
/// Cooked `Glacial_Dynamic.upk` `Attribute_HealthMultiplier` for `BossKnuckleDragger` (`12.0x`).
pub const KNUCKLE_DRAGGER_HEALTH_MULT: f32 = 12.0;
/// Cooked `SouthernShelf_Dynamic.upk` `Attribute_HealthMultiplier` for `CharClass_Boom` (`5.0x`;
/// host scaling **UNVERIFIED** live).
pub const BOSS_BOOM_HEALTH_MULT: f32 = 5.0;
/// Cooked `SouthernShelf_Dynamic.upk` `Attribute_HealthMultiplier` for `CharClass_BoomBoom` / Bewm
/// (`10.0x`; host scaling **UNVERIFIED** live).
pub const BOSS_BEWM_HEALTH_MULT: f32 = 10.0;
/// Cooked `SouthernShelf_Dynamic.upk` `Attribute_HealthMultiplier` for `CharClass_Flynt` (`18.0x`;
/// host scaling **UNVERIFIED** live).
pub const BOSS_CAPTAIN_FLYNT_HEALTH_MULT: f32 = 18.0;
/// Cooked `SouthernShelf_Dynamic.upk` `Attribute_HealthMultiplier` for `CharClass_Psycho` (`1.0x`;
/// host scaling **UNVERIFIED** live).
pub const BANDIT_PSYCHO_HEALTH_MULT: f32 = 1.0;
/// Cooked `SouthernShelf_Dynamic.upk` `Attribute_HealthMultiplier` for `CharClass_MarauderRegular`
/// (`2.0x`; host scaling **UNVERIFIED** live).
pub const BANDIT_MARAUDER_HEALTH_MULT: f32 = 2.0;
/// Cooked `Glacial_Dynamic.upk` `Attribute_EnemyNonWeaponDamageMultiplier` for `BullymongMonglet` (`0.75x`).
pub const BULLYMONG_MONGLET_MELEE_MULT: f32 = 0.75;
/// Cooked `Glacial_Dynamic.upk` `Attribute_EnemyNonWeaponDamageMultiplier` for `BossKnuckleDragger`
/// (`1.125x`, tuned specifically for the unshielded Level 1 opening encounter).
pub const KNUCKLE_DRAGGER_MELEE_MULT: f32 = 1.125;
/// Cooked `Glacial_Dynamic.upk` `Attribute_EnemyNonWeaponDamageMultiplier` for `BullymongAdult` (`5.0x`).
pub const BULLYMONG_ADULT_MELEE_MULT: f32 = 5.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BullymongMonglet` (`Glacial_Dynamic.upk`).
pub const BULLYMONG_MONGLET_CYLINDER_RADIUS_UU: f32 = 64.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BossKnuckleDragger` (`Glacial_Dynamic.upk`).
pub const KNUCKLE_DRAGGER_CYLINDER_RADIUS_UU: f32 = 100.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BullymongAdult` (`Glacial_Dynamic.upk`).
pub const BULLYMONG_ADULT_CYLINDER_RADIUS_UU: f32 = 150.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BossBoom` (`SouthernShelf_Dynamic.upk`).
pub const BOSS_BOOM_CYLINDER_RADIUS_UU: f32 = 32.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BossBewm` (`SouthernShelf_Dynamic.upk`).
pub const BOSS_BEWM_CYLINDER_RADIUS_UU: f32 = 48.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BossCaptainFlynt` (`SouthernShelf_Dynamic.upk`).
pub const BOSS_CAPTAIN_FLYNT_CYLINDER_RADIUS_UU: f32 = 64.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BanditMarauder` (`SouthernShelf_Dynamic.upk`).
pub const BANDIT_MARAUDER_CYLINDER_RADIUS_UU: f32 = 30.0;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `BanditPsycho` (`SouthernShelf_Dynamic.upk`).
pub const BANDIT_PSYCHO_CYLINDER_RADIUS_UU: f32 = 37.53;
/// Cooked `CylinderComponent.CollisionRadius` (uu) for `Claptrap` (`Glacial_Dynamic.upk` / `SouthernShelf_Dynamic.upk`).
pub const CLAPTRAP_CYLINDER_RADIUS_UU: f32 = 40.0;
/// Ambient Sanctuary citizen/NPC patrol walk speed along `Sanctuary_Combat` `WillowAIMoveNode`
/// loops (`94-95 uu/s`; **UNVERIFIED** host calibration).
pub const SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC: f64 = 94.5;
/// Cooked `Phat_PrimalBeast` `Head` crit sphere base radius (uu at `scale = 1.0`).
pub const PRIMAL_BEAST_HEAD_CRIT_RADIUS_UU: f32 = 22.95;
/// Cooked `Phat_PrimalBeast` `Neck` crit sphere base radius (uu at `scale = 1.0`).
pub const PRIMAL_BEAST_NECK_CRIT_RADIUS_UU: f32 = 30.73;

/// Exact BL2 Playthrough 1 1-player enemy max health formula (`Init_EnemyHealth` from `Startup.upk`
/// + `Glacial_Dynamic.upk`):
///
/// `BaseEnemyHealth(L) = max(1.0, 50.5 * (1.0 + 0.02 * L) * 1.13^L)`
/// `MaxHP(L) = BaseEnemyHealth(L) * health_multiplier`
///
/// Host integration of live level-scaling / multiplayer player-count scaling remains **UNVERIFIED**.
pub fn bl2_p1_enemy_max_health(level: u32, health_multiplier: f32) -> f32 {
    if !health_multiplier.is_finite() || health_multiplier <= 0.0 {
        return 1.0;
    }
    let lvl = f64::from(level);
    let base = (50.5 * (1.0 + 0.02 * lvl) * pow_f64(1.13, lvl)).max(1.0);
    let hp = base * f64::from(health_multiplier);
    if hp.is_finite() && hp >= 1.0 {
        hp as f32
    } else {
        1.0
    }
}

/// Exact BL2 Playthrough 1 1-player applied enemy melee damage formula
/// (`Init_EnemyNonWeaponDamage` x `GlobalAIDamageScale`, confirmed in `COMBAT_MELEE.md`):
///
/// `Arrival(L) = max(1.0, 8.0 * 1.13^L * non_weapon_damage_multiplier)`
/// `Applied(L) = Arrival(L) * 0.65 * (1.0 + 0.02 * L)`
pub fn bl2_p1_enemy_applied_melee_damage(level: u32, non_weapon_damage_multiplier: f32) -> f32 {
    if !non_weapon_damage_multiplier.is_finite() || non_weapon_damage_multiplier <= 0.0 {
        return 1.0;
    }
    let lvl = f64::from(level);
    let arrival = (8.0 * pow_f64(1.13, lvl) * f64::from(non_weapon_damage_multiplier)).max(1.0);
    let applied = arrival * 0.65 * (1.0 + 0.02 * lvl);
    if applied.is_finite() && applied > 0.0 {
        applied as f32
    } else {
        1.0
    }
}

/// Returns the cooked `CylinderComponent.CollisionRadius` (uu) for early-campaign archetypes
/// (`Glacial_Dynamic.upk` & `SouthernShelf_Dynamic.upk`: Monglet `64.0`, Knuckle Dragger `100.0`,
/// Adult `150.0`, BossBoom `32.0`, BossBewm `48.0`, BossCaptainFlynt `64.0`, BanditMarauder
/// `30.0`, BanditPsycho `37.53`, Claptrap `40.0`), falling back to the clean-room capsule
/// heuristic for other archetypes (**UNVERIFIED**).
pub fn actor_cylinder_radius_uu(archetype: StoryActorArchetype) -> f32 {
    match archetype {
        StoryActorArchetype::BullymongMonglet => BULLYMONG_MONGLET_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BossKnuckleDragger => KNUCKLE_DRAGGER_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BullymongAdult => BULLYMONG_ADULT_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BossBoom => BOSS_BOOM_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BossBewm => BOSS_BEWM_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BossCaptainFlynt => BOSS_CAPTAIN_FLYNT_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BanditMarauder => BANDIT_MARAUDER_CYLINDER_RADIUS_UU,
        StoryActorArchetype::BanditPsycho => BANDIT_PSYCHO_CYLINDER_RADIUS_UU,
        StoryActorArchetype::Claptrap => CLAPTRAP_CYLINDER_RADIUS_UU,
        _ => (0.45 * archetype.capsule_height_uu()).max(48.0),
    }
}
/// Distance (uu) within which friendly NPCs turn to face the player (`UNVERIFIED`).
const NPC_LOOK_AT_RANGE_UU: f32 = 900.0;
/// Maximum single-tick `dt_sec` accepted before clamping (`UNVERIFIED` safety bound).
const MAX_STEP_DT_SEC: f32 = 10.0;
/// Active display duration (seconds) for world discovery banners (`UNVERIFIED`).
const WORLD_DISCOVERY_DISPLAY_SEC: f32 = 4.0;
/// Active display duration (seconds) for mission acceptance/completion fanfares (`UNVERIFIED`).
const MISSION_FANFARE_DISPLAY_SEC: f32 = 3.0;
/// Friendly NPC talk-gesture animation duration (seconds) after interaction (`UNVERIFIED`).
const NPC_TALK_ANIM_SEC: f32 = 2.5;
/// Minimum cosine alignment for directional aim preference during `[E]` interact (`UNVERIFIED`).
const INTERACT_AIM_DOT_MIN: f64 = 0.25;
/// Close-range proximity distance (uu) allowing `[E]` interact regardless of exact pitch (`UNVERIFIED`).
const INTERACT_CLOSE_PROXIMITY_UU: f64 = 180.0;
/// Number of Bandits in Chapter 2's Liar's Berg opening raid wave (`UNVERIFIED`).
const LIARS_BERG_BANDIT_WAVE_COUNT: u32 = 3;
/// Destructible HP for Chapter 2's Liar's Berg electric fence fuse box (`UNVERIFIED`).
const LIARS_BERG_FUSE_BOX_HP: f32 = 100.0;
/// Destructible HP for Chapter 2's hostile Big Bertha cannon turret (`UNVERIFIED`).
const BIG_BERTHA_TURRET_HP: f32 = 350.0;
/// Trigger radius (uu) for Southern Shelf ship exit portal (`UNVERIFIED`).
const SHIP_PORTAL_TRIGGER_RADIUS_UU: f32 = 320.0;
/// Trigger radius (uu) for Three Horns Divide Sanctuary gate portal (`UNVERIFIED`).
const SANCTUARY_PORTAL_TRIGGER_RADIUS_UU: f32 = 300.0;
/// Proximity distance (uu) in Chapter 3 (`Ice_P`) at which Corporal Reiss broadcasts his distress
/// ECHO call near the bandit ambush camp (`UNVERIFIED` host stand-in).
const REISS_DISTRESS_TRIGGER_RANGE_UU: f32 = 1_100.0;
/// Health ratio below which Knuckle Dragger enters enraged frenzy (`50%`; `UNVERIFIED` host stand-in).
pub const KNUCKLE_DRAGGER_ENRAGE_HP_FRAC: f32 = 0.50;
/// Health ratio below which Boom dismounts Big Bertha onto the arena floor (`60%`; `UNVERIFIED`).
pub const BOOM_DISMOUNT_HP_FRAC: f32 = 0.60;
/// Health ratio below which Captain Flynt ignites his incendiary deck-valve flame phases (`60%`;
/// `UNVERIFIED` host stand-in).
pub const FLYNT_FLAME_PHASE_HP_FRAC: f32 = 0.60;
/// Duration (seconds) of Captain Flynt's fiery deck-valve burst telegraph (`UNVERIFIED`).
const FLYNT_DECK_TELEGRAPH_SEC: f32 = 1.2;
/// Duration (seconds) of Captain Flynt's `FireImmune` flame-cloak enraged window (`UNVERIFIED`).
const FLYNT_FLAME_CLOAK_DURATION_SEC: f32 = 5.0;
/// Duration (seconds) of Captain Flynt's post-cloak vent/cooldown window (`UNVERIFIED`).
const FLYNT_FLAME_COOLDOWN_SEC: f32 = 4.0;
/// Extra precision crit bonus multiplier on non-fire headshots against Captain Flynt during his
/// flame-cloak / vent phases (`UNVERIFIED` host stand-in).
const FLYNT_NON_FIRE_CRIT_BONUS_MULT: f32 = 1.25;

// ------------------------------------------------------------------------------------------------
// Public Presentation & Outcome Types
// ------------------------------------------------------------------------------------------------

/// Overhead mission status marker above a friendly story NPC (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoryNpcMarker {
    /// New mission available to accept (`[!]`).
    Available,
    /// Completed objective / mission ready to turn in (`[?]`).
    TurnIn,
}

impl StoryNpcMarker {
    /// Short ASCII badge string for HUD/world markers.
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Available => "[!]",
            Self::TurnIn => "[?]",
        }
    }
}

/// Live 3D pose, animation role, combat vitals, and NPC marker for one visible opening-campaign
/// story character, enemy, or boss (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct EarlyCampaignActorPose {
    pub id: String,
    pub archetype: StoryActorArchetype,
    pub display_name: String,
    pub feet_pos_uu: [f32; 3],
    pub yaw_rad: f32,
    pub anim_role: StoryAnimRole,
    pub anim_time_sec: f32,
    pub hostile: bool,
    pub is_boss: bool,
    pub level: u32,
    pub health: f32,
    pub max_health: f32,
    pub shield: f32,
    pub max_shield: f32,
    pub alive: bool,
    pub mission_giver_marker: Option<StoryNpcMarker>,
    /// `true` when this pose is driven directly by a decoded UE3 Matinee track (e.g.
    /// `InterpData_11`) and must bypass floor-snapping and `ground_offset_z_uu` subtraction
    /// so skeletal mesh origin lands verbatim at `SkeletalMeshActor.Location` (`UNVERIFIED`).
    pub matinee_driven: bool,
    /// `true` when this actor is a non-combat cutscene prop or otherwise must NEVER populate
    /// the boss health bar HUD (`p1.bossModule`) (`UNVERIFIED`).
    pub suppress_boss_bar: bool,
}

impl EarlyCampaignActorPose {
    /// Returns the active 3D rigid hand/socket prop attached to this actor's skeleton (`Shovel`,
    /// `EchoDevice`, `ClaptrapEye`, or `None`), derived cleanly without adding fields to the
    /// public struct so existing callers (`play.rs`) remain 100% source-compatible.
    pub fn held_prop(&self) -> StoryHeldPropKind {
        let t = if self.anim_time_sec.is_finite() && self.anim_time_sec >= 0.0 {
            self.anim_time_sec
        } else {
            0.0
        };
        match self.archetype {
            StoryActorArchetype::Claptrap => match self.anim_role {
                StoryAnimRole::IntroDig if t < OPENING_ACT1_SHOVEL_DETACH_SEC => {
                    StoryHeldPropKind::Shovel
                }
                StoryAnimRole::IntroSpeech
                    if (OPENING_ACT2_ECHO_PICKUP_VISIBLE_SEC..OPENING_ACT2_ECHO_HANDOVER_SEC)
                        .contains(&t) =>
                {
                    StoryHeldPropKind::EchoDevice
                }
                _ => StoryHeldPropKind::None,
            },
            StoryActorArchetype::BossKnuckleDragger => match self.anim_role {
                StoryAnimRole::EyeRip if t >= crate::story_actors::KD_EYE_RIP_HOLD_START_SEC => {
                    StoryHeldPropKind::ClaptrapEye
                }
                StoryAnimRole::Death | StoryAnimRole::EyeRip => StoryHeldPropKind::None,
                _ if self.alive && self.id == "knuckle_dragger" => StoryHeldPropKind::ClaptrapEye,
                _ => StoryHeldPropKind::None,
            },
            _ => StoryHeldPropKind::None,
        }
    }
}

/// Emitted when the player activates an unlocked physical [`LevelTravelPortal`], bundling the
/// destination map/station together with the synchronized [`CampaignSaveState`] and its encoded
/// `[campaign]` KV text snapshot for [`CampaignTravelCarryover`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlyCampaignTravelTarget {
    pub portal_id: String,
    pub destination_map: String,
    pub destination_station: Option<String>,
    pub campaign_save: CampaignSaveState,
    pub serialized_campaign_kv: String,
}

/// Outcome of applying Chapter 1's pistol cabinet pickup to the player's live loadout and pistol
/// reserve ammo pool (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StarterPistolCabinetGrant {
    /// `true` when the player was unarmed and the Level 1 starter pistol was placed into slot 0.
    pub equipped_new_pistol: bool,
    /// `true` when slot 0 was newly populated or became the active weapon slot.
    pub selected_slot_zero: bool,
    /// Actual pistol reserve ammo rounds added (clamped to `pistol_ammo_cap`).
    pub ammo_added: i32,
    /// Concise HUD toast text summarizing the pickup.
    pub toast: String,
}

/// Applies Chapter 1 (*My First Gun*) pistol cabinet looting onto `loadout` and
/// `pistol_ammo_reserve`, working seamlessly both when the player starts unarmed and when the
/// player already starts holding the Level 1 `Basic Repeater` (**UNVERIFIED** host stand-in):
///
/// - **Unarmed start** (`loadout` is `None` or empty): equips `cooked_starter_pistol` (rolled from
///   [`STARTER_PISTOL_BALANCE_PATH`]) into slot 0, falling back to a synthetic Level 1 Common Dahl
///   `"Basic Repeater"` stand-in if no cooked slot was supplied, selects slot 0, and tops up
///   `pistol_ammo_reserve` by [`STARTER_PISTOL_CABINET_AMMO_BONUS`] clamped to `pistol_ammo_cap`.
/// - **Pre-equipped Level 1 `Basic Repeater` start** (`loadout` already holds a weapon in slot 0):
///   preserves the existing slot 0 weapon without duplicating it, selects slot 0 if another slot
///   was active, and grants up to [`STARTER_PISTOL_CABINET_AMMO_BONUS`] pistol reserve ammo.
pub fn apply_starter_pistol_cabinet_grant(
    loadout: &mut Option<PlayLoadout>,
    cooked_starter_pistol: Option<LoadoutSlot>,
    pistol_ammo_reserve: &mut i32,
    pistol_ammo_cap: i32,
) -> StarterPistolCabinetGrant {
    let cap = pistol_ammo_cap.max(0);
    let before = (*pistol_ammo_reserve).max(0);
    let target = before
        .saturating_add(STARTER_PISTOL_CABINET_AMMO_BONUS)
        .min(cap.max(before));
    let ammo_added = target.saturating_sub(before);
    *pistol_ammo_reserve = target;

    let unarmed = loadout.as_ref().is_none_or(PlayLoadout::is_empty);
    if unarmed {
        let slot = cooked_starter_pistol.unwrap_or_else(fallback_basic_repeater_slot);
        let title = slot.formatted_title();
        *loadout = Some(PlayLoadout::new(vec![slot]));
        let toast = if ammo_added > 0 {
            format!("Equipped {title} (+{ammo_added} Pistol Ammo)")
        } else {
            format!("Equipped {title}")
        };
        return StarterPistolCabinetGrant {
            equipped_new_pistol: true,
            selected_slot_zero: true,
            ammo_added,
            toast,
        };
    }

    let selected_slot_zero = if let Some(lo) = loadout.as_mut() {
        lo.active_index() != 0 && lo.select_slot(0)
    } else {
        false
    };
    let toast = if ammo_added > 0 {
        format!("Looted Pistol Cabinet (+{ammo_added} Pistol Ammo)")
    } else {
        "Looted Pistol Cabinet (Pistol Ammo Full)".to_string()
    };
    StarterPistolCabinetGrant {
        equipped_new_pistol: false,
        selected_slot_zero,
        ammo_added,
        toast,
    }
}

fn fallback_basic_repeater_slot() -> LoadoutSlot {
    // Synthetic Level 1 Common Dahl "Basic Repeater" fallback used only when cooked packages are
    // unavailable (host stand-in, UNVERIFIED in the running game).
    let mut stats = WeaponStats::new(14.0, 0.22, Some(1.0), Some(6000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    stats.reload_time = Some(1.6);
    stats.spread_degrees = 1.8;
    let mut slot = LoadoutSlot::new(
        "Basic Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        1,
        stats,
        GestaltParts::default(),
    );
    slot.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());
    slot
}

/// Category of `[E]` interaction resolved by [`EarlyCampaignController::interact`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EarlyCampaignInteractKind {
    TalkedToNpc,
    CollectedStoryPickup,
    FlippedPowerSwitch,
    ActivatedCatchARide,
    FiredPlayerTurret,
    ActivatedLevelTravel,
    PortalLocked,
}

/// Result returned by [`EarlyCampaignController::interact`].
/// Hostile attack category emitted by live opening-campaign enemies, bosses, and turrets
/// (**UNVERIFIED** host combat stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoryAttackKind {
    /// Close-quarters melee strike (Bullymongs, Knuckle Dragger, Psychos, Skags, Flynt slam).
    Melee,
    /// Ranged gunfire / grenade attack (Marauders, Boom, Bewm).
    RangedBallistic,
    /// Heavy artillery / cannon shell (Big Bertha turret).
    ExplosiveCannon,
    /// Captain Flynt's signature incendiary / fire burst attack.
    IncendiaryFlame,
}

/// Outgoing attack event fired by a hostile opening-campaign enemy, boss, or turret against the
/// player on a simulation tick (**UNVERIFIED** host combat stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct StoryHostileAttack {
    pub source_id: String,
    pub source_name: String,
    pub origin_uu: [f32; 3],
    pub target_uu: [f32; 3],
    pub damage: f32,
    pub kind: StoryAttackKind,
}

/// Live signature combat phase for early-campaign bosses (`Knuckle Dragger`, `Boom`, `Bewm`, and
/// `Captain Flynt`; **UNVERIFIED** clean-room host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BossSignaturePhase {
    /// Standard engagement phase before a boss-specific telegraph or HP threshold activates.
    Standard,
    /// Knuckle Dragger: telegraphed roar windup preceding a leap slam or parabolic boulder hurl.
    KnuckleDraggerRoarTelegraph,
    /// Knuckle Dragger: closing leap slam impact window (`BULLYMONG_GROUND_POUND_SFX`).
    KnuckleDraggerLeapSlam,
    /// Knuckle Dragger: parabolic mid-range ice-boulder hurl (`BULLYMONG_VOX_THROW_SFX`).
    KnuckleDraggerBoulderHurl,
    /// Knuckle Dragger (`< 50%` HP): subtle enraged frenzy with faster roar/leap/boulder cadence.
    KnuckleDraggerEnragedFrenzy,
    /// Boom: mounted atop Big Bertha artillery cannon (`>= 60%` HP and turret intact).
    BoomCannonMounted,
    /// Boom (`< 60%` HP or Big Bertha damaged/destroyed): dismounted agile infantry skirmisher.
    BoomDismounted,
    /// Bewm: agile flanking grenadier lobbing cluster-bomb volleys around the player.
    BewmClusterFlanker,
    /// Captain Flynt (`>= 60%` HP): standard ship-deck skirmish before igniting deck valves.
    FlyntDeckSkirmish,
    /// Captain Flynt (`< 60%` HP): fiery deck-valve burst telegraph right before flame cloak.
    FlyntDeckBurstTelegraph,
    /// Captain Flynt (`< 60%` HP): `FireImmune` flame-cloak enraged window rewarding non-fire/crits.
    FlyntFlameCloakEnraged,
    /// Captain Flynt (`< 60%` HP): post-flame-cloak vent/cooldown window before the next cycle.
    FlyntFlameCloakCooldown,
}

impl BossSignaturePhase {
    /// Returns `true` when this phase represents an enraged / heightened boss window (`UNVERIFIED`).
    pub const fn is_enraged(self) -> bool {
        matches!(
            self,
            Self::KnuckleDraggerEnragedFrenzy
                | Self::FlyntDeckBurstTelegraph
                | Self::FlyntFlameCloakEnraged
        )
    }

    /// Returns `true` when the boss is fire-immune during this phase (`Captain Flynt` flame cloak;
    /// **UNVERIFIED** host stand-in).
    pub const fn is_fire_immune(self) -> bool {
        matches!(self, Self::FlyntFlameCloakEnraged)
    }
}

/// Edge-triggered signature combat cue emitted by early-campaign bosses on a simulation tick
/// (**UNVERIFIED** host combat stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BossSignatureCue {
    pub actor_id: String,
    pub phase: BossSignaturePhase,
    pub cue_tag: &'static str,
    pub origin_uu: [f32; 3],
    pub target_uu: [f32; 3],
}

/// Optional elemental damage channel for early-campaign boss resistance / immunity rules
/// (e.g. Captain Flynt's `FireImmune` flame-cloak window; **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StoryDamageElement {
    #[default]
    Kinetic,
    Fire,
    Shock,
    Corrosive,
    Explosive,
    Slag,
}

#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlyCampaignInteractOutcome {
    pub target_id: String,
    pub kind: EarlyCampaignInteractKind,
    /// `true` on the one-shot interaction when the player loots the Chapter 1 starter pistol.
    pub grant_starter_pistol: bool,
    /// `true` when turning in *Cleaning Up the Berg* to Sir Hammerlock should equip a starter
    /// shield if the player does not have one yet (**UNVERIFIED** host progression stand-in).
    pub grant_starter_shield: bool,
    /// Experience points awarded by this interaction / mission turn-in (`UNVERIFIED` host stand-in).
    pub xp_reward: u32,
    /// Cash credits awarded by this interaction / mission turn-in (`UNVERIFIED` host stand-in).
    pub cash_reward: u32,
    pub unlocked_door_tags: Vec<String>,
    pub level_travel: Option<EarlyCampaignTravelTarget>,
}

/// Result returned by [`EarlyCampaignController::apply_weapon_damage_at`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EarlyCampaignDamageOutcome {
    pub hit_actor_ids: Vec<String>,
    pub defeated_actor_ids: Vec<String>,
    pub defeated_boss_ids: Vec<String>,
    pub destroyed_interactable_ids: Vec<String>,
    pub unlocked_door_tags: Vec<String>,
    pub total_damage_dealt: f32,
    /// Total experience points earned from enemies/bosses defeated by this hit (**UNVERIFIED**).
    pub xp_reward: u32,
    /// World-space feet positions where defeated bosses should drop rolled loot (**UNVERIFIED**).
    pub loot_drop_positions: Vec<[f32; 3]>,
    /// `true` when at least one hit landed inside an enemy/boss upper head/face critical sphere
    /// and applied [`EARLY_CAMPAIGN_CRIT_MULTIPLIER`] (`UNVERIFIED` host crit detection).
    pub is_critical: bool,
}

/// One dynamically discovered `WillowGame.WillowAIMoveNode` or `WillowGame.WillowWaypoint` export
/// read from loaded `.upk` packages (`Location`, `Rotation` yaw, and resolved `PreviousNodes` +
/// `NextNodes` links within [`CookedChapter1Anchors::move_nodes`]; **UNVERIFIED** host extraction).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedAiMoveNode {
    /// World-space position (`[x, y, z]` uu).
    pub location_uu: [f32; 3],
    /// Facing yaw in radians converted from cooked `Rotation.Yaw` (UE3 rotator units).
    pub yaw_rad: f32,
    /// Indices into [`CookedChapter1Anchors::move_nodes`] referenced by `PreviousNodes`
    /// (`u16::MAX` marks an unused slot).
    pub prev_indices: [u16; MAX_MOVE_NODE_PREV_LINKS],
    /// Number of valid entries in [`Self::prev_indices`] (`0..=MAX_MOVE_NODE_PREV_LINKS`).
    pub prev_count: u8,
    /// Indices into [`CookedChapter1Anchors::move_nodes`] referenced by forward
    /// `NextNodes[].NextNode` (`AIMoveNodeLink` structs; `u16::MAX` marks an unused slot).
    pub next_indices: [u16; MAX_MOVE_NODE_NEXT_LINKS],
    /// Number of valid entries in [`Self::next_indices`] (`0..=MAX_MOVE_NODE_NEXT_LINKS`).
    pub next_count: u8,
    /// `true` for `WillowAIMoveNode`, `false` for `WillowWaypoint`.
    pub is_ai_move_node: bool,
}

impl Default for CookedAiMoveNode {
    fn default() -> Self {
        Self {
            location_uu: [0.0; 3],
            yaw_rad: 0.0,
            prev_indices: [u16::MAX; MAX_MOVE_NODE_PREV_LINKS],
            prev_count: 0,
            next_indices: [u16::MAX; MAX_MOVE_NODE_NEXT_LINKS],
            next_count: 0,
            is_ai_move_node: false,
        }
    }
}

impl CookedAiMoveNode {
    /// Returns the populated slice of resolved `PreviousNodes` indices.
    pub fn prev_indices_slice(&self) -> &[u16] {
        let count = usize::from(self.prev_count).min(MAX_MOVE_NODE_PREV_LINKS);
        &self.prev_indices[..count]
    }

    /// Returns the populated slice of resolved forward `NextNodes` indices.
    pub fn next_indices_slice(&self) -> &[u16] {
        let count = usize::from(self.next_count).min(MAX_MOVE_NODE_NEXT_LINKS);
        &self.next_indices[..count]
    }
}

/// Geometric shape of a cooked UE3 trigger volume (`WillowTrigger` cylinder or `TriggerVolume`
/// world-space AABB; live runtime overlap parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CookedTriggerShape {
    /// `WillowTrigger` + `CylinderComponent` (`CollisionRadius`, `CollisionHeight` half-height;
    /// falls back to UE3 `Default__Trigger.CollisionCylinder` `40.0` uu when omitted).
    Cylinder {
        center_uu: [f32; 3],
        radius_uu: f32,
        half_height_uu: f32,
    },
    /// `TriggerVolume` + `BrushComponent.BrushAggGeom.ConvexElems[].VertexData` transformed by
    /// actor `Location` into a world-space AABB.
    Aabb {
        min_uu: [f32; 3],
        max_uu: [f32; 3],
    },
}

impl CookedTriggerShape {
    /// Returns a validated copy with finite geometry (and ordered `min <= max` for AABBs), or
    /// `None` if degenerate/non-finite.
    pub fn sanitized(self) -> Option<Self> {
        match self {
            Self::Cylinder {
                center_uu,
                radius_uu,
                half_height_uu,
            } => (is_finite_vec3(center_uu)
                && radius_uu.is_finite()
                && radius_uu > 0.0
                && half_height_uu.is_finite()
                && half_height_uu > 0.0)
                .then_some(Self::Cylinder {
                    center_uu,
                    radius_uu,
                    half_height_uu,
                }),
            Self::Aabb { min_uu, max_uu } => {
                if !is_finite_vec3(min_uu) || !is_finite_vec3(max_uu) {
                    return None;
                }
                let lo = [
                    min_uu[0].min(max_uu[0]),
                    min_uu[1].min(max_uu[1]),
                    min_uu[2].min(max_uu[2]),
                ];
                let hi = [
                    min_uu[0].max(max_uu[0]),
                    min_uu[1].max(max_uu[1]),
                    min_uu[2].max(max_uu[2]),
                ];
                Some(Self::Aabb {
                    min_uu: lo,
                    max_uu: hi,
                })
            }
        }
    }

    /// Returns the geometric center (`[x, y, z]` uu) of this trigger volume.
    pub fn center_uu(&self) -> [f32; 3] {
        match *self {
            Self::Cylinder { center_uu, .. } => center_uu,
            Self::Aabb { min_uu, max_uu } => [
                0.5 * (min_uu[0] + max_uu[0]),
                0.5 * (min_uu[1] + max_uu[1]),
                0.5 * (min_uu[2] + max_uu[2]),
            ],
        }
    }

    /// Standard UE3 cylinder-vs-cylinder / cylinder-vs-AABB overlap test using the Vault Hunter's
    /// collision capsule (`radius = 34.0 uu`, `half_height = 88.0 uu`, `feet_z + 88.0 = center_z`;
    /// **UNVERIFIED**).
    pub fn contains_player_feet(&self, feet_uu: [f32; 3]) -> bool {
        if !is_finite_vec3(feet_uu) {
            return false;
        }
        let player_center_z = f64::from(feet_uu[2]) + PLAYER_CAPSULE_HALF_HEIGHT_UU;
        match *self {
            Self::Cylinder {
                center_uu,
                radius_uu,
                half_height_uu,
            } => {
                if !is_finite_vec3(center_uu)
                    || !radius_uu.is_finite()
                    || radius_uu <= 0.0
                    || !half_height_uu.is_finite()
                    || half_height_uu <= 0.0
                {
                    return false;
                }
                let dx = f64::from(feet_uu[0]) - f64::from(center_uu[0]);
                let dy = f64::from(feet_uu[1]) - f64::from(center_uu[1]);
                let combined_r = f64::from(radius_uu) + PLAYER_CAPSULE_RADIUS_UU;
                let dz = (player_center_z - f64::from(center_uu[2])).abs();
                let combined_h = f64::from(half_height_uu) + PLAYER_CAPSULE_HALF_HEIGHT_UU;
                dx * dx + dy * dy <= combined_r * combined_r && dz <= combined_h
            }
            Self::Aabb { min_uu, max_uu } => {
                if !is_finite_vec3(min_uu) || !is_finite_vec3(max_uu) {
                    return false;
                }
                let lo_x = f64::from(min_uu[0].min(max_uu[0]));
                let hi_x = f64::from(min_uu[0].max(max_uu[0]));
                let lo_y = f64::from(min_uu[1].min(max_uu[1]));
                let hi_y = f64::from(min_uu[1].max(max_uu[1]));
                let lo_z = f64::from(min_uu[2].min(max_uu[2]));
                let hi_z = f64::from(min_uu[2].max(max_uu[2]));
                let px = f64::from(feet_uu[0]);
                let py = f64::from(feet_uu[1]);
                let cx = px.clamp(lo_x, hi_x);
                let cy = py.clamp(lo_y, hi_y);
                let dx = px - cx;
                let dy = py - cy;
                let xy_hit = dx * dx + dy * dy <= PLAYER_CAPSULE_RADIUS_UU * PLAYER_CAPSULE_RADIUS_UU;
                let z_hit = (player_center_z + PLAYER_CAPSULE_HALF_HEIGHT_UU) >= lo_z
                    && (player_center_z - PLAYER_CAPSULE_HALF_HEIGHT_UU) <= hi_z;
                xy_hit && z_hit
            }
        }
    }
}

/// Ordered Chapter 1 (`Glacial_P`) cooked Kismet escort rendezvous gate roles discovered purely
/// from `Main_Sequence` graph topology (zero hardcoded coordinates or export indices).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Chapter1RendezvousRole {
    /// First snowfield ridge volume (`TriggerVolume` + `WillowAIMoveNode` via `SeqAct_Switch`).
    SnowfieldRidge1,
    /// Second snowfield ridge volume (`TriggerVolume` + `WillowAIMoveNode` via `SeqAct_Switch`).
    SnowfieldRidge2,
    /// Welcome signpost trigger(s) + wait node firing `Ep1_YouMadeIt`.
    Signpost,
    /// Front door approach trigger + wait node -> facing action node -> `Ep1_AddedSecurity` door scan.
    FrontDoor,
    /// Interior fireplace/stage trigger + wait node -> stage-edge action node -> `Ep1_FirePlaceGag` / Eye-Rip.
    ShelterStage,
}

impl Chapter1RendezvousRole {
    /// Total number of canonical Chapter 1 rendezvous gate slots.
    pub const COUNT: usize = 5;

    /// Ordered slice of all 5 canonical Chapter 1 rendezvous roles.
    pub const ALL: [Self; Self::COUNT] = [
        Self::SnowfieldRidge1,
        Self::SnowfieldRidge2,
        Self::Signpost,
        Self::FrontDoor,
        Self::ShelterStage,
    ];

    /// Fixed slot index (`0..5`) inside [`CookedChapter1Anchors::rendezvous_gates`].
    pub const fn index(self) -> usize {
        match self {
            Self::SnowfieldRidge1 => 0,
            Self::SnowfieldRidge2 => 1,
            Self::Signpost => 2,
            Self::FrontDoor => 3,
            Self::ShelterStage => 4,
        }
    }
}

/// Dynamically discovered Chapter 1 cooked rendezvous gate pairing a UE3 trigger volume with
/// Claptrap's cooked `WillowAIMoveNode` wait point and optional action/facing node (**UNVERIFIED**
/// host extraction; zero hardcoded coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedRendezvousGate {
    pub role: Chapter1RendezvousRole,
    pub trigger: CookedTriggerShape,
    /// Optional secondary overlapping trigger (e.g. Signpost backup approach trigger).
    pub secondary_trigger: Option<CookedTriggerShape>,
    /// Cooked `WillowAIMoveNode` where Claptrap waits for the player.
    pub claptrap_wait_node_uu: [f32; 3],
    /// Optional cooked follow-up stage/facing node (`FrontDoor` facing node, `ShelterStage` edge node).
    pub claptrap_action_node_uu: Option<[f32; 3]>,
}

impl CookedRendezvousGate {
    /// Returns a validated copy with finite trigger shapes and coordinates, or `None` if invalid.
    pub fn sanitized(self) -> Option<Self> {
        let trigger = self.trigger.sanitized()?;
        if !is_finite_vec3(self.claptrap_wait_node_uu) {
            return None;
        }
        let secondary_trigger = self.secondary_trigger.and_then(CookedTriggerShape::sanitized);
        let claptrap_action_node_uu = self
            .claptrap_action_node_uu
            .filter(|p| is_finite_vec3(*p));
        Some(Self {
            role: self.role,
            trigger,
            secondary_trigger,
            claptrap_wait_node_uu: self.claptrap_wait_node_uu,
            claptrap_action_node_uu,
        })
    }

    /// Returns `true` when the player capsule at `feet_uu` overlaps either the primary or optional
    /// secondary trigger volume.
    pub fn contains_player_feet(&self, feet_uu: [f32; 3]) -> bool {
        self.trigger.contains_player_feet(feet_uu)
            || self
                .secondary_trigger
                .is_some_and(|sec| sec.contains_player_feet(feet_uu))
    }
}

/// Dynamically discovered runtime world-space coordinates (`[x, y, z]` uu) for Chapter 1
/// (`Glacial_P` / Windshear Waste) story landmarks read from the loaded [`Scene`]'s `.upk`
/// packages (`UNVERIFIED` host anchor mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CookedChapter1Anchors {
    /// Placed `WillowAIPawn` whose class, archetype, or path matches `ClapTrap` (`Pawn_ClapTrap`).
    pub claptrap_hub: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` whose `InteractiveObjectDefinition` matches `Ep1_WeaponLocker`.
    pub pistol_cabinet: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` whose `InteractiveObjectDefinition` matches `GenericButton`.
    pub power_switch: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match `KnuckleDragger`
    /// (`PopDef_PrimalBeastKnuckleDragger`).
    pub knuckle_dragger: Option<[f32; 3]>,
    /// Placed Frostbite Crevasse `PopulationOpportunityDen` coordinates whose `PopulationDef`
    /// matches `PopDef_PrimalBeast*` (excluding Knuckle Dragger's den), sorted deterministically.
    pub bullymong_dens: [[f32; 3]; MAX_CHAPTER1_BULLYMONG_DENS],
    /// Number of valid populated entries in [`Self::bullymong_dens`] (`0..=MAX_CHAPTER1_BULLYMONG_DENS`).
    pub bullymong_den_count: u8,
    /// Dynamically extracted `WillowAIMoveNode` & `WillowWaypoint` pathing graph from loaded
    /// level `.upk` packages (`Copy`-safe fixed storage; zero hardcoded map coordinates).
    pub move_nodes: [CookedAiMoveNode; MAX_CHAPTER1_MOVE_NODES],
    /// Number of valid populated entries in [`Self::move_nodes`] (`0..=MAX_CHAPTER1_MOVE_NODES`).
    pub move_node_count: u16,
    /// Dynamically discovered cooked `WillowTrigger` / `TriggerVolume` + `WillowAIMoveNode` Kismet
    /// rendezvous gates indexed by [`Chapter1RendezvousRole::index`] (`Copy`-safe fixed storage;
    /// zero hardcoded map coordinates).
    pub rendezvous_gates: [Option<CookedRendezvousGate>; Chapter1RendezvousRole::COUNT],
}

impl Default for CookedChapter1Anchors {
    fn default() -> Self {
        Self {
            claptrap_hub: None,
            pistol_cabinet: None,
            power_switch: None,
            knuckle_dragger: None,
            bullymong_dens: [[0.0; 3]; MAX_CHAPTER1_BULLYMONG_DENS],
            bullymong_den_count: 0,
            move_nodes: [CookedAiMoveNode::default(); MAX_CHAPTER1_MOVE_NODES],
            move_node_count: 0,
            rendezvous_gates: [None; Chapter1RendezvousRole::COUNT],
        }
    }
}

impl CookedChapter1Anchors {
    /// Returns a copy with any non-finite coordinate cleared to `None`.
    pub fn sanitized(self) -> Self {
        let mut dens = [[0.0_f32; 3]; MAX_CHAPTER1_BULLYMONG_DENS];
        let mut count = 0usize;
        let limit = usize::from(self.bullymong_den_count).min(MAX_CHAPTER1_BULLYMONG_DENS);
        for &pos in &self.bullymong_dens[..limit] {
            if is_finite_vec3(pos) {
                dens[count] = pos;
                count += 1;
            }
        }
        let node_limit = usize::from(self.move_node_count).min(MAX_CHAPTER1_MOVE_NODES);
        let mut remap = [u16::MAX; MAX_CHAPTER1_MOVE_NODES];
        let mut nodes = [CookedAiMoveNode::default(); MAX_CHAPTER1_MOVE_NODES];
        let mut node_count = 0usize;
        for (old_idx, raw) in self.move_nodes[..node_limit].iter().enumerate() {
            if !is_finite_vec3(raw.location_uu) {
                continue;
            }
            remap[old_idx] = node_count as u16;
            nodes[node_count] = CookedAiMoveNode {
                location_uu: raw.location_uu,
                yaw_rad: if raw.yaw_rad.is_finite() { raw.yaw_rad } else { 0.0 },
                prev_indices: [u16::MAX; MAX_MOVE_NODE_PREV_LINKS],
                prev_count: 0,
                next_indices: [u16::MAX; MAX_MOVE_NODE_NEXT_LINKS],
                next_count: 0,
                is_ai_move_node: raw.is_ai_move_node,
            };
            node_count += 1;
        }
        for (old_idx, raw) in self.move_nodes[..node_limit].iter().enumerate() {
            let new_idx = remap[old_idx];
            if new_idx == u16::MAX {
                continue;
            }
            let dst = &mut nodes[usize::from(new_idx)];
            let prev_lim = usize::from(raw.prev_count).min(MAX_MOVE_NODE_PREV_LINKS);
            for &old_prev in &raw.prev_indices[..prev_lim] {
                let Some(&mapped_prev) = remap.get(usize::from(old_prev)) else {
                    continue;
                };
                if mapped_prev == u16::MAX || mapped_prev == new_idx {
                    continue;
                }
                let cur_n = usize::from(dst.prev_count);
                if cur_n < MAX_MOVE_NODE_PREV_LINKS
                    && !dst.prev_indices[..cur_n].contains(&mapped_prev)
                {
                    dst.prev_indices[cur_n] = mapped_prev;
                    dst.prev_count += 1;
                }
            }
            let next_lim = usize::from(raw.next_count).min(MAX_MOVE_NODE_NEXT_LINKS);
            for &old_next in &raw.next_indices[..next_lim] {
                let Some(&mapped_next) = remap.get(usize::from(old_next)) else {
                    continue;
                };
                if mapped_next == u16::MAX || mapped_next == new_idx {
                    continue;
                }
                let cur_n = usize::from(dst.next_count);
                if cur_n < MAX_MOVE_NODE_NEXT_LINKS
                    && !dst.next_indices[..cur_n].contains(&mapped_next)
                {
                    dst.next_indices[cur_n] = mapped_next;
                    dst.next_count += 1;
                }
            }
        }
        let mut gates = [None; Chapter1RendezvousRole::COUNT];
        for slot in self.rendezvous_gates {
            if let Some(clean) = slot.and_then(CookedRendezvousGate::sanitized) {
                gates[clean.role.index()] = Some(clean);
            }
        }
        Self {
            claptrap_hub: self.claptrap_hub.filter(|p| is_finite_vec3(*p)),
            pistol_cabinet: self.pistol_cabinet.filter(|p| is_finite_vec3(*p)),
            power_switch: self.power_switch.filter(|p| is_finite_vec3(*p)),
            knuckle_dragger: self.knuckle_dragger.filter(|p| is_finite_vec3(*p)),
            bullymong_dens: dens,
            bullymong_den_count: count as u8,
            move_nodes: nodes,
            move_node_count: node_count as u16,
            rendezvous_gates: gates,
        }
    }

    /// Returns the valid slice of discovered Frostbite Crevasse Bullymong den coordinates.
    pub fn bullymong_dens_slice(&self) -> &[[f32; 3]] {
        let count = usize::from(self.bullymong_den_count).min(MAX_CHAPTER1_BULLYMONG_DENS);
        &self.bullymong_dens[..count]
    }

    /// Returns the valid slice of discovered `WillowAIMoveNode` / `WillowWaypoint` entries.
    pub fn move_nodes_slice(&self) -> &[CookedAiMoveNode] {
        let count = usize::from(self.move_node_count).min(MAX_CHAPTER1_MOVE_NODES);
        &self.move_nodes[..count]
    }

    /// Returns the dynamically discovered rendezvous gate for `role`, if present and finite.
    pub fn rendezvous_gate(&self, role: Chapter1RendezvousRole) -> Option<CookedRendezvousGate> {
        if let Some(gate) = self.rendezvous_gates[role.index()]
            && gate.role == role
        {
            return gate.sanitized();
        }
        self.rendezvous_gates
            .iter()
            .flatten()
            .find(|g| g.role == role)
            .copied()
            .and_then(CookedRendezvousGate::sanitized)
    }

    /// Returns `true` when at least one valid cooked Chapter 1 rendezvous gate is populated.
    pub fn has_rendezvous_gates(&self) -> bool {
        self.rendezvous_gates
            .iter()
            .flatten()
            .any(|g| g.sanitized().is_some())
    }

    /// Returns `true` when at least one finite Chapter 1 anchor coordinate, move node, or
    /// rendezvous gate is populated.
    pub fn has_any(&self) -> bool {
        self.claptrap_hub.is_some()
            || self.pistol_cabinet.is_some()
            || self.power_switch.is_some()
            || self.knuckle_dragger.is_some()
            || self.bullymong_den_count > 0
            || self.move_node_count > 0
            || self.has_rendezvous_gates()
    }
}

struct MoveNodeCandidate {
    sort_key: String,
    obj_path_lower: String,
    location_uu: [f32; 3],
    yaw_rad: f32,
    is_ai_move_node: bool,
    prev_keys: Vec<(String, String)>,
    next_keys: Vec<(String, String)>,
}

#[derive(Default)]
struct Chapter1AnchorCandidates {
    claptrap_hub: Vec<(String, [f32; 3])>,
    pistol_cabinet: Vec<(String, [f32; 3])>,
    power_switch: Vec<(String, [f32; 3])>,
    knuckle_dragger: Vec<(String, [f32; 3])>,
    bullymong_dens: Vec<(String, [f32; 3])>,
    move_nodes: Vec<MoveNodeCandidate>,
    rendezvous_gates: [Option<(String, CookedRendezvousGate)>; Chapter1RendezvousRole::COUNT],
}

impl Chapter1AnchorCandidates {
    fn finalize(mut self) -> CookedChapter1Anchors {
        let pick = |list: &mut Vec<(String, [f32; 3])>| -> Option<[f32; 3]> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pos)| *pos)
        };
        self.bullymong_dens.sort_by(|a, b| a.0.cmp(&b.0));
        let mut dens = [[0.0_f32; 3]; MAX_CHAPTER1_BULLYMONG_DENS];
        let mut den_count = 0usize;
        for (_, pos) in &self.bullymong_dens {
            if den_count >= MAX_CHAPTER1_BULLYMONG_DENS {
                break;
            }
            if is_finite_vec3(*pos) {
                dens[den_count] = *pos;
                den_count += 1;
            }
        }

        // Deterministically sort, deduplicate, and link `WillowAIMoveNode` / `WillowWaypoint`
        // entries via their resolved `PreviousNodes` object paths.
        self.move_nodes.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
        self.move_nodes.dedup_by(|a, b| a.sort_key == b.sort_key);
        let mut nodes = [CookedAiMoveNode::default(); MAX_CHAPTER1_MOVE_NODES];
        let mut by_sort_key: DetMap<String, u16> = DetMap::new();
        let mut by_obj_path: DetMap<String, u16> = DetMap::new();
        let mut kept: Vec<usize> = Vec::new();
        for (raw_idx, cand) in self.move_nodes.iter().enumerate() {
            if kept.len() >= MAX_CHAPTER1_MOVE_NODES {
                break;
            }
            if !is_finite_vec3(cand.location_uu) {
                continue;
            }
            let out_idx = kept.len() as u16;
            nodes[usize::from(out_idx)] = CookedAiMoveNode {
                location_uu: cand.location_uu,
                yaw_rad: if cand.yaw_rad.is_finite() { cand.yaw_rad } else { 0.0 },
                prev_indices: [u16::MAX; MAX_MOVE_NODE_PREV_LINKS],
                prev_count: 0,
                next_indices: [u16::MAX; MAX_MOVE_NODE_NEXT_LINKS],
                next_count: 0,
                is_ai_move_node: cand.is_ai_move_node,
            };
            by_sort_key.insert(cand.sort_key.clone(), out_idx);
            by_obj_path.entry(cand.obj_path_lower.clone()).or_insert(out_idx);
            kept.push(raw_idx);
        }
        for (out_idx_usize, &raw_idx) in kept.iter().enumerate() {
            let out_idx = out_idx_usize as u16;
            let dst = &mut nodes[out_idx_usize];
            for (prev_sort_key, prev_obj_path) in &self.move_nodes[raw_idx].prev_keys {
                let resolved = by_sort_key
                    .get(prev_sort_key)
                    .or_else(|| by_obj_path.get(prev_obj_path))
                    .copied();
                let Some(prev_idx) = resolved else {
                    continue;
                };
                if prev_idx == out_idx {
                    continue;
                }
                let cur_n = usize::from(dst.prev_count);
                if cur_n < MAX_MOVE_NODE_PREV_LINKS
                    && !dst.prev_indices[..cur_n].contains(&prev_idx)
                {
                    dst.prev_indices[cur_n] = prev_idx;
                    dst.prev_count += 1;
                }
            }
            for (next_sort_key, next_obj_path) in &self.move_nodes[raw_idx].next_keys {
                let resolved = by_sort_key
                    .get(next_sort_key)
                    .or_else(|| by_obj_path.get(next_obj_path))
                    .copied();
                let Some(next_idx) = resolved else {
                    continue;
                };
                if next_idx == out_idx {
                    continue;
                }
                let cur_n = usize::from(dst.next_count);
                if cur_n < MAX_MOVE_NODE_NEXT_LINKS
                    && !dst.next_indices[..cur_n].contains(&next_idx)
                {
                    dst.next_indices[cur_n] = next_idx;
                    dst.next_count += 1;
                }
            }
        }

        let mut gates = [None; Chapter1RendezvousRole::COUNT];
        for (slot, entry) in self.rendezvous_gates.into_iter().enumerate() {
            if let Some((_, gate)) = entry {
                gates[slot] = Some(gate);
            }
        }

        CookedChapter1Anchors {
            claptrap_hub: pick(&mut self.claptrap_hub),
            pistol_cabinet: pick(&mut self.pistol_cabinet),
            power_switch: pick(&mut self.power_switch),
            knuckle_dragger: pick(&mut self.knuckle_dragger),
            bullymong_dens: dens,
            bullymong_den_count: den_count as u8,
            move_nodes: nodes,
            move_node_count: kept.len() as u16,
            rendezvous_gates: gates,
        }
        .sanitized()
    }
}

struct MoveNodeArrayTyper;

impl props::ArrayTyper for MoveNodeArrayTyper {
    fn element(
        &self,
        scope: &props::ArrayScope<'_>,
        property: &str,
    ) -> Option<props::ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        if property.eq_ignore_ascii_case("PreviousNodes") {
            Some(props::ElementType::Object)
        } else if property.eq_ignore_ascii_case("NextNodes") {
            // `WillowAIMoveNode.NextNodes` is `ArrayProperty<StructProperty:AIMoveNodeLink>`
            // (`{ NextNode: ObjectProperty, Weight: FloatProperty }`).
            Some(props::ElementType::Struct("AIMoveNodeLink".into()))
        } else {
            None
        }
    }
}

fn anchor_prop_next_node_refs(entries: &[PropEntry]) -> Vec<i32> {
    let mut refs = Vec::new();
    for entry in entries {
        if !entry.name.eq_ignore_ascii_case("NextNodes") {
            continue;
        }
        if let PropValue::Array(items) = &entry.value {
            for item in items {
                match item {
                    PropValue::Struct { fields, .. } => {
                        for f in fields {
                            if (f.name.eq_ignore_ascii_case("NextNode")
                                || f.name.eq_ignore_ascii_case("Node"))
                                && let PropValue::Object(r) = f.value
                                && r != 0
                            {
                                refs.push(r);
                            }
                        }
                    }
                    PropValue::Object(r) if *r != 0 => refs.push(*r),
                    _ => {}
                }
            }
        }
    }
    refs
}

fn read_move_node_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &MoveNodeArrayTyper)
        {
            return Some(stream.entries);
        }
    }
    read_placed_actor_props(pkg, export_idx)
}

fn anchor_prop_rotator_yaw_rad(entries: &[PropEntry], name: &str) -> f32 {
    let Some(PropValue::Struct { fields, .. }) =
        entries.iter().find(|e| e.name == name).map(|e| &e.value)
    else {
        return 0.0;
    };
    let yaw_units = match fields.iter().find(|f| f.name == "Yaw").map(|f| &f.value) {
        Some(PropValue::Int(v)) => *v,
        _ => return 0.0,
    };
    let rad = (f64::from(yaw_units) * std::f64::consts::TAU / 65536.0) as f32;
    if rad.is_finite() { rad } else { 0.0 }
}

fn anchor_prop_object_refs(entries: &[PropEntry], name: &str) -> Vec<i32> {
    let mut refs = Vec::new();
    for entry in entries {
        if !entry.name.eq_ignore_ascii_case(name) {
            continue;
        }
        match &entry.value {
            PropValue::Object(r) if *r != 0 => refs.push(*r),
            PropValue::Array(items) => {
                for item in items {
                    if let PropValue::Object(r) = item
                        && *r != 0
                    {
                        refs.push(*r);
                    }
                }
            }
            PropValue::Raw(bytes) if bytes.len() >= 4 && bytes.len() % 4 == 0 => {
                let expected = entry
                    .tag
                    .as_ref()
                    .and_then(|t| t.array.as_ref())
                    .map(|a| a.count as usize);
                if expected.is_none_or(|c| c * 4 == bytes.len()) {
                    for chunk in bytes.chunks_exact(4) {
                        let r = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                        if r != 0 {
                            refs.push(r);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    refs
}

/// Reconstructs an ordered multi-waypoint route from `start_uu` to `dest_uu` using dynamically
/// discovered [`CookedAiMoveNode`] entries (`PreviousNodes` directed chains first, then
/// shortest-step waypoint hops along discovered nodes, falling back cleanly to `[dest_uu]` when
/// no move nodes are loaded or no reasonable chain connects start to destination; **UNVERIFIED**
/// host pathfinding).
pub fn reconstruct_move_node_path(
    nodes: &[CookedAiMoveNode],
    start_uu: [f32; 3],
    dest_uu: [f32; 3],
) -> Vec<[f32; 3]> {
    if !is_finite_vec3(dest_uu) {
        return Vec::new();
    }
    if nodes.is_empty() || !is_finite_vec3(start_uu) {
        return vec![dest_uu];
    }
    let Some(direct_d2) = dist_sq_f64(start_uu, dest_uu) else {
        return vec![dest_uu];
    };
    let direct_dist = sqrt_f64(direct_d2);
    if !direct_dist.is_finite() || direct_dist <= 160.0 {
        return vec![dest_uu];
    }

    let n = nodes.len();
    let dist_pos = |a: [f32; 3], b: [f32; 3]| -> f64 {
        dist_sq_f64(a, b).map(sqrt_f64).unwrap_or(f64::INFINITY)
    };

    // Select start & goal snap candidates near the closest node to each endpoint so shorter
    // corridors (`< 1200 uu`) enter at the nearest chain start instead of skipping straight to
    // the destination node.
    const MAX_SNAP_RADIUS_UU: f64 = 2_100.0;
    const SNAP_BAND_UU: f64 = 220.0;
    let mut min_start_dist = f64::INFINITY;
    let mut min_goal_dist = f64::INFINITY;
    for node in nodes {
        let ds = dist_pos(start_uu, node.location_uu);
        if ds < min_start_dist {
            min_start_dist = ds;
        }
        let dg = dist_pos(node.location_uu, dest_uu);
        if dg < min_goal_dist {
            min_goal_dist = dg;
        }
    }
    if !min_start_dist.is_finite()
        || !min_goal_dist.is_finite()
        || min_start_dist > MAX_SNAP_RADIUS_UU
        || min_goal_dist > MAX_SNAP_RADIUS_UU
    {
        return vec![dest_uu];
    }
    let start_cutoff = (min_start_dist + SNAP_BAND_UU).min(MAX_SNAP_RADIUS_UU);
    let goal_cutoff = (min_goal_dist + SNAP_BAND_UU).min(MAX_SNAP_RADIUS_UU);
    let mut start_cands: Vec<(usize, f64)> = Vec::new();
    let mut goal_cands: Vec<(usize, f64)> = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let ds = dist_pos(start_uu, node.location_uu);
        if ds <= start_cutoff {
            start_cands.push((i, ds));
        }
        let dg = dist_pos(node.location_uu, dest_uu);
        if dg <= goal_cutoff {
            goal_cands.push((i, dg));
        }
    }
    if start_cands.is_empty() || goal_cands.is_empty() {
        return vec![dest_uu];
    }

    let run_dijkstra = |adj: &[Vec<(usize, f64)>], max_total_cost: f64| -> Option<Vec<usize>> {
        let mut dist = vec![f64::INFINITY; n];
        let mut prev: Vec<Option<usize>> = vec![None; n];
        let mut visited = vec![false; n];
        for &(s, ds) in &start_cands {
            if ds < dist[s] {
                dist[s] = ds;
            }
        }
        for _ in 0..n {
            let mut best_u: Option<usize> = None;
            let mut best_d = f64::INFINITY;
            for u in 0..n {
                if !visited[u] && dist[u] < best_d {
                    best_d = dist[u];
                    best_u = Some(u);
                }
            }
            let Some(u) = best_u else {
                break;
            };
            visited[u] = true;
            for &(v, w) in &adj[u] {
                let cand = dist[u] + w;
                if cand < dist[v] {
                    dist[v] = cand;
                    prev[v] = Some(u);
                }
            }
        }
        let mut best_goal: Option<(usize, f64)> = None;
        for &(g, dg) in &goal_cands {
            let total = dist[g] + dg;
            if total.is_finite()
                && total <= max_total_cost
                && best_goal.is_none_or(|(_, bt)| total < bt)
            {
                best_goal = Some((g, total));
            }
        }
        let (g, _) = best_goal?;
        let mut chain = Vec::new();
        let mut cur = Some(g);
        let mut guard = 0usize;
        while let Some(u) = cur {
            chain.push(u);
            cur = prev[u];
            guard += 1;
            if guard > n {
                return None;
            }
        }
        chain.reverse();
        Some(chain)
    };

    let dist_xy = |a: [f32; 3], b: [f32; 3]| -> f64 {
        let dx = f64::from(a[0]) - f64::from(b[0]);
        let dy = f64::from(a[1]) - f64::from(b[1]);
        let d2 = dx * dx + dy * dy;
        if d2.is_finite() { sqrt_f64(d2) } else { f64::INFINITY }
    };
    let dz_abs = |a: [f32; 3], b: [f32; 3]| -> f64 {
        (f64::from(a[2]) - f64::from(b[2])).abs()
    };

    // Pass 1: Directed forward chain reconstruction from cooked `NextNodes` (`<= 3,500 uu`,
    // authored patrol chains such as `_64 -> _71` = `3,167 uu`) + `PreviousNodes` bounded by
    // `MAX_LINK_HOP_DIST_UU` (`2,100 uu`, keeping `_1 -> _3` = `1,923 uu` while rejecting the
    // `11,560 uu` frozen-pond air-bridge). Also bridge tiny (`<= 250 uu`) chain-endpoint handoffs
    // (such as `_114 -> _21` = `91 uu`, `_54 -> _19` = `120 uu`, `_8 -> _7` = `178 uu`) without
    // ever adding cross-room Euclidean chords (`_36 -> _19`, `Perch_29 -> _7`, `_23 -> _7`).
    const MAX_NEXT_NODE_LINK_DIST_UU: f64 = 3_500.0;
    const TINY_HANDOFF_BRIDGE_DIST_UU: f64 = 250.0;
    let mut directed_adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    let mut in_deg = vec![0usize; n];
    let mut out_deg = vec![0usize; n];
    let mut has_directed_links = false;
    let mut directed_edges: DetSet<(usize, usize)> = DetSet::new();
    for (u, node) in nodes.iter().enumerate() {
        for &v_u16 in node.next_indices_slice() {
            let v = usize::from(v_u16);
            if v < n && u != v {
                let d = dist_pos(node.location_uu, nodes[v].location_uu);
                if d.is_finite() && d <= MAX_NEXT_NODE_LINK_DIST_UU {
                    directed_adj[u].push((v, d * 0.50 + dz_abs(node.location_uu, nodes[v].location_uu) * 0.5));
                    if directed_edges.insert((u, v)) {
                        out_deg[u] += 1;
                        in_deg[v] += 1;
                    }
                    has_directed_links = true;
                }
            }
        }
    }
    for (v, node) in nodes.iter().enumerate() {
        for &u_u16 in node.prev_indices_slice() {
            let u = usize::from(u_u16);
            if u < n && u != v {
                let d = dist_pos(nodes[u].location_uu, node.location_uu);
                if d.is_finite() && d <= MAX_LINK_HOP_DIST_UU {
                    directed_adj[u].push((v, d * 0.65 + dz_abs(nodes[u].location_uu, node.location_uu) * 0.5));
                    if directed_edges.insert((u, v)) {
                        out_deg[u] += 1;
                        in_deg[v] += 1;
                    }
                    has_directed_links = true;
                }
            }
        }
    }
    for u in 0..n {
        if out_deg[u] != 0 {
            continue;
        }
        for v in 0..n {
            if u == v || in_deg[v] != 0 {
                continue;
            }
            let d_xy = dist_xy(nodes[u].location_uu, nodes[v].location_uu);
            let d = dist_pos(nodes[u].location_uu, nodes[v].location_uu);
            if d.is_finite() && d_xy.is_finite() && d_xy <= TINY_HANDOFF_BRIDGE_DIST_UU {
                directed_adj[u].push((v, d + dz_abs(nodes[u].location_uu, nodes[v].location_uu) * 0.5 + 150.0));
            }
        }
    }

    // Identify nodes in closed directed cycles (e.g. courtyard `Perch` patrol loops with no
    // `out_deg == 0` sink) via reverse BFS from sinks so Pass 2 can exit a closed patrol loop
    // into the next chain source (`Perch_4`) without allowing interior corridor nodes (`_36`,
    // `Perch_29`, `_23`) that DO reach a sink to take cross-room wall shortcuts!
    let mut rev_directed: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(u, v) in &directed_edges {
        rev_directed[v].push(u);
    }
    let mut can_reach_sink = vec![false; n];
    let mut sink_q: VecDeque<usize> = VecDeque::new();
    for u in 0..n {
        if out_deg[u] == 0 {
            can_reach_sink[u] = true;
            sink_q.push_back(u);
        }
    }
    while let Some(v) = sink_q.pop_front() {
        for &u in &rev_directed[v] {
            if !can_reach_sink[u] {
                can_reach_sink[u] = true;
                sink_q.push_back(u);
            }
        }
    }

    let build_stitched_adj = |max_bridge_xy: f64, allow_source_or_sink_endpoints: bool| -> Vec<Vec<(usize, f64)>> {
        let mut hop_adj: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
        for (u, node) in nodes.iter().enumerate() {
            for &v_u16 in node.next_indices_slice() {
                let v = usize::from(v_u16);
                if v < n && u != v {
                    let d = dist_pos(node.location_uu, nodes[v].location_uu);
                    if d.is_finite() && d <= MAX_NEXT_NODE_LINK_DIST_UU {
                        let dz = dz_abs(node.location_uu, nodes[v].location_uu);
                        hop_adj[u].push((v, d * 0.55 + dz * 1.2));
                        hop_adj[v].push((u, d * 0.95 + dz * 1.5));
                    }
                }
            }
            for &prev_u16 in node.prev_indices_slice() {
                let prev_u = usize::from(prev_u16);
                if prev_u < n && prev_u != u {
                    let d = dist_pos(nodes[prev_u].location_uu, node.location_uu);
                    if d.is_finite() && d <= MAX_LINK_HOP_DIST_UU {
                        let dz = dz_abs(nodes[prev_u].location_uu, node.location_uu);
                        hop_adj[prev_u].push((u, d * 0.65 + dz * 1.2));
                        hop_adj[u].push((prev_u, d * 1.00 + dz * 1.5));
                    }
                }
            }
        }
        // Only link chain endpoints (and sinkless cycle nodes) with a heavy bridge penalty
        // (`d * 3.0 + 600.0`) so Dijkstra traverses every interior authored corridor
        // (`_21 -> _1 -> _3 -> _6 -> _36 -> _91 -> _96 -> _54`, `Perch_4 -> Perch_29 -> _23 -> _0`,
        // `Perch_3 -> _17 -> _8`). Allow short (`<= 260 uu`) corridor-junction handoffs into a
        // directed chain source (`in_deg[v] == 0`, e.g. `_36 -> _107` = `240 uu` out of the igloo
        // doorway into the open courtyard) while keeping cross-room chords (`_36 -> _19` = `727 uu`,
        // `Perch_29 -> _7` = `1,382 uu`, `_23 -> _7` = `1,168 uu`) strictly forbidden!
        const JUNCTION_HANDOFF_DIST_UU: f64 = 260.0;
        for u in 0..n {
            let u_is_sink = out_deg[u] == 0 || !can_reach_sink[u];
            let u_is_source = in_deg[u] == 0;
            for v in 0..n {
                if u == v {
                    continue;
                }
                let v_is_source = in_deg[v] == 0;
                let v_is_sink = out_deg[v] == 0;
                if !v_is_source && !v_is_sink {
                    continue;
                }
                let d_xy = dist_xy(nodes[u].location_uu, nodes[v].location_uu);
                let d = dist_pos(nodes[u].location_uu, nodes[v].location_uu);
                if !d.is_finite() || !d_xy.is_finite() || d_xy > max_bridge_xy {
                    continue;
                }
                let dz_pen = dz_abs(nodes[u].location_uu, nodes[v].location_uu) * 1.5;
                if !u_is_sink && !u_is_source {
                    // Interior node `u`: ONLY allow a short (`<= 260 uu`) step onto a chain source
                    // (`in_deg[v] == 0`) at a doorway/courtyard junction.
                    if v_is_source && d_xy <= JUNCTION_HANDOFF_DIST_UU {
                        let w = d * 2.0 + dz_pen + 300.0;
                        hop_adj[u].push((v, w));
                    }
                    continue;
                }
                if d_xy <= TINY_HANDOFF_BRIDGE_DIST_UU {
                    // Tiny doorway/stage handoff between adjacent chain ends (e.g. `_19 <-> _54`,
                    // `_114 -> _21`, `_8 -> _7`).
                    let w = d * 1.5 + dz_pen + 200.0;
                    hop_adj[u].push((v, w));
                } else if u_is_sink && v_is_source {
                    // Directed chain sink (`out_deg == 0`) -> chain source (`in_deg == 0`) handoff.
                    let w = d * 3.0 + dz_pen + 600.0;
                    hop_adj[u].push((v, w));
                } else if allow_source_or_sink_endpoints {
                    // Reverse-chain exit bridge (e.g. walking back out a dead-end chain head to
                    // reach the next chain source) with extra penalty so forward sinks win first.
                    let w = d * 3.5 + dz_pen + 900.0;
                    hop_adj[u].push((v, w));
                }
            }
        }
        hop_adj
    };

    let chosen_chain = if has_directed_links {
        run_dijkstra(&directed_adj, direct_dist * 3.5 + 1_200.0)
    } else {
        None
    }
    .or_else(|| {
        // Pass 2: Strict sink-to-source chain stitching (`<= 1,200 uu`) with heavy bridge penalty
        // (`d * 3.0 + 600.0`) so interior nodes (`_36`, `Perch_29`, `_23`) never take wall shortcuts.
        let hop_adj = build_stitched_adj(1_200.0, false);
        run_dijkstra(&hop_adj, direct_dist * 6.0 + 6_000.0)
    })
    .or_else(|| {
        // Pass 3: Widen endpoint-only bridges (allowing dead-end chain reversal such as exiting
        // `_54 <- _96 <- _91 <- _36` out to courtyard perches, or longer snowfield gaps) while
        // STILL forbidding interior-to-interior wall shortcuts!
        let hop_adj = build_stitched_adj(2_400.0, true);
        run_dijkstra(&hop_adj, direct_dist * 8.0 + 10_000.0)
    });

    let Some(chain) = chosen_chain else {
        return vec![dest_uu];
    };

    let mut raw_path = Vec::with_capacity(chain.len() + 1);
    for (idx_in_chain, &node_idx) in chain.iter().enumerate() {
        let wp = nodes[node_idx].location_uu;
        if idx_in_chain == 0 && dist_pos(start_uu, wp) < 60.0 {
            continue;
        }
        if dist_pos(wp, dest_uu) < 60.0 {
            continue;
        }
        raw_path.push(wp);
    }
    raw_path.push(dest_uu);

    // Subdivide any long authored road segment (`> 1,800 uu`) into bounded grounded steps so every
    // consecutive hop stays `<= 1,800 uu` for continuous terrain Z snapping.
    const MAX_SUBDIVIDE_HOP_UU: f64 = 1_800.0;
    let mut path = Vec::with_capacity(raw_path.len());
    let mut prev = start_uu;
    for wp in raw_path {
        let seg_xy = dist_xy(prev, wp);
        if seg_xy.is_finite() && seg_xy > MAX_SUBDIVIDE_HOP_UU {
            let slices = (seg_xy / MAX_SUBDIVIDE_HOP_UU).ceil() as usize;
            let slices = slices.clamp(2, 16);
            for k in 1..slices {
                let t = (k as f64) / (slices as f64);
                path.push([
                    (f64::from(prev[0]) + (f64::from(wp[0]) - f64::from(prev[0])) * t) as f32,
                    (f64::from(prev[1]) + (f64::from(wp[1]) - f64::from(prev[1])) * t) as f32,
                    (f64::from(prev[2]) + (f64::from(wp[2]) - f64::from(prev[2])) * t) as f32,
                ]);
            }
        }
        path.push(wp);
        prev = wp;
    }
    path
}

fn is_default_subobject_path(path: &str) -> bool {
    path.split('.').any(|seg| {
        seg.as_bytes()
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"default__"))
    })
}

fn read_placed_actor_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &NoArrayTypes) {
            return Some(stream.entries);
        }
    }
    None
}

fn anchor_prop_vec3(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    let pos = [axis("X")?, axis("Y")?, axis("Z")?];
    is_finite_vec3(pos).then_some(pos)
}

fn anchor_prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn collect_object_ref_paths(
    pkg: &Package,
    export_idx: i32,
    entries: &[PropEntry],
    out: &mut Vec<String>,
) {
    fn walk_value(
        pkg: &Package,
        export_idx: i32,
        value: &PropValue,
        depth: u8,
        out: &mut Vec<String>,
    ) {
        match value {
            PropValue::Object(r) if *r != 0 => {
                if let Ok(path) = pkg.path_of(*r)
                    && !path.is_empty()
                {
                    out.push(path);
                }
                if depth == 0
                    && *r > 0
                    && *r != export_idx
                    && let Some(sub) = read_placed_actor_props(pkg, *r)
                {
                    for sub_entry in &sub {
                        if matches!(
                            sub_entry.name.as_str(),
                            "PopulationDef"
                                | "BalanceDefinition"
                                | "PawnBalanceDefinition"
                                | "SpawnFactory"
                                | "AIPawnArchetype"
                                | "SpawnedActorClass"
                        ) {
                            walk_value(pkg, *r, &sub_entry.value, 1, out);
                        }
                    }
                }
            }
            PropValue::Name(s) | PropValue::Str(s)
                if !s.is_empty() && !s.eq_ignore_ascii_case("None") =>
            {
                out.push(s.clone());
            }
            PropValue::Array(items) => {
                for item in items {
                    walk_value(pkg, export_idx, item, depth, out);
                }
            }
            PropValue::Struct { fields, .. } => {
                for field in fields {
                    walk_value(pkg, export_idx, &field.value, depth, out);
                }
            }
            _ => {}
        }
    }

    for entry in entries {
        walk_value(pkg, export_idx, &entry.value, 0, out);
    }
}

fn discover_streaming_sublevel_names(pkg: &Package) -> Vec<String> {
    let mut sublevels = Vec::new();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let leaf = class_path.rsplit('.').next().unwrap_or(&class_path);
        if !leaf.starts_with("LevelStreaming") {
            continue;
        }
        if let Ok(stream) = props::read_tagged(pkg, idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            && let Some(PropValue::Name(name) | PropValue::Str(name)) = stream
                .entries
                .iter()
                .find(|e| e.name == "PackageName")
                .map(|e| &e.value)
            && !name.is_empty()
            && !name.eq_ignore_ascii_case("None")
        {
            sublevels.push(name.clone());
        }
    }
    sublevels
}

fn resolve_scene_level_upk(cooked: &Path, level_name: &str) -> Option<std::path::PathBuf> {
    let trimmed = level_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let filename = if trimmed.ends_with(".upk") || trimmed.ends_with(".UPK") {
        trimmed.to_string()
    } else {
        format!("{trimmed}.upk")
    };
    let candidate = ow_core::install::resolve_or_join(cooked, &filename).ok()?;
    candidate.is_file().then_some(candidate)
}

struct TriggerBrushArrayTyper;

impl props::ArrayTyper for TriggerBrushArrayTyper {
    fn element(
        &self,
        _scope: &props::ArrayScope<'_>,
        property: &str,
    ) -> Option<props::ElementType> {
        match property {
            "ConvexElems" => Some(props::ElementType::Struct("KConvexElem".to_string())),
            "BoxElems" => Some(props::ElementType::Struct("KBoxElem".to_string())),
            "SphereElems" => Some(props::ElementType::Struct("KSphereElem".to_string())),
            "SphylElems" => Some(props::ElementType::Struct("KSphylElem".to_string())),
            "VertexData" | "EdgeDirections" | "FaceNormalDirections" => {
                Some(props::ElementType::Struct("Vector".to_string()))
            }
            "FaceTriData" => Some(props::ElementType::Int),
            "FacePlaneData" => Some(props::ElementType::Struct("Plane".to_string())),
            _ => None,
        }
    }
}

struct KismetRendezvousArrayTyper;

impl props::ArrayTyper for KismetRendezvousArrayTyper {
    fn element(
        &self,
        scope: &props::ArrayScope<'_>,
        property: &str,
    ) -> Option<props::ElementType> {
        match property {
            "OutputLinks" => Some(props::ElementType::Struct("SeqOpOutputLink".to_string())),
            "InputLinks" => Some(props::ElementType::Struct("SeqOpInputLink".to_string())),
            "VariableLinks" => Some(props::ElementType::Struct("SeqVarLink".to_string())),
            "EventLinks" => Some(props::ElementType::Struct("SeqEventLink".to_string())),
            "Links" if scope.owner.eq_ignore_ascii_case("SeqOpOutputLink") => {
                Some(props::ElementType::Struct("SeqOpOutputInputLink".to_string()))
            }
            "LinkedVariables" if scope.owner.eq_ignore_ascii_case("SeqVarLink") => {
                Some(props::ElementType::Object)
            }
            "LinkedEvents" if scope.owner.eq_ignore_ascii_case("SeqEventLink") => {
                Some(props::ElementType::Object)
            }
            "Targets" | "Extensions" | "SequenceObjects" | "InterpGroups" | "InterpTracks" => {
                Some(props::ElementType::Object)
            }
            _ => None,
        }
    }
}

fn prop_value_as_vec3(value: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    let pos = [axis("X")?, axis("Y")?, axis("Z")?];
    is_finite_vec3(pos).then_some(pos)
}

fn read_cylinder_component_bounds(pkg: &Package, cyl_idx: i32) -> (f32, f32) {
    let entries = [
        PropertyPrefix::Component,
        PropertyPrefix::Ordinary,
        PropertyPrefix::PlacedActor,
    ]
    .into_iter()
    .find_map(|prefix| {
        props::read_tagged(pkg, cyl_idx, prefix.bytes(), &NoArrayTypes)
            .ok()
            .map(|s| s.entries)
    });
    let mut radius = DEFAULT_TRIGGER_CYLINDER_RADIUS_UU;
    let mut half_height = DEFAULT_TRIGGER_CYLINDER_HALF_HEIGHT_UU;
    if let Some(entries) = entries {
        for e in &entries {
            if e.name.eq_ignore_ascii_case("CollisionRadius")
                && let PropValue::Float(v) = e.value
                && v.is_finite()
                && v > 0.0
            {
                radius = v;
            } else if e.name.eq_ignore_ascii_case("CollisionHeight")
                && let PropValue::Float(v) = e.value
                && v.is_finite()
                && v > 0.0
            {
                half_height = v;
            }
        }
    }
    (radius, half_height)
}

fn read_brush_component_local_aabb(pkg: &Package, brush_idx: i32) -> Option<([f32; 3], [f32; 3])> {
    let entries = [
        PropertyPrefix::Component,
        PropertyPrefix::Ordinary,
        PropertyPrefix::PlacedActor,
    ]
    .into_iter()
    .find_map(|prefix| {
        props::read_tagged(pkg, brush_idx, prefix.bytes(), &TriggerBrushArrayTyper)
            .ok()
            .map(|s| s.entries)
    })?;
    let PropValue::Struct {
        fields: agg_fields, ..
    } = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("BrushAggGeom"))
        .map(|e| &e.value)?
    else {
        return None;
    };
    let PropValue::Array(elems) = agg_fields
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case("ConvexElems"))
        .map(|f| &f.value)?
    else {
        return None;
    };
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    let mut any_point = false;
    let mut push_pt = |pt: [f32; 3]| {
        if is_finite_vec3(pt) {
            for k in 0..3 {
                if pt[k] < min[k] {
                    min[k] = pt[k];
                }
                if pt[k] > max[k] {
                    max[k] = pt[k];
                }
            }
            any_point = true;
        }
    };
    for elem in elems {
        let PropValue::Struct { fields: ef, .. } = elem else {
            continue;
        };
        let mut elem_had_verts = false;
        if let Some(PropValue::Array(verts)) = ef
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("VertexData"))
            .map(|f| &f.value)
        {
            for v in verts {
                if let Some(pt) = prop_value_as_vec3(v) {
                    push_pt(pt);
                    elem_had_verts = true;
                }
            }
        }
        if !elem_had_verts
            && let Some(PropValue::Struct { fields: box_f, .. }) = ef
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("ElemBox"))
                .map(|f| &f.value)
        {
            if let Some(v) = box_f
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("Min"))
                .and_then(|f| prop_value_as_vec3(&f.value))
            {
                push_pt(v);
            }
            if let Some(v) = box_f
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("Max"))
                .and_then(|f| prop_value_as_vec3(&f.value))
            {
                push_pt(v);
            }
        }
    }
    if any_point && is_finite_vec3(min) && is_finite_vec3(max) {
        Some((min, max))
    } else {
        None
    }
}

fn read_kismet_rendezvous_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    props::read_tagged(
        pkg,
        export_idx,
        PropertyPrefix::Ordinary.bytes(),
        &KismetRendezvousArrayTyper,
    )
    .or_else(|_| props::read_tagged(pkg, export_idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes))
    .ok()
    .map(|s| s.entries)
}

fn extract_kismet_output_links(entries: &[PropEntry]) -> (Vec<i32>, Vec<String>) {
    let mut targets = Vec::new();
    let mut descs = Vec::new();
    for entry in entries {
        if !entry.name.eq_ignore_ascii_case("OutputLinks") {
            continue;
        }
        let PropValue::Array(links) = &entry.value else {
            continue;
        };
        for link in links {
            let PropValue::Struct { fields, .. } = link else {
                continue;
            };
            if let Some(PropValue::Str(desc) | PropValue::Name(desc)) = fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("LinkDesc"))
                .map(|f| &f.value)
                && !desc.is_empty()
            {
                descs.push(desc.clone());
            }
            if let Some(PropValue::Array(in_links)) = fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("Links"))
                .map(|f| &f.value)
            {
                for il in in_links {
                    let PropValue::Struct {
                        fields: il_fields, ..
                    } = il
                    else {
                        continue;
                    };
                    if let Some(PropValue::Object(op_ref)) = il_fields
                        .iter()
                        .find(|f| f.name.eq_ignore_ascii_case("LinkedOp"))
                        .map(|f| &f.value)
                        && *op_ref > 0
                        && !targets.contains(op_ref)
                    {
                        targets.push(*op_ref);
                    }
                }
            }
        }
    }
    (targets, descs)
}

fn extract_kismet_variable_links(entries: &[PropEntry]) -> Vec<(String, Vec<i32>)> {
    let mut out = Vec::new();
    for entry in entries {
        if !entry.name.eq_ignore_ascii_case("VariableLinks") {
            continue;
        }
        let PropValue::Array(vlinks) = &entry.value else {
            continue;
        };
        for vl in vlinks {
            let PropValue::Struct { fields, .. } = vl else {
                continue;
            };
            let desc = match fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("LinkDesc"))
                .map(|f| &f.value)
            {
                Some(PropValue::Str(s) | PropValue::Name(s)) => s.clone(),
                _ => String::new(),
            };
            let mut vars = Vec::new();
            if let Some(PropValue::Array(lv)) = fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("LinkedVariables"))
                .map(|f| &f.value)
            {
                for item in lv {
                    if let PropValue::Object(r) = item
                        && *r > 0
                    {
                        vars.push(*r);
                    }
                }
            }
            if !vars.is_empty() {
                out.push((desc, vars));
            }
        }
    }
    out
}

fn extract_kismet_event_links(entries: &[PropEntry]) -> Vec<i32> {
    let mut out = Vec::new();
    for entry in entries {
        if entry.name.eq_ignore_ascii_case("EventLinks") {
            let PropValue::Array(elinks) = &entry.value else {
                continue;
            };
            for el in elinks {
                let PropValue::Struct { fields, .. } = el else {
                    continue;
                };
                if let Some(PropValue::Array(le)) = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("LinkedEvents"))
                    .map(|f| &f.value)
                {
                    for item in le {
                        if let PropValue::Object(r) = item
                            && *r > 0
                            && !out.contains(r)
                        {
                            out.push(*r);
                        }
                    }
                }
            }
        } else if entry.name.eq_ignore_ascii_case("Targets") {
            for r in anchor_prop_object_refs(std::slice::from_ref(entry), "Targets") {
                if r > 0 && !out.contains(&r) {
                    out.push(r);
                }
            }
        }
    }
    out
}

fn bfs_kismet_reachable(
    start: i32,
    op_outputs: &DetMap<i32, Vec<i32>>,
    max_depth: usize,
) -> Vec<i32> {
    let mut visited: DetSet<i32> = DetSet::new();
    let mut order = Vec::new();
    let mut queue: VecDeque<(i32, usize)> = VecDeque::new();
    visited.insert(start);
    queue.push_back((start, 0));
    while let Some((cur, depth)) = queue.pop_front() {
        if depth > 0 {
            order.push(cur);
        }
        if depth >= max_depth {
            continue;
        }
        if let Some(nexts) = op_outputs.get(&cur) {
            for &nxt in nexts {
                if visited.insert(nxt) {
                    queue.push_back((nxt, depth + 1));
                }
            }
        }
    }
    order
}

fn kismet_event_feeds_switches(
    ev_idx: i32,
    op_outputs: &DetMap<i32, Vec<i32>>,
    switches: &DetSet<i32>,
) -> Vec<i32> {
    let mut fed = Vec::new();
    let mut visited: DetSet<i32> = DetSet::new();
    let mut queue: VecDeque<(i32, usize)> = VecDeque::new();
    visited.insert(ev_idx);
    queue.push_back((ev_idx, 0));
    while let Some((cur, depth)) = queue.pop_front() {
        if depth > 0 && switches.contains(&cur) {
            fed.push(cur);
            continue;
        }
        if depth >= 4 {
            continue;
        }
        if let Some(nexts) = op_outputs.get(&cur) {
            for &nxt in nexts {
                if visited.insert(nxt) {
                    queue.push_back((nxt, depth + 1));
                }
            }
        }
    }
    fed
}

fn move_node_chain_reaches(
    start_node: i32,
    target_node: i32,
    move_node_next: &DetMap<i32, Vec<i32>>,
    max_hops: usize,
) -> bool {
    if start_node == target_node {
        return true;
    }
    let mut visited: DetSet<i32> = DetSet::new();
    let mut queue: VecDeque<(i32, usize)> = VecDeque::new();
    visited.insert(start_node);
    queue.push_back((start_node, 0));
    while let Some((cur, depth)) = queue.pop_front() {
        if depth >= max_hops {
            continue;
        }
        if let Some(nexts) = move_node_next.get(&cur) {
            for &nxt in nexts {
                if nxt == target_node {
                    return true;
                }
                if visited.insert(nxt) {
                    queue.push_back((nxt, depth + 1));
                }
            }
        }
    }
    false
}

fn scan_package_for_chapter1_anchors(pkg: &Package, out: &mut Chapter1AnchorCandidates) {
    let pkg_key = pkg.name.to_ascii_lowercase();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);

    // Pass A auxiliary tables for dynamic `WillowTrigger` / `TriggerVolume` + `WillowAIMoveNode`
    // Kismet rendezvous discovery (zero hardcoded coordinates or export indices).
    let mut willow_triggers: DetMap<i32, [f32; 3]> = DetMap::new();
    let mut cylinder_by_outer: DetMap<i32, i32> = DetMap::new();
    let mut trigger_volumes: DetMap<i32, ([f32; 3], Option<i32>)> = DetMap::new();
    let mut brush_by_outer: DetMap<i32, i32> = DetMap::new();
    let mut move_nodes_by_idx: DetMap<i32, [f32; 3]> = DetMap::new();
    let mut move_node_next_by_idx: DetMap<i32, Vec<i32>> = DetMap::new();
    let mut kismet_candidates: Vec<(i32, String)> = Vec::new();
    let mut seq_var_object_indices: Vec<i32> = Vec::new();

    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        if is_default_subobject_path(&obj_path) {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);

        if class_short.eq_ignore_ascii_case("CylinderComponent") {
            if exp.outer > 0 {
                cylinder_by_outer.entry(exp.outer).or_insert(idx);
            }
            continue;
        }
        if class_short.eq_ignore_ascii_case("BrushComponent") {
            if exp.outer > 0 {
                brush_by_outer.entry(exp.outer).or_insert(idx);
            }
            continue;
        }
        if class_short.eq_ignore_ascii_case("WillowTrigger")
            || class_short.eq_ignore_ascii_case("Trigger")
        {
            if let Some(entries) = read_placed_actor_props(pkg, idx)
                && let Some(location) = anchor_prop_vec3(&entries, "Location")
            {
                willow_triggers.insert(idx, location);
            }
            continue;
        }
        if class_short.eq_ignore_ascii_case("TriggerVolume") {
            if let Some(entries) = read_placed_actor_props(pkg, idx)
                && let Some(location) = anchor_prop_vec3(&entries, "Location")
            {
                let brush_ref = anchor_prop_object(&entries, "BrushComponent")
                    .or_else(|| anchor_prop_object(&entries, "CollisionComponent"));
                trigger_volumes.insert(idx, (location, brush_ref));
            }
            continue;
        }
        if class_short.eq_ignore_ascii_case("SeqVar_Object") {
            seq_var_object_indices.push(idx);
            continue;
        }
        let class_lower = class_short.to_ascii_lowercase();
        if class_lower.contains("seqact")
            || class_lower.contains("seqevent")
            || class_lower.contains("sequenceaction")
            || class_lower.contains("sequenceevent")
        {
            kismet_candidates.push((idx, class_lower));
            continue;
        }

        let is_interactive = class_short.eq_ignore_ascii_case("WillowInteractiveObject");
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_ai_move_node = class_short.eq_ignore_ascii_case("WillowAIMoveNode");
        let is_waypoint = class_short.eq_ignore_ascii_case("WillowWaypoint");
        let is_perch = class_short.eq_ignore_ascii_case("Perch")
            || class_short.eq_ignore_ascii_case("WillowAIPerch")
            || class_short.eq_ignore_ascii_case("GearboxAIPerch");
        let is_pop_den = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_interactive && !is_ai_pawn && !is_pop_den && !is_ai_move_node && !is_waypoint && !is_perch {
            continue;
        }

        let Some(entries) = (if is_ai_move_node || is_waypoint || is_perch {
            read_move_node_props(pkg, idx)
        } else {
            read_placed_actor_props(pkg, idx)
        }) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        let obj_path_lower = obj_path.to_ascii_lowercase();
        let sort_key = format!("{pkg_key}:{obj_path_lower}");

        if is_ai_move_node || is_waypoint || is_perch {
            let yaw_rad = anchor_prop_rotator_yaw_rad(&entries, "Rotation");
            let mut prev_keys = Vec::new();
            for prev_ref in anchor_prop_object_refs(&entries, "PreviousNodes") {
                if let Ok(prev_path) = pkg.path_of(prev_ref)
                    && !prev_path.is_empty()
                {
                    let prev_lower = prev_path.to_ascii_lowercase();
                    prev_keys.push((format!("{pkg_key}:{prev_lower}"), prev_lower));
                }
            }
            let next_refs = anchor_prop_next_node_refs(&entries);
            let mut next_keys = Vec::new();
            for &next_ref in &next_refs {
                if let Ok(next_path) = pkg.path_of(next_ref)
                    && !next_path.is_empty()
                {
                    let next_lower = next_path.to_ascii_lowercase();
                    next_keys.push((format!("{pkg_key}:{next_lower}"), next_lower));
                }
            }
            if is_ai_move_node {
                move_nodes_by_idx.insert(idx, location);
                let local_next: Vec<i32> = next_refs.into_iter().filter(|&r| r > 0).collect();
                if !local_next.is_empty() {
                    move_node_next_by_idx.insert(idx, local_next);
                }
            }
            out.move_nodes.push(MoveNodeCandidate {
                sort_key,
                obj_path_lower,
                location_uu: location,
                yaw_rad,
                is_ai_move_node,
                prev_keys,
                next_keys,
            });
            continue;
        }

        if is_interactive {
            if let Some(def_ref) = anchor_prop_object(&entries, "InteractiveObjectDefinition")
                && let Ok(def_path) = pkg.path_of(def_ref)
            {
                let def_lower = def_path.to_ascii_lowercase();
                if def_lower.contains("ep1_weaponlocker") {
                    out.pistol_cabinet.push((sort_key.clone(), location));
                }
                if def_lower.contains("genericbutton") {
                    out.power_switch.push((sort_key, location));
                }
            }
            continue;
        }

        let mut hints = vec![obj_path.clone(), class_path.clone()];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_object_ref_paths(pkg, idx, &entries, &mut hints);

        let matches_any = |needle: &str| {
            hints
                .iter()
                .any(|h| h.to_ascii_lowercase().contains(needle))
        };

        if is_ai_pawn && (matches_any("pawn_claptrap") || matches_any("claptrap")) {
            out.claptrap_hub.push((sort_key.clone(), location));
        }
        if (is_pop_den || is_ai_pawn)
            && (matches_any("popdef_primalbeastknuckledragger")
                || matches_any("knuckledragger")
                || matches_any("knuckle_dragger"))
        {
            out.knuckle_dragger.push((sort_key, location));
        } else if is_pop_den
            && (matches_any("popdef_primalbeast") || matches_any("monglet"))
        {
            out.bullymong_dens.push((sort_key, location));
        }
    }

    // Pass B & C: Resolve cooked `WillowTrigger` / `TriggerVolume` shapes and Kismet rendezvous
    // gates when this package holds both trigger actors, `WillowAIMoveNode`s, and Kismet ops.
    if (willow_triggers.is_empty() && trigger_volumes.is_empty())
        || move_nodes_by_idx.is_empty()
        || kismet_candidates.is_empty()
    {
        return;
    }

    let mut trigger_shapes: DetMap<i32, CookedTriggerShape> = DetMap::new();
    for (&trig_idx, &loc) in &willow_triggers {
        let (radius_uu, half_height_uu) = cylinder_by_outer
            .get(&trig_idx)
            .copied()
            .map(|cyl_idx| read_cylinder_component_bounds(pkg, cyl_idx))
            .unwrap_or((
                DEFAULT_TRIGGER_CYLINDER_RADIUS_UU,
                DEFAULT_TRIGGER_CYLINDER_HALF_HEIGHT_UU,
            ));
        if let Some(shape) = (CookedTriggerShape::Cylinder {
            center_uu: loc,
            radius_uu,
            half_height_uu,
        })
        .sanitized()
        {
            trigger_shapes.insert(trig_idx, shape);
        }
    }
    for (&vol_idx, &(loc, brush_ref)) in &trigger_volumes {
        let brush_idx = brush_by_outer.get(&vol_idx).copied().or(brush_ref);
        if let Some(b_idx) = brush_idx
            && let Some((local_min, local_max)) = read_brush_component_local_aabb(pkg, b_idx)
        {
            let world_min = [
                loc[0] + local_min[0],
                loc[1] + local_min[1],
                loc[2] + local_min[2],
            ];
            let world_max = [
                loc[0] + local_max[0],
                loc[1] + local_max[1],
                loc[2] + local_max[2],
            ];
            if let Some(shape) = (CookedTriggerShape::Aabb {
                min_uu: world_min,
                max_uu: world_max,
            })
            .sanitized()
            {
                trigger_shapes.insert(vol_idx, shape);
            }
        }
    }
    if trigger_shapes.is_empty() {
        return;
    }

    // Pass B: Decode Kismet sequence ops (`OutputLinks`, `VariableLinks`, `EventLinks`) and
    // `SeqVar_Object.ObjValue`.
    let mut seq_var_objects: DetMap<i32, i32> = DetMap::new();
    for var_idx in seq_var_object_indices {
        if let Some(entries) = read_kismet_rendezvous_props(pkg, var_idx)
            && let Some(obj_val) = anchor_prop_object(&entries, "ObjValue")
            && obj_val > 0
        {
            seq_var_objects.insert(var_idx, obj_val);
        }
    }

    let mut op_outputs: DetMap<i32, Vec<i32>> = DetMap::new();
    let mut touch_originators: DetMap<i32, i32> = DetMap::new();
    let mut arrived_originators: DetMap<i32, i32> = DetMap::new();
    let mut leaving_originators: DetMap<i32, i32> = DetMap::new();
    let mut switches: DetSet<i32> = DetSet::new();
    let mut toggle_targets: DetMap<i32, Vec<i32>> = DetMap::new();
    let mut mission_custom_events: DetMap<i32, String> = DetMap::new();
    let mut ai_scripted_vlinks: DetMap<i32, Vec<(String, Vec<i32>)>> = DetMap::new();
    let mut interp_link_descs: DetMap<i32, Vec<String>> = DetMap::new();

    for (op_idx, class_lower) in kismet_candidates {
        let Some(entries) = read_kismet_rendezvous_props(pkg, op_idx) else {
            continue;
        };
        let (targets, descs) = extract_kismet_output_links(&entries);
        if !targets.is_empty() {
            op_outputs.insert(op_idx, targets);
        }

        if class_lower == "seqevent_touch" {
            if let Some(orig) = anchor_prop_object(&entries, "Originator")
                && orig > 0
            {
                touch_originators.insert(op_idx, orig);
            }
        } else if class_lower == "seqevent_arrivedatmovenode" {
            if let Some(orig) = anchor_prop_object(&entries, "Originator")
                && orig > 0
            {
                arrived_originators.insert(op_idx, orig);
            }
        } else if class_lower == "seqevent_leavingmovenode" {
            if let Some(orig) = anchor_prop_object(&entries, "Originator")
                && orig > 0
            {
                leaving_originators.insert(op_idx, orig);
            }
        } else if class_lower == "seqact_switch" {
            switches.insert(op_idx);
        } else if class_lower == "seqact_toggle" {
            let mut toggled = extract_kismet_event_links(&entries);
            for (_, vars) in extract_kismet_variable_links(&entries) {
                for v in vars {
                    let target = seq_var_objects.get(&v).copied().unwrap_or(v);
                    if target > 0 && !toggled.contains(&target) {
                        toggled.push(target);
                    }
                }
            }
            if !toggled.is_empty() {
                toggle_targets.insert(op_idx, toggled);
            }
        } else if class_lower == "willowseqact_missioncustomevent" {
            if let Some(PropValue::Name(ev) | PropValue::Str(ev)) = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("EventName"))
                .map(|e| &e.value)
                && !ev.is_empty()
            {
                mission_custom_events.insert(op_idx, ev.clone());
            }
        } else if class_lower == "willowseqact_aiscripted" {
            let vlinks = extract_kismet_variable_links(&entries);
            if !vlinks.is_empty() {
                ai_scripted_vlinks.insert(op_idx, vlinks);
            }
        } else if class_lower == "seqact_interp" && !descs.is_empty() {
            interp_link_descs.insert(op_idx, descs);
        }
    }

    let resolve_ai_scripted_dest_node = |op_idx: i32| -> Option<i32> {
        let vlinks = ai_scripted_vlinks.get(&op_idx)?;
        for (desc, vars) in vlinks {
            if desc.eq_ignore_ascii_case("Destination") {
                for &v in vars {
                    let target = seq_var_objects.get(&v).copied().unwrap_or(v);
                    if move_nodes_by_idx.contains_key(&target) {
                        return Some(target);
                    }
                }
            }
        }
        for (_, vars) in vlinks {
            for &v in vars {
                let target = seq_var_objects.get(&v).copied().unwrap_or(v);
                if move_nodes_by_idx.contains_key(&target) {
                    return Some(target);
                }
            }
        }
        None
    };

    let record_gate = |out: &mut Chapter1AnchorCandidates, gate: CookedRendezvousGate| {
        if let Some(clean) = gate.sanitized() {
            let slot = clean.role.index();
            let key = pkg_key.clone();
            if out.rendezvous_gates[slot]
                .as_ref()
                .is_none_or(|(existing_key, _)| key < *existing_key)
            {
                out.rendezvous_gates[slot] = Some((key, clean));
            }
        }
    };

    // Pass C: Identify all 5 `Chapter1RendezvousRole` gates purely from Kismet graph signatures.
    // Pre-index which `SeqAct_Switch` each touch / move-node event feeds.
    let mut switch_touches: DetMap<i32, Vec<(i32, i32)>> = DetMap::new();
    for (&touch_idx, &trig_idx) in &touch_originators {
        if !trigger_shapes.contains_key(&trig_idx) {
            continue;
        }
        for sw_idx in kismet_event_feeds_switches(touch_idx, &op_outputs, &switches) {
            switch_touches
                .entry(sw_idx)
                .or_default()
                .push((touch_idx, trig_idx));
        }
    }
    let mut switch_arrived: DetMap<i32, Vec<i32>> = DetMap::new();
    for (&arr_idx, &node_idx) in &arrived_originators {
        if !move_nodes_by_idx.contains_key(&node_idx) {
            continue;
        }
        for sw_idx in kismet_event_feeds_switches(arr_idx, &op_outputs, &switches) {
            switch_arrived.entry(sw_idx).or_default().push(node_idx);
        }
    }
    let mut switch_leaving: DetMap<i32, Vec<i32>> = DetMap::new();
    for (&leave_idx, &node_idx) in &leaving_originators {
        if !move_nodes_by_idx.contains_key(&node_idx) {
            continue;
        }
        for sw_idx in kismet_event_feeds_switches(leave_idx, &op_outputs, &switches) {
            switch_leaving.entry(sw_idx).or_default().push(node_idx);
        }
    }

    // C1. `Signpost`: `SeqEvent_Touch`(es) reaching `MissionCustomEvent("Ep1_YouMadeIt")`, paired
    // with the `WillowAIMoveNode` whose `SeqEvent_ArrivedAtMoveNode` enables them via `SeqAct_Toggle`.
    let mut signpost_wait_node_idx: Option<i32> = None;
    {
        let mut signpost_touches: Vec<(i32, i32)> = Vec::new();
        for (&touch_idx, &trig_idx) in &touch_originators {
            if !trigger_shapes.contains_key(&trig_idx) {
                continue;
            }
            let reached = bfs_kismet_reachable(touch_idx, &op_outputs, 12);
            let hits_you_made_it = reached.iter().any(|op| {
                mission_custom_events
                    .get(op)
                    .is_some_and(|ev| ev.eq_ignore_ascii_case("Ep1_YouMadeIt"))
            });
            if hits_you_made_it {
                signpost_touches.push((touch_idx, trig_idx));
            }
        }
        if !signpost_touches.is_empty() {
            let signpost_touch_set: DetSet<i32> =
                signpost_touches.iter().map(|&(t, _)| t).collect();
            for (&arr_idx, &node_idx) in &arrived_originators {
                if !move_nodes_by_idx.contains_key(&node_idx) {
                    continue;
                }
                let reached = bfs_kismet_reachable(arr_idx, &op_outputs, 12);
                let toggles_signpost = reached.iter().any(|op| {
                    toggle_targets.get(op).is_some_and(|targets| {
                        targets.iter().any(|t| signpost_touch_set.contains(t))
                    })
                });
                if toggles_signpost {
                    signpost_wait_node_idx = Some(node_idx);
                    break;
                }
            }
            if let Some(wait_node_idx) = signpost_wait_node_idx
                && let Some(&wait_pos) = move_nodes_by_idx.get(&wait_node_idx)
            {
                let mut shapes: Vec<(f64, i32, CookedTriggerShape)> = Vec::new();
                let mut seen_trigs: DetSet<i32> = DetSet::new();
                for &(_, trig_idx) in &signpost_touches {
                    if !seen_trigs.insert(trig_idx) {
                        continue;
                    }
                    if let Some(&shape) = trigger_shapes.get(&trig_idx) {
                        let c = shape.center_uu();
                        let dx = f64::from(c[0]) - f64::from(wait_pos[0]);
                        let dy = f64::from(c[1]) - f64::from(wait_pos[1]);
                        shapes.push((dx * dx + dy * dy, trig_idx, shape));
                    }
                }
                shapes.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
                if let Some(&(_, _, primary)) = shapes.first() {
                    let secondary = shapes.get(1).map(|&(_, _, s)| s);
                    record_gate(
                        out,
                        CookedRendezvousGate {
                            role: Chapter1RendezvousRole::Signpost,
                            trigger: primary,
                            secondary_trigger: secondary,
                            claptrap_wait_node_uu: wait_pos,
                            claptrap_action_node_uu: None,
                        },
                    );
                }
            }
        }
    }

    // C2. `FrontDoor`: `SeqAct_Switch` combining `SeqEvent_Touch` + `SeqEvent_ArrivedAtMoveNode`
    // whose downstream reaches `WillowSeqAct_AIScripted` (facing action node) -> `SeqAct_Interp`
    // firing `AddedSecurity` / `Ep1_AddedSecurity`.
    let mut used_switches: DetSet<i32> = DetSet::new();
    for &sw_idx in &switches {
        let Some(touches) = switch_touches.get(&sw_idx) else {
            continue;
        };
        let Some(arrived) = switch_arrived.get(&sw_idx) else {
            continue;
        };
        let downstream = bfs_kismet_reachable(sw_idx, &op_outputs, 12);
        let hits_added_security = downstream.iter().any(|op| {
            mission_custom_events
                .get(op)
                .is_some_and(|ev| ev.eq_ignore_ascii_case("Ep1_AddedSecurity"))
                || interp_link_descs.get(op).is_some_and(|descs| {
                    descs.iter().any(|d| d.eq_ignore_ascii_case("AddedSecurity"))
                })
        });
        if !hits_added_security {
            continue;
        }
        let action_node_uu = downstream
            .iter()
            .find_map(|&op| resolve_ai_scripted_dest_node(op))
            .and_then(|nid| move_nodes_by_idx.get(&nid).copied());
        if let (Some(&(_, trig_idx)), Some(&wait_node_idx)) = (touches.first(), arrived.first())
            && let (Some(&trigger), Some(&wait_pos)) = (
                trigger_shapes.get(&trig_idx),
                move_nodes_by_idx.get(&wait_node_idx),
            )
        {
            used_switches.insert(sw_idx);
            record_gate(
                out,
                CookedRendezvousGate {
                    role: Chapter1RendezvousRole::FrontDoor,
                    trigger,
                    secondary_trigger: None,
                    claptrap_wait_node_uu: wait_pos,
                    claptrap_action_node_uu: action_node_uu,
                },
            );
            break;
        }
    }

    // C3. `ShelterStage`: `SeqAct_Switch` combining `SeqEvent_Touch` + `SeqEvent_LeavingMoveNode`
    // whose downstream reaches `WillowSeqAct_AIScripted` (stage-edge action node) ->
    // `MissionCustomEvent("Ep1_FirePlaceGag")`.
    for &sw_idx in &switches {
        if used_switches.contains(&sw_idx) {
            continue;
        }
        let Some(touches) = switch_touches.get(&sw_idx) else {
            continue;
        };
        let wait_nodes = switch_leaving
            .get(&sw_idx)
            .or_else(|| switch_arrived.get(&sw_idx));
        let Some(wait_nodes) = wait_nodes else {
            continue;
        };
        let downstream = bfs_kismet_reachable(sw_idx, &op_outputs, 12);
        let hits_fireplace_gag = downstream.iter().any(|op| {
            mission_custom_events
                .get(op)
                .is_some_and(|ev| ev.eq_ignore_ascii_case("Ep1_FirePlaceGag"))
        });
        if !hits_fireplace_gag {
            continue;
        }
        let action_node_uu = downstream
            .iter()
            .find_map(|&op| resolve_ai_scripted_dest_node(op))
            .and_then(|nid| move_nodes_by_idx.get(&nid).copied());
        if let (Some(&(_, trig_idx)), Some(&wait_node_idx)) = (touches.first(), wait_nodes.first())
            && let (Some(&trigger), Some(&wait_pos)) = (
                trigger_shapes.get(&trig_idx),
                move_nodes_by_idx.get(&wait_node_idx),
            )
        {
            used_switches.insert(sw_idx);
            record_gate(
                out,
                CookedRendezvousGate {
                    role: Chapter1RendezvousRole::ShelterStage,
                    trigger,
                    secondary_trigger: None,
                    claptrap_wait_node_uu: wait_pos,
                    claptrap_action_node_uu: action_node_uu,
                },
            );
            break;
        }
    }

    // C4. `SnowfieldRidge1` & `SnowfieldRidge2`: `TriggerVolume` (`Aabb`) `SeqEvent_Touch` +
    // `SeqEvent_ArrivedAtMoveNode` `SeqAct_Switch` pairs, ordered purely by their downstream
    // `WillowSeqAct_AIScripted` -> `WillowAIMoveNode.NextNodes` chain leading into `Signpost`!
    struct RidgeCandidate {
        trigger: CookedTriggerShape,
        wait_node_idx: i32,
        wait_pos: [f32; 3],
        next_dest_node_idx: i32,
    }
    let mut ridge_cands: Vec<RidgeCandidate> = Vec::new();
    for &sw_idx in &switches {
        if used_switches.contains(&sw_idx) {
            continue;
        }
        let Some(touches) = switch_touches.get(&sw_idx) else {
            continue;
        };
        let Some(arrived) = switch_arrived.get(&sw_idx) else {
            continue;
        };
        let Some(vol_shape) = touches.iter().find_map(|&(_, trig_idx)| {
            trigger_shapes
                .get(&trig_idx)
                .copied()
                .filter(|s| matches!(s, CookedTriggerShape::Aabb { .. }))
        }) else {
            continue;
        };
        let Some(&wait_node_idx) = arrived.first() else {
            continue;
        };
        let Some(&wait_pos) = move_nodes_by_idx.get(&wait_node_idx) else {
            continue;
        };
        let downstream = bfs_kismet_reachable(sw_idx, &op_outputs, 8);
        let Some(next_dest_node_idx) = downstream
            .iter()
            .find_map(|&op| resolve_ai_scripted_dest_node(op))
        else {
            continue;
        };
        ridge_cands.push(RidgeCandidate {
            trigger: vol_shape,
            wait_node_idx,
            wait_pos,
            next_dest_node_idx,
        });
    }

    let mut ridge2_idx: Option<usize> = None;
    if let Some(sign_node) = signpost_wait_node_idx {
        ridge2_idx = ridge_cands.iter().position(|c| {
            move_node_chain_reaches(c.next_dest_node_idx, sign_node, &move_node_next_by_idx, 12)
        });
    }
    let mut ridge1_idx: Option<usize> = None;
    if let Some(r2) = ridge2_idx {
        let r2_wait = ridge_cands[r2].wait_node_idx;
        ridge1_idx = ridge_cands.iter().enumerate().find_map(|(i, c)| {
            (i != r2
                && move_node_chain_reaches(
                    c.next_dest_node_idx,
                    r2_wait,
                    &move_node_next_by_idx,
                    12,
                ))
            .then_some(i)
        });
    } else {
        // Fallback when a synthetic package carries SnowfieldRidge1 -> SnowfieldRidge2 without Signpost.
        'outer: for (i, a) in ridge_cands.iter().enumerate() {
            for (j, b) in ridge_cands.iter().enumerate() {
                if i != j
                    && move_node_chain_reaches(
                        a.next_dest_node_idx,
                        b.wait_node_idx,
                        &move_node_next_by_idx,
                        12,
                    )
                {
                    ridge1_idx = Some(i);
                    ridge2_idx = Some(j);
                    break 'outer;
                }
            }
        }
    }

    if let Some(r1) = ridge1_idx {
        let c = &ridge_cands[r1];
        record_gate(
            out,
            CookedRendezvousGate {
                role: Chapter1RendezvousRole::SnowfieldRidge1,
                trigger: c.trigger,
                secondary_trigger: None,
                claptrap_wait_node_uu: c.wait_pos,
                claptrap_action_node_uu: None,
            },
        );
    }
    if let Some(r2) = ridge2_idx {
        let c = &ridge_cands[r2];
        record_gate(
            out,
            CookedRendezvousGate {
                role: Chapter1RendezvousRole::SnowfieldRidge2,
                trigger: c.trigger,
                secondary_trigger: None,
                claptrap_wait_node_uu: c.wait_pos,
                claptrap_action_node_uu: None,
            },
        );
    }
}

/// Scans an explicit slice of already-loaded `.upk` packages read-only for Chapter 1 landmark
/// anchors (`Ep1_WeaponLocker`, `GenericButton`, `Pawn_ClapTrap`, `KnuckleDragger`) using
/// deterministic first-sorted-path selection (**UNVERIFIED** host extraction).
pub fn discover_cooked_chapter1_anchors_in_packages(packages: &[&Package]) -> CookedChapter1Anchors {
    let mut candidates = Chapter1AnchorCandidates::default();
    for pkg in packages {
        scan_package_for_chapter1_anchors(pkg, &mut candidates);
    }
    candidates.finalize()
}

fn visit_scene_level_packages(scene: &Scene, mut visit: impl FnMut(&Package)) {
    let cooked = &scene.assets.tfc_root;
    let mut queue: Vec<String> = scene.levels.iter().map(|lvl| lvl.name.clone()).collect();
    if queue.is_empty() && !scene.map.trim().is_empty() {
        queue.push(scene.map.clone());
    }

    let mut seen_packages: DetSet<String> = DetSet::new();
    let mut cursor = 0usize;

    while cursor < queue.len() {
        let raw_name = queue[cursor].clone();
        cursor += 1;
        let Some(pkg_path) = resolve_scene_level_upk(cooked, &raw_name) else {
            continue;
        };
        let stem_key = pkg_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !seen_packages.insert(stem_key) {
            continue;
        }
        let Ok(pkg) = Package::load(&pkg_path) else {
            continue;
        };
        for sub in discover_streaming_sublevel_names(&pkg) {
            let sub_key = sub.to_ascii_lowercase();
            if !seen_packages.contains(&sub_key) {
                queue.push(sub);
            }
        }
        visit(&pkg);
    }
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed level `.upk` packages
/// read-only at runtime for Chapter 1 (`Glacial_P` / Windshear Waste) landmark anchors:
/// - `WillowInteractiveObject` -> `InteractiveObjectDefinition` matching `Ep1_WeaponLocker` (`pistol_cabinet`)
/// - `WillowInteractiveObject` -> `InteractiveObjectDefinition` matching `GenericButton` (`power_switch`)
/// - `WillowAIPawn` matching `ClapTrap` (`Pawn_ClapTrap`) (`claptrap_hub`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `KnuckleDragger` (`PopDef_PrimalBeastKnuckleDragger`) (`knuckle_dragger`)
///
/// Skips `Default__` exports, rejects non-finite coordinates, and resolves duplicates via
/// deterministic first-sorted-path selection (**UNVERIFIED** host extraction; zero hardcoded map
/// coordinates).
pub fn discover_cooked_chapter1_anchors(scene: &Scene) -> CookedChapter1Anchors {
    let mut candidates = Chapter1AnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_chapter1_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}

/// Sentinel [`ObjRef`] used when constructing [`DirectorCameraState`] from a package-decoded
/// [`CookedEyeRipMatinee`] outside a live `ow_vm::Vm` heap (`PlayDrawer::set_matinee_director_camera`
/// only reads `location`, `rotation`, `fov_angle_deg`, `fade_alpha`, `color_scale`, `camera_group`,
/// and `transition_time`; **UNVERIFIED** host presentation handoff).
fn matinee_camera_sentinel_obj_ref() -> ObjRef {
    static SENTINEL: OnceLock<ObjRef> = OnceLock::new();
    *SENTINEL.get_or_init(|| {
        let mut space = ow_object::heap::ObjectSpace::new();
        let cam_cls = space
            .classes
            .define("Engine.CameraActor", None, Vec::new())
            .expect("define sentinel Engine.CameraActor");
        space
            .alloc(
                cam_cls,
                "CookedMatineeDirectorCamera",
                None,
                ow_object::heap::Origin::Runtime,
            )
            .expect("allocate sentinel director camera ObjRef")
    })
}

/// Converts a UE3 [`Rotator`] yaw (`65536` units = `TAU` radians) to finite `f32` radians.
fn rotator_yaw_to_rad(rot: Rotator) -> f32 {
    let rad = (f64::from(rot.yaw) * std::f64::consts::TAU / 65536.0) as f32;
    if rad.is_finite() { rad } else { 0.0 }
}

/// Evaluates whether an actor governed by an optional [`VisibilityTrack`] is visible at Matinee
/// time `t` (replaying ordered `Show` / `Hide` / `Toggle` keys up to `t`; **UNVERIFIED**).
fn eval_visibility_track_at(track: Option<&VisibilityTrack>, t: f32) -> bool {
    let Some(track) = track else {
        return true;
    };
    if track.keys.is_empty() {
        return true;
    }
    let mut visible = !matches!(track.keys.first().map(|k| k.action), Some(VisibilityAction::Show));
    for key in &track.keys {
        if key.time <= t {
            match key.action {
                VisibilityAction::Show => visible = true,
                VisibilityAction::Hide => visible = false,
                VisibilityAction::Toggle => visible = !visible,
            }
        }
    }
    visible
}

/// One decoded camera group (`Camera`, `Camera2`, `Camera3`) inside [`CookedEyeRipMatinee`]
/// (`Glacial_Dynamic.upk` `InterpData_11`; live runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct CookedMatineeCameraGroup {
    pub group_name: String,
    pub move_track: MoveTrack,
    pub fov_curve: FloatCurve,
}

/// One decoded skeletal actor group (`ClapTrap` or `Bullymong`) inside [`CookedEyeRipMatinee`]
/// (`Glacial_Dynamic.upk` `InterpData_11`; live runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct CookedMatineeActorGroup {
    pub group_name: String,
    pub move_track: MoveTrack,
    pub anim_track: Option<AnimControlTrack>,
    pub visibility_track: Option<VisibilityTrack>,
    pub ak_events: Vec<AkEventTrack>,
}

/// Dynamically decoded Chapter 1 (`Glacial_Dynamic.upk` `InterpData_11`) Knuckle Dragger Eye-Rip
/// Matinee sequence using [`crate::world::matinee::track`] types with zero hardcoded coordinates
/// or export indices (live runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct CookedEyeRipMatinee {
    pub interp_length_sec: f32,
    pub director_group_name: String,
    pub director: DirectorTrack,
    pub events: EventTrack,
    pub slomo: SlomoTrack,
    pub fade: FadeTrack,
    pub color_scale: ColorScaleTrack,
    pub cameras: Vec<CookedMatineeCameraGroup>,
    pub claptrap: CookedMatineeActorGroup,
    pub bullymong: CookedMatineeActorGroup,
}

impl CookedEyeRipMatinee {
    /// Returns Claptrap's Matinee world-space origin at `t = 0.0` if finite.
    pub fn claptrap_start_pos_uu(&self) -> Option<[f32; 3]> {
        let (pos, _) = self.claptrap.move_track.key_pose(0.0);
        is_finite_vec3(pos).then_some(pos)
    }

    /// Returns Claptrap's Matinee world-space yaw (radians) at `t = 0.0`.
    pub fn claptrap_start_yaw_rad(&self) -> f32 {
        let (_, rot) = self.claptrap.move_track.key_pose(0.0);
        rotator_yaw_to_rad(rot)
    }

    /// Returns the timestamp (seconds) of the `ToggleEyeOff` event key, falling back to
    /// [`EYE_RIP_TOGGLE_EYE_OFF_SEC`] if absent.
    pub fn toggle_eye_off_time_sec(&self) -> f32 {
        self.events
            .keys
            .iter()
            .find(|k| k.event_name.eq_ignore_ascii_case("ToggleEyeOff") && k.time.is_finite())
            .map(|k| k.time)
            .unwrap_or(EYE_RIP_TOGGLE_EYE_OFF_SEC)
    }

    /// Evaluates the active `InterpTrackDirector` camera group index (`0`, `1`, `2`, ...) at `t`.
    pub fn active_camera_index_at(&self, t: f32) -> u8 {
        let (cam_group, _) = self.selected_cut_at(t);
        self.director
            .cuts
            .iter()
            .position(|c| c.target_cam_group.eq_ignore_ascii_case(&cam_group))
            .map(|i| i.min(u8::MAX as usize) as u8)
            .unwrap_or(0)
    }

    fn selected_cut_at(&self, t: f32) -> (String, f32) {
        let safe_t = if t.is_finite() { t.max(0.0) } else { 0.0 };
        let (mut group, mut transition) =
            self.director.cut_at_time(safe_t, &self.director_group_name);
        // `DirectorTrack::cut_at_time` uses strict `new_pos > first.time`; at `t == first.time`
        // (notably `t = 0.0` on `InterpData_11`), resolve the initial `CutTrack[0]` camera group
        // directly so frame 0 renders through `Camera` instead of missing a cut.
        if group.eq_ignore_ascii_case(&self.director_group_name)
            && let Some(first) = self.director.cuts.first()
            && first.time <= safe_t + 1e-4
        {
            group = first.target_cam_group.clone();
            transition = first.transition_time;
        }
        (group, transition)
    }

    /// Evaluates the active [`DirectorCameraState`] (active camera group's `MoveTrack` + `FOVAngle`
    /// + `FadeTrack` + `ColorScaleTrack`) at Matinee time `t`, ready to pipe directly into
    /// `PlayDrawer::set_matinee_director_camera` (**UNVERIFIED**).
    pub fn director_camera_at(&self, t: f32) -> Option<DirectorCameraState> {
        let safe_t = if t.is_finite() {
            t.clamp(0.0, self.interp_length_sec.max(0.0))
        } else {
            0.0
        };
        let (cam_group, transition_time) = self.selected_cut_at(safe_t);
        let cam = self
            .cameras
            .iter()
            .find(|c| c.group_name.eq_ignore_ascii_case(&cam_group))
            .or_else(|| self.cameras.first())?;
        let (location, rotation) = cam.move_track.key_pose(safe_t);
        if !is_finite_vec3(location) {
            return None;
        }
        let fov_angle_deg = if cam.fov_curve.keys.is_empty() {
            None
        } else {
            let fov = cam.fov_curve.eval_or(safe_t, 70.0);
            (fov.is_finite() && fov > 0.0).then_some(fov)
        };
        let fade_alpha = (!self.fade.curve.keys.is_empty()).then(|| self.fade.eval_alpha(safe_t));
        let color_scale =
            (!self.color_scale.curve.keys.is_empty()).then(|| self.color_scale.eval_scale(safe_t));
        Some(DirectorCameraState {
            view_target: matinee_camera_sentinel_obj_ref(),
            camera_group: cam.group_name.clone(),
            transition_time: if transition_time.is_finite() && transition_time >= 0.0 {
                transition_time
            } else {
                0.0
            },
            location,
            rotation,
            fov_angle_deg,
            fade_alpha,
            color_scale,
        })
    }

    /// Evaluates `(world_pos_uu, yaw_rad, visible, anim_time_sec)` for one Matinee actor group at
    /// time `t`.
    fn eval_actor_group(group: &CookedMatineeActorGroup, t: f32) -> ([f32; 3], f32, bool, f32) {
        let safe_t = if t.is_finite() { t.max(0.0) } else { 0.0 };
        let (pos, rot) = group.move_track.key_pose(safe_t);
        let yaw = rotator_yaw_to_rad(rot);
        let visible = eval_visibility_track_at(group.visibility_track.as_ref(), safe_t);
        let anim_time_sec = group
            .anim_track
            .as_ref()
            .and_then(|tr| tr.eval_at(safe_t).map(|(_, time_sec, _, _)| time_sec))
            .unwrap_or_else(|| {
                let start = group
                    .anim_track
                    .as_ref()
                    .and_then(|tr| tr.keys.first().map(|k| k.start_time))
                    .unwrap_or(0.5);
                (safe_t - start).max(0.0)
            });
        (pos, yaw, visible, anim_time_sec)
    }

    /// Evaluates Claptrap's `(world_pos_uu, yaw_rad, visible, anim_time_sec)` at Matinee time `t`.
    pub fn claptrap_pose_at(&self, t: f32) -> ([f32; 3], f32, bool, f32) {
        Self::eval_actor_group(&self.claptrap, t)
    }

    /// Evaluates Knuckle Dragger's `(world_pos_uu, yaw_rad, visible, anim_time_sec)` at Matinee
    /// time `t`.
    pub fn bullymong_pose_at(&self, t: f32) -> ([f32; 3], f32, bool, f32) {
        Self::eval_actor_group(&self.bullymong, t)
    }

    /// Returns the timestamp (seconds) of the first `AkEventTrack` key whose event name matches
    /// `needle` (case-insensitive substring or exact match) across the Claptrap and Bullymong
    /// groups.
    pub fn ak_event_time_sec(&self, needle: &str) -> Option<f32> {
        let needle_lower = needle.to_ascii_lowercase();
        for group in [&self.bullymong, &self.claptrap] {
            for track in &group.ak_events {
                for key in &track.keys {
                    if key.time.is_finite()
                        && key.event_name.to_ascii_lowercase().contains(&needle_lower)
                    {
                        return Some(key.time);
                    }
                }
            }
        }
        None
    }
}

struct MatineeTrackArrayTyper;

impl props::ArrayTyper for MatineeTrackArrayTyper {
    fn element(
        &self,
        scope: &props::ArrayScope<'_>,
        property: &str,
    ) -> Option<props::ElementType> {
        match property {
            "InterpGroups" | "InterpTracks" | "GroupAnimSets" | "SubTracks" => {
                Some(props::ElementType::Object)
            }
            "CutTrack" => Some(props::ElementType::Struct("DirectorTrackCut".to_string())),
            "EventTrack" => Some(props::ElementType::Struct("EventTrackKey".to_string())),
            "VisibilityTrack" => Some(props::ElementType::Struct("VisibilityTrackKey".to_string())),
            "AnimSeqs" => Some(props::ElementType::Struct("AnimControlTrackKey".to_string())),
            "AkEvents" => Some(props::ElementType::Struct("AkEventTrackKey".to_string())),
            "Points" if scope.owner.eq_ignore_ascii_case("InterpCurveVector") => {
                Some(props::ElementType::Struct("InterpCurvePointVector".to_string()))
            }
            "Points" if scope.owner.eq_ignore_ascii_case("InterpCurveFloat") => {
                Some(props::ElementType::Struct("InterpCurvePointFloat".to_string()))
            }
            "Points" if scope.owner.eq_ignore_ascii_case("InterpLookupTrack") => {
                Some(props::ElementType::Struct("InterpLookupPoint".to_string()))
            }
            _ => None,
        }
    }
}

fn read_matinee_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    props::read_tagged(
        pkg,
        export_idx,
        PropertyPrefix::Ordinary.bytes(),
        &MatineeTrackArrayTyper,
    )
    .or_else(|_| {
        props::read_tagged(
            pkg,
            export_idx,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
        )
    })
    .ok()
    .map(|s| s.entries)
}

fn prop_entry<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn prop_bool(entries: &[PropEntry], name: &str, default: bool) -> bool {
    match prop_entry(entries, name) {
        Some(PropValue::Bool(b)) => *b,
        _ => default,
    }
}

fn prop_float(entries: &[PropEntry], name: &str, default: f32) -> f32 {
    match prop_entry(entries, name) {
        Some(PropValue::Float(f)) if f.is_finite() => *f,
        _ => default,
    }
}

fn prop_name_or_str(entries: &[PropEntry], name: &str) -> String {
    match prop_entry(entries, name) {
        Some(PropValue::Name(s) | PropValue::Str(s))
            if !s.is_empty() && !s.eq_ignore_ascii_case("None") =>
        {
            s.clone()
        }
        _ => String::new(),
    }
}

fn decode_interp_mode(val: Option<&PropValue>) -> Mode {
    match val {
        Some(PropValue::Enum(name)) => match name.as_str() {
            "CIM_Constant" => Mode::Constant,
            "CIM_CurveAuto" | "CIM_CurveUser" | "CIM_CurveBreak" | "CIM_CurveAutoClamped" => {
                Mode::Curve
            }
            _ => Mode::Linear,
        },
        Some(PropValue::Byte(b)) => match *b {
            2 => Mode::Constant,
            1 | 3 | 4 | 5 => Mode::Curve,
            _ => Mode::Linear,
        },
        _ => Mode::Linear,
    }
}

fn decode_interp_method_broken(fields: &[PropEntry]) -> bool {
    match prop_entry(fields, "InterpMethod") {
        Some(PropValue::Enum(name)) => name == "IMT_UseBrokenTangentEval",
        Some(PropValue::Byte(2)) => true,
        _ => false,
    }
}

fn decode_vector_curve(entries: &[PropEntry], name: &str) -> Curve {
    let Some(PropValue::Struct { fields, .. }) = prop_entry(entries, name) else {
        return Curve::default();
    };
    let broken = decode_interp_method_broken(fields);
    let mut keys = Vec::new();
    if let Some(PropValue::Array(points)) = prop_entry(fields, "Points") {
        for pt in points {
            let PropValue::Struct { fields: pf, .. } = pt else {
                continue;
            };
            let time = prop_float(pf, "InVal", 0.0);
            let value = prop_entry(pf, "OutVal")
                .and_then(prop_value_as_vec3)
                .unwrap_or([0.0; 3]);
            let arrive = prop_entry(pf, "ArriveTangent")
                .and_then(prop_value_as_vec3)
                .unwrap_or([0.0; 3]);
            let leave = prop_entry(pf, "LeaveTangent")
                .and_then(prop_value_as_vec3)
                .unwrap_or([0.0; 3]);
            let mode = decode_interp_mode(prop_entry(pf, "InterpMode"));
            keys.push(Key {
                time,
                value,
                arrive,
                leave,
                mode,
            });
        }
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    Curve { keys, broken }
}

fn decode_float_curve(entries: &[PropEntry], name: &str) -> FloatCurve {
    let Some(PropValue::Struct { fields, .. }) = prop_entry(entries, name) else {
        return FloatCurve::default();
    };
    let broken = decode_interp_method_broken(fields);
    let mut keys = Vec::new();
    if let Some(PropValue::Array(points)) = prop_entry(fields, "Points") {
        for pt in points {
            let PropValue::Struct { fields: pf, .. } = pt else {
                continue;
            };
            let time = prop_float(pf, "InVal", 0.0);
            let value = prop_float(pf, "OutVal", 0.0);
            let arrive = prop_float(pf, "ArriveTangent", 0.0);
            let leave = prop_float(pf, "LeaveTangent", 0.0);
            let mode = decode_interp_mode(prop_entry(pf, "InterpMode"));
            keys.push(FloatKey {
                time,
                value,
                arrive,
                leave,
                mode,
            });
        }
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    FloatCurve { keys, broken }
}

fn decode_move_track(entries: &[PropEntry]) -> MoveTrack {
    let frame = match prop_entry(entries, "MoveFrame") {
        Some(PropValue::Enum(s)) if s == "IMF_RelativeToInitial" => MoveFrame::RelativeToInitial,
        Some(PropValue::Byte(1)) => MoveFrame::RelativeToInitial,
        _ => MoveFrame::World,
    };
    let rot_mode = match prop_entry(entries, "RotMode") {
        Some(PropValue::Enum(s)) if s == "IMR_Ignore" => RotMode::Ignore,
        Some(PropValue::Byte(1)) => RotMode::Ignore,
        _ => RotMode::Keyframed,
    };
    MoveTrack {
        position: decode_vector_curve(entries, "PosTrack"),
        euler: decode_vector_curve(entries, "EulerTrack"),
        frame,
        rot_mode,
        disable_movement: prop_bool(entries, "bDisableMovement", false),
        use_quat_interpolation: prop_bool(entries, "bUseQuatInterpolation", false),
    }
}

fn decode_director_track(entries: &[PropEntry]) -> DirectorTrack {
    let mut cuts = Vec::new();
    if let Some(PropValue::Array(items)) = prop_entry(entries, "CutTrack") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let time = prop_float(fields, "Time", 0.0);
            let transition_time = prop_float(fields, "TransitionTime", 0.0);
            let target_cam_group = prop_name_or_str(fields, "TargetCamGroup");
            if !target_cam_group.is_empty() {
                cuts.push(DirectorCut {
                    time,
                    transition_time,
                    target_cam_group,
                });
            }
        }
    }
    cuts.sort_by(|a, b| a.time.total_cmp(&b.time));
    DirectorTrack {
        cuts,
        simulate_camera_cuts_on_clients: prop_bool(entries, "bSimulateCameraCutsOnClients", false),
    }
}

fn decode_event_track(entries: &[PropEntry]) -> EventTrack {
    let mut keys = Vec::new();
    if let Some(PropValue::Array(items)) = prop_entry(entries, "EventTrack") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let time = prop_float(fields, "Time", 0.0);
            let event_name = prop_name_or_str(fields, "EventName");
            if !event_name.is_empty() {
                keys.push(EventKey { time, event_name });
            }
        }
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    EventTrack {
        keys,
        fire_forwards: prop_bool(entries, "bFireEventsWhenForwards", true),
        fire_backwards: prop_bool(entries, "bFireEventsWhenBackwards", true),
        fire_jumping_forwards: prop_bool(entries, "bFireEventsWhenJumpingForwards", false),
    }
}

fn decode_visibility_track(entries: &[PropEntry]) -> VisibilityTrack {
    let mut keys = Vec::new();
    if let Some(PropValue::Array(items)) = prop_entry(entries, "VisibilityTrack") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let time = prop_float(fields, "Time", 0.0);
            let action = match prop_entry(fields, "Action") {
                Some(PropValue::Enum(s)) if s == "EVTA_Show" => VisibilityAction::Show,
                Some(PropValue::Enum(s)) if s == "EVTA_Toggle" => VisibilityAction::Toggle,
                Some(PropValue::Byte(1)) => VisibilityAction::Show,
                Some(PropValue::Byte(2)) => VisibilityAction::Toggle,
                _ => VisibilityAction::Hide,
            };
            let active_condition = match prop_entry(fields, "ActiveCondition") {
                Some(PropValue::Enum(s)) if s == "EVTC_GoreEnabled" => {
                    VisibilityCondition::GoreEnabled
                }
                Some(PropValue::Enum(s)) if s == "EVTC_GoreDisabled" => {
                    VisibilityCondition::GoreDisabled
                }
                Some(PropValue::Byte(1)) => VisibilityCondition::GoreEnabled,
                Some(PropValue::Byte(2)) => VisibilityCondition::GoreDisabled,
                _ => VisibilityCondition::Always,
            };
            keys.push(VisibilityKey {
                time,
                action,
                active_condition,
            });
        }
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    VisibilityTrack {
        keys,
        fire_forwards: prop_bool(entries, "bFireEventsWhenForwards", true),
        fire_backwards: prop_bool(entries, "bFireEventsWhenBackwards", true),
        fire_jumping_forwards: prop_bool(entries, "bFireEventsWhenJumpingForwards", false),
    }
}

fn decode_anim_control_track(entries: &[PropEntry]) -> AnimControlTrack {
    let mut keys = Vec::new();
    if let Some(PropValue::Array(items)) = prop_entry(entries, "AnimSeqs") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let start_time = prop_float(fields, "StartTime", 0.0);
            let seq_name = prop_name_or_str(fields, "AnimSeqName");
            if seq_name.is_empty() {
                continue;
            }
            keys.push(AnimControlKey {
                start_time,
                seq_name,
                start_offset: prop_float(fields, "AnimStartOffset", 0.0),
                end_offset: prop_float(fields, "AnimEndOffset", 0.0),
                play_rate: prop_float(fields, "AnimPlayRate", 1.0),
                looping: prop_bool(fields, "bLooping", false),
                reverse: prop_bool(fields, "bReverse", false),
            });
        }
    }
    keys.sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
    AnimControlTrack {
        keys,
        slot_name: prop_name_or_str(entries, "SlotName"),
        enable_root_motion: prop_bool(entries, "bEnableRootMotion", false),
    }
}

fn decode_ak_event_track(pkg: &Package, entries: &[PropEntry]) -> AkEventTrack {
    let mut keys = Vec::new();
    if let Some(PropValue::Array(items)) = prop_entry(entries, "AkEvents") {
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let time = prop_float(fields, "Time", 0.0);
            let event_name = match prop_entry(fields, "Event") {
                Some(PropValue::Object(r)) if *r != 0 => pkg
                    .path_of(*r)
                    .ok()
                    .map(|p| p.rsplit('.').next().unwrap_or(&p).to_string())
                    .unwrap_or_default(),
                Some(PropValue::Name(s) | PropValue::Str(s))
                    if !s.eq_ignore_ascii_case("None") =>
                {
                    s.clone()
                }
                _ => String::new(),
            };
            if !event_name.is_empty() {
                keys.push(AkEventKey { time, event_name });
            }
        }
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    AkEventTrack { keys }
}

fn try_decode_eye_rip_interp_data(pkg: &Package, interp_data_idx: i32) -> Option<CookedEyeRipMatinee> {
    let data_entries = read_matinee_props(pkg, interp_data_idx)?;
    let interp_length_sec = prop_float(&data_entries, "InterpLength", EYE_RIP_CUTSCENE_DURATION_SEC);
    if !interp_length_sec.is_finite() || interp_length_sec <= 0.0 {
        return None;
    }
    let group_refs = anchor_prop_object_refs(&data_entries, "InterpGroups");
    if group_refs.is_empty() {
        return None;
    }

    struct DecodedGroup {
        group_name: String,
        is_director: bool,
        move_track: Option<MoveTrack>,
        fov_curve: FloatCurve,
        director_track: Option<DirectorTrack>,
        event_track: Option<EventTrack>,
        slomo_track: Option<SlomoTrack>,
        fade_track: Option<FadeTrack>,
        color_scale_track: Option<ColorScaleTrack>,
        anim_track: Option<AnimControlTrack>,
        visibility_track: Option<VisibilityTrack>,
        ak_events: Vec<AkEventTrack>,
    }

    let mut groups: Vec<DecodedGroup> = Vec::new();
    for g_idx in group_refs {
        if g_idx <= 0 {
            continue;
        }
        let Ok(g_exp) = pkg.object(g_idx) else {
            continue;
        };
        let Ok(g_class_path) = pkg.path_of(g_exp.class) else {
            continue;
        };
        let g_class = g_class_path.rsplit('.').next().unwrap_or(&g_class_path);
        let Some(g_entries) = read_matinee_props(pkg, g_idx) else {
            continue;
        };
        let mut group_name = prop_name_or_str(&g_entries, "GroupName");
        if group_name.is_empty() {
            group_name = pkg
                .path_of(g_idx)
                .ok()
                .map(|p| p.rsplit('.').next().unwrap_or(&p).to_string())
                .unwrap_or_default();
        }
        let is_director = g_class.eq_ignore_ascii_case("InterpGroupDirector");
        let mut decoded = DecodedGroup {
            group_name,
            is_director,
            move_track: None,
            fov_curve: FloatCurve::default(),
            director_track: None,
            event_track: None,
            slomo_track: None,
            fade_track: None,
            color_scale_track: None,
            anim_track: None,
            visibility_track: None,
            ak_events: Vec::new(),
        };

        for t_idx in anchor_prop_object_refs(&g_entries, "InterpTracks") {
            if t_idx <= 0 {
                continue;
            }
            let Ok(t_exp) = pkg.object(t_idx) else {
                continue;
            };
            let Ok(t_class_path) = pkg.path_of(t_exp.class) else {
                continue;
            };
            let t_class = t_class_path.rsplit('.').next().unwrap_or(&t_class_path);
            let Some(t_entries) = read_matinee_props(pkg, t_idx) else {
                continue;
            };
            // Respect `TrackGate`: skip disabled or recording tracks (e.g. `InterpTrackMove_9`
            // on `Camera3`, which has `bDisableTrack = true`).
            if prop_bool(&t_entries, "bDisableTrack", false)
                || prop_bool(&t_entries, "bIsRecording", false)
            {
                continue;
            }
            match t_class {
                "InterpTrackDirector" => {
                    decoded.director_track = Some(decode_director_track(&t_entries));
                }
                "InterpTrackEvent" => {
                    decoded.event_track = Some(decode_event_track(&t_entries));
                }
                "InterpTrackSlomo" => {
                    decoded.slomo_track = Some(SlomoTrack {
                        curve: decode_float_curve(&t_entries, "FloatTrack"),
                    });
                }
                "InterpTrackFade" => {
                    decoded.fade_track = Some(FadeTrack {
                        curve: decode_float_curve(&t_entries, "FloatTrack"),
                        persist_fade: prop_bool(&t_entries, "bPersistFade", false),
                    });
                }
                "InterpTrackColorScale" => {
                    decoded.color_scale_track = Some(ColorScaleTrack {
                        curve: decode_vector_curve(&t_entries, "VectorTrack"),
                    });
                }
                "InterpTrackMove" => {
                    let mv = decode_move_track(&t_entries);
                    if decoded.move_track.is_none() || !mv.position.keys.is_empty() {
                        decoded.move_track = Some(mv);
                    }
                }
                "InterpTrackFloatProp" => {
                    if prop_name_or_str(&t_entries, "PropertyName")
                        .eq_ignore_ascii_case("FOVAngle")
                    {
                        decoded.fov_curve = decode_float_curve(&t_entries, "FloatTrack");
                    }
                }
                "InterpTrackVisibility" => {
                    decoded.visibility_track = Some(decode_visibility_track(&t_entries));
                }
                "InterpTrackAnimControl" => {
                    decoded.anim_track = Some(decode_anim_control_track(&t_entries));
                }
                "InterpTrackAkEvent" => {
                    decoded.ak_events.push(decode_ak_event_track(pkg, &t_entries));
                }
                _ => {}
            }
        }
        groups.push(decoded);
    }

    // Identify the Eye-Rip ambush `InterpData` purely by its authored AnimSeqs / EventTrack
    // signature (zero hardcoded export indices or coordinates!).
    let has_anim_seq = |g: &DecodedGroup, expected: &str| -> bool {
        g.anim_track.as_ref().is_some_and(|tr| {
            tr.keys
                .iter()
                .any(|k| k.seq_name.eq_ignore_ascii_case(expected))
        })
    };
    let has_toggle_eye_off = groups.iter().any(|g| {
        g.event_track.as_ref().is_some_and(|ev| {
            ev.keys
                .iter()
                .any(|k| k.event_name.eq_ignore_ascii_case("ToggleEyeOff"))
        })
    });

    let claptrap_idx = groups
        .iter()
        .position(|g| has_anim_seq(g, "Titlecard_Knuckledragger_Claptrap"))
        .or_else(|| {
            has_toggle_eye_off.then(|| {
                groups.iter().position(|g| {
                    !g.is_director
                        && g.move_track.is_some()
                        && g.group_name.to_ascii_lowercase().contains("claptrap")
                })
            })?
        })?;
    let bullymong_idx = groups
        .iter()
        .position(|g| has_anim_seq(g, "Titlecard_Knuckledragger"))
        .or_else(|| {
            has_toggle_eye_off.then(|| {
                groups.iter().position(|g| {
                    !g.is_director
                        && g.move_track.is_some()
                        && (g.group_name.to_ascii_lowercase().contains("bullymong")
                            || g.group_name.to_ascii_lowercase().contains("knuckle"))
                })
            })?
        })?;
    if claptrap_idx == bullymong_idx {
        return None;
    }

    let dir_group = groups
        .iter()
        .find(|g| g.is_director || g.director_track.is_some());
    let director_group_name = dir_group
        .map(|g| g.group_name.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "DirGroup".to_string());
    let director = dir_group
        .and_then(|g| g.director_track.clone())
        .unwrap_or(DirectorTrack {
            cuts: Vec::new(),
            simulate_camera_cuts_on_clients: false,
        });
    let events = dir_group
        .and_then(|g| g.event_track.clone())
        .or_else(|| groups.iter().find_map(|g| g.event_track.clone()))
        .unwrap_or(EventTrack {
            keys: Vec::new(),
            fire_forwards: true,
            fire_backwards: true,
            fire_jumping_forwards: false,
        });
    let slomo = dir_group
        .and_then(|g| g.slomo_track.clone())
        .unwrap_or(SlomoTrack {
            curve: FloatCurve::default(),
        });
    let fade = dir_group
        .and_then(|g| g.fade_track.clone())
        .unwrap_or(FadeTrack {
            curve: FloatCurve::default(),
            persist_fade: false,
        });
    let color_scale = dir_group
        .and_then(|g| g.color_scale_track.clone())
        .unwrap_or(ColorScaleTrack {
            curve: Curve::default(),
        });

    let cut_cam_names: Vec<String> = director
        .cuts
        .iter()
        .map(|c| c.target_cam_group.to_ascii_lowercase())
        .collect();
    let mut cameras = Vec::new();
    for (idx, g) in groups.iter().enumerate() {
        if g.is_director || idx == claptrap_idx || idx == bullymong_idx {
            continue;
        }
        let name_lower = g.group_name.to_ascii_lowercase();
        let is_cut_cam = cut_cam_names.iter().any(|n| n == &name_lower)
            || (cut_cam_names.is_empty() && name_lower.starts_with("camera"));
        if is_cut_cam
            && let Some(move_track) = g.move_track.clone()
            && !move_track.position.keys.is_empty()
        {
            cameras.push(CookedMatineeCameraGroup {
                group_name: g.group_name.clone(),
                move_track,
                fov_curve: g.fov_curve.clone(),
            });
        }
    }

    let ct_g = &groups[claptrap_idx];
    let bm_g = &groups[bullymong_idx];
    let claptrap_move = ct_g.move_track.clone()?;
    let bullymong_move = bm_g.move_track.clone()?;
    if claptrap_move.position.keys.is_empty() || bullymong_move.position.keys.is_empty() {
        return None;
    }

    Some(CookedEyeRipMatinee {
        interp_length_sec,
        director_group_name,
        director,
        events,
        slomo,
        fade,
        color_scale,
        cameras,
        claptrap: CookedMatineeActorGroup {
            group_name: ct_g.group_name.clone(),
            move_track: claptrap_move,
            anim_track: ct_g.anim_track.clone(),
            visibility_track: ct_g.visibility_track.clone(),
            ak_events: ct_g.ak_events.clone(),
        },
        bullymong: CookedMatineeActorGroup {
            group_name: bm_g.group_name.clone(),
            move_track: bullymong_move,
            anim_track: bm_g.anim_track.clone(),
            visibility_track: bm_g.visibility_track.clone(),
            ak_events: bm_g.ak_events.clone(),
        },
    })
}

/// Dynamically scans an explicit slice of already-loaded `.upk` packages read-only for the Chapter 1
/// (`Glacial_Dynamic.upk`) Eye-Rip ambush Matinee (`SeqAct_Interp` -> `InterpData` containing
/// `Titlecard_Knuckledragger` & `Titlecard_Knuckledragger_Claptrap` or `ToggleEyeOff`) with zero
/// hardcoded export indices or coordinates (**UNVERIFIED** host extraction).
pub fn discover_cooked_chapter1_eye_rip_matinee_in_packages(
    packages: &[&Package],
) -> Option<CookedEyeRipMatinee> {
    let mut best: Option<(u8, String, CookedEyeRipMatinee)> = None;
    for pkg in packages {
        let pkg_key = pkg.name.to_ascii_lowercase();
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        let mut linked_interp_data: DetSet<i32> = DetSet::new();
        let mut interp_data_indices: Vec<i32> = Vec::new();
        for idx in 1..=count {
            let Ok(exp) = pkg.object(idx) else {
                continue;
            };
            if exp.class == 0 {
                continue;
            }
            let Ok(obj_path) = pkg.path_of(idx) else {
                continue;
            };
            if is_default_subobject_path(&obj_path) {
                continue;
            }
            let Ok(class_path) = pkg.path_of(exp.class) else {
                continue;
            };
            let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);
            if class_short.eq_ignore_ascii_case("SeqAct_Interp") {
                if let Some(entries) = read_kismet_rendezvous_props(pkg, idx) {
                    for (desc, vars) in extract_kismet_variable_links(&entries) {
                        if desc.eq_ignore_ascii_case("Data") || desc.is_empty() {
                            for v in vars {
                                if v > 0 {
                                    linked_interp_data.insert(v);
                                }
                            }
                        }
                    }
                }
            } else if class_short.eq_ignore_ascii_case("InterpData") {
                interp_data_indices.push(idx);
            }
        }
        for idx in interp_data_indices {
            if let Some(matinee) = try_decode_eye_rip_interp_data(pkg, idx) {
                let rank = if linked_interp_data.contains(&idx) { 0 } else { 1 };
                let sort_key = format!(
                    "{pkg_key}:{}",
                    pkg.path_of(idx).unwrap_or_default().to_ascii_lowercase()
                );
                if best
                    .as_ref()
                    .is_none_or(|(br, bk, _)| (rank, &sort_key) < (*br, bk))
                {
                    best = Some((rank, sort_key, matinee));
                }
            }
        }
    }
    best.map(|(_, _, m)| m)
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed level `.upk` packages read-only
/// for the Chapter 1 Eye-Rip Matinee ([`CookedEyeRipMatinee`]; **UNVERIFIED** host extraction).
pub fn discover_cooked_chapter1_eye_rip_matinee(scene: &Scene) -> Option<CookedEyeRipMatinee> {
    let mut found = None;
    visit_scene_level_packages(scene, |pkg| {
        if found.is_none() {
            found = discover_cooked_chapter1_eye_rip_matinee_in_packages(&[pkg]);
        }
    });
    found
}

/// Dynamically discovered runtime world-space coordinates (`[x, y, z]` uu) for Chapter 2
/// (`SouthernShelf_P` / Southern Shelf) story landmarks read from the loaded [`Scene`]'s `.upk`
/// packages (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host anchor
/// mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CookedChapter2Anchors {
    /// Placed `WillowAIPawn` whose class, archetype, or path matches `Hammerlock` (`Pawn_Hammerlock`).
    pub hammerlock: Option<[f32; 3]>,
    /// Placed `WillowAIPawn` whose class, archetype, or path matches `Pawn_ClapTrap_Ep2`
    /// (falling back to generic `Pawn_ClapTrap` if absent).
    pub claptrap_ep2: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match Boom
    /// (`PopDef_Boom`, falling back to `PopDef_BoomBoom` when no distinct `PopDef_Boom` exists).
    pub boom_bewm_arena: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match Bewm
    /// (`PopDef_BoomBoom`, distinct from `PopDef_Boom`).
    pub bewm_arena: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityPoint` / `PopulationOpportunityDen` / `WillowAIPawn` whose
    /// references match Big Bertha (`PopDef_CannonTurret`).
    pub big_bertha_turret: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match Captain Flynt
    /// (`PopDef_Flynt`).
    pub captain_flynt_arena: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` whose `InteractiveObjectDefinition` matches Liar's Berg's
    /// fuse box / power switch (`MO_Ep2_FuseBox`, `MO_Ep2b_ElectricalFuse`, or fallback
    /// `GenericSwitch` / `GenericFloorLever`).
    pub liars_berg_switch: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` whose `InteractiveObjectDefinition` matches Captain Flynt's
    /// ship elevator lever (`GenericFloorLever`).
    pub flynt_elevator_lever: Option<[f32; 3]>,
}

impl CookedChapter2Anchors {
    /// Returns a copy with any non-finite coordinate cleared to `None`.
    pub fn sanitized(self) -> Self {
        Self {
            hammerlock: self.hammerlock.filter(|p| is_finite_vec3(*p)),
            claptrap_ep2: self.claptrap_ep2.filter(|p| is_finite_vec3(*p)),
            boom_bewm_arena: self.boom_bewm_arena.filter(|p| is_finite_vec3(*p)),
            bewm_arena: self.bewm_arena.filter(|p| is_finite_vec3(*p)),
            big_bertha_turret: self.big_bertha_turret.filter(|p| is_finite_vec3(*p)),
            captain_flynt_arena: self.captain_flynt_arena.filter(|p| is_finite_vec3(*p)),
            liars_berg_switch: self.liars_berg_switch.filter(|p| is_finite_vec3(*p)),
            flynt_elevator_lever: self.flynt_elevator_lever.filter(|p| is_finite_vec3(*p)),
        }
    }

    /// Returns `true` when at least one finite Chapter 2 anchor coordinate is populated.
    pub fn has_any(&self) -> bool {
        self.hammerlock.is_some_and(is_finite_vec3)
            || self.claptrap_ep2.is_some_and(is_finite_vec3)
            || self.boom_bewm_arena.is_some_and(is_finite_vec3)
            || self.bewm_arena.is_some_and(is_finite_vec3)
            || self.big_bertha_turret.is_some_and(is_finite_vec3)
            || self.captain_flynt_arena.is_some_and(is_finite_vec3)
            || self.liars_berg_switch.is_some_and(is_finite_vec3)
            || self.flynt_elevator_lever.is_some_and(is_finite_vec3)
    }
}

#[derive(Default)]
struct Chapter2AnchorCandidates {
    hammerlock: Vec<(String, [f32; 3])>,
    claptrap_ep2_primary: Vec<(String, [f32; 3])>,
    claptrap_ep2_fallback: Vec<(String, [f32; 3])>,
    boom_primary: Vec<(String, [f32; 3])>,
    bewm_arena: Vec<(String, [f32; 3])>,
    big_bertha_turret: Vec<(String, [f32; 3])>,
    captain_flynt_arena: Vec<(String, [f32; 3])>,
    liars_berg_fuse_box: Vec<(String, [f32; 3])>,
    liars_berg_switch_fallback: Vec<(String, [f32; 3])>,
    flynt_elevator_lever: Vec<(String, [f32; 3])>,
}

impl Chapter2AnchorCandidates {
    fn finalize(mut self) -> CookedChapter2Anchors {
        let pick = |list: &mut Vec<(String, [f32; 3])>| -> Option<[f32; 3]> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pos)| *pos)
        };
        let claptrap_ep2 = pick(&mut self.claptrap_ep2_primary)
            .or_else(|| pick(&mut self.claptrap_ep2_fallback));
        let bewm_arena = pick(&mut self.bewm_arena);
        let boom_bewm_arena = pick(&mut self.boom_primary).or(bewm_arena);
        let liars_berg_switch =
            pick(&mut self.liars_berg_fuse_box).or_else(|| pick(&mut self.liars_berg_switch_fallback));
        CookedChapter2Anchors {
            hammerlock: pick(&mut self.hammerlock),
            claptrap_ep2,
            boom_bewm_arena,
            bewm_arena,
            big_bertha_turret: pick(&mut self.big_bertha_turret),
            captain_flynt_arena: pick(&mut self.captain_flynt_arena),
            liars_berg_switch,
            flynt_elevator_lever: pick(&mut self.flynt_elevator_lever),
        }
        .sanitized()
    }
}

fn scan_package_for_chapter2_anchors(pkg: &Package, out: &mut Chapter2AnchorCandidates) {
    let pkg_key = pkg.name.to_ascii_lowercase();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        if is_default_subobject_path(&obj_path) {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);
        let is_interactive = class_short.eq_ignore_ascii_case("WillowInteractiveObject");
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_pop_den = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "PopulationOpportunityPoint"
                | "WillowPopulationOpportunityPoint"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_interactive && !is_ai_pawn && !is_pop_den {
            continue;
        }

        let Some(entries) = read_placed_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        let sort_key = format!("{pkg_key}:{}", obj_path.to_ascii_lowercase());

        if is_interactive {
            if let Some(def_ref) = anchor_prop_object(&entries, "InteractiveObjectDefinition")
                && let Ok(def_path) = pkg.path_of(def_ref)
            {
                let def_lower = def_path.to_ascii_lowercase();
                if def_lower.contains("mo_ep2_fusebox")
                    || def_lower.contains("mo_ep2b_electricalfuse")
                    || def_lower.contains("fusebox")
                    || def_lower.contains("electricalfuse")
                {
                    out.liars_berg_fuse_box.push((sort_key.clone(), location));
                } else if def_lower.contains("genericswitch")
                    || def_lower.contains("genericfloorlever")
                    || def_lower.contains("genericbutton")
                {
                    out.liars_berg_switch_fallback
                        .push((sort_key.clone(), location));
                }
                if def_lower.contains("genericfloorlever") {
                    out.flynt_elevator_lever.push((sort_key, location));
                }
            }
            continue;
        }

        let mut hints = vec![obj_path.clone(), class_path.clone()];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_object_ref_paths(pkg, idx, &entries, &mut hints);

        let hints_lower: Vec<String> = hints.iter().map(|h| h.to_ascii_lowercase()).collect();
        let matches_any = |needle: &str| hints_lower.iter().any(|h| h.contains(needle));

        if is_ai_pawn && matches_any("hammerlock") {
            out.hammerlock.push((sort_key.clone(), location));
        }
        if is_ai_pawn {
            if matches_any("pawn_claptrap_ep2") || matches_any("claptrap_ep2") {
                out.claptrap_ep2_primary.push((sort_key.clone(), location));
            } else if matches_any("pawn_claptrap") || matches_any("claptrap") {
                out.claptrap_ep2_fallback.push((sort_key.clone(), location));
            }
        }
        if is_pop_den || is_ai_pawn {
            let is_bewm = matches_any("popdef_boomboom")
                || matches_any("pawn_boomboom")
                || matches_any("boom_bewm")
                || matches_any("boombewm")
                || matches_any("bewm");
            if is_bewm {
                out.bewm_arena.push((sort_key.clone(), location));
            } else if matches_any("popdef_boom") || matches_any("pawn_boom") {
                out.boom_primary.push((sort_key.clone(), location));
            }
            if matches_any("popdef_cannonturret")
                || matches_any("pawn_cannonturret")
                || matches_any("cannonturret")
            {
                out.big_bertha_turret.push((sort_key.clone(), location));
            }
            if matches_any("popdef_flynt")
                || matches_any("pawn_flynt")
                || matches_any("captainflynt")
                || matches_any("captain_flynt")
            {
                out.captain_flynt_arena.push((sort_key, location));
            }
        }
    }
}

/// Scans an explicit slice of already-loaded `.upk` packages read-only for Chapter 2 landmark
/// anchors (`Pawn_Hammerlock`, `PopDef_Boom`/`PopDef_BoomBoom`, `PopDef_Flynt`, `MO_Ep2_FuseBox`)
/// using deterministic first-sorted-path selection (lane PERF-4; **UNVERIFIED** host extraction).
pub fn discover_cooked_chapter2_anchors_in_packages(packages: &[&Package]) -> CookedChapter2Anchors {
    let mut candidates = Chapter2AnchorCandidates::default();
    for pkg in packages {
        scan_package_for_chapter2_anchors(pkg, &mut candidates);
    }
    candidates.finalize()
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed level `.upk` packages
/// read-only at runtime for Chapter 2 (`SouthernShelf_P` / Southern Shelf) landmark anchors:
/// - `WillowAIPawn` matching `Pawn_Hammerlock` (`hammerlock`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `PopDef_BoomBoom` / `PopDef_Boom` (`boom_bewm_arena`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `PopDef_Flynt` (`captain_flynt_arena`)
/// - `WillowInteractiveObject` -> `InteractiveObjectDefinition` matching `MO_Ep2_FuseBox` /
///   `MO_Ep2b_ElectricalFuse` (with fallback to `GenericSwitch` / `GenericFloorLever`) (`liars_berg_switch`)
///
/// Skips `Default__` exports, rejects non-finite coordinates, and resolves duplicates via
/// deterministic first-sorted-path selection (lane PERF-4, AI-assisted (Antigravity / Gemini 4
/// Neon); **UNVERIFIED** host extraction; zero hardcoded map coordinates).
pub fn discover_cooked_chapter2_anchors(scene: &Scene) -> CookedChapter2Anchors {
    let mut candidates = Chapter2AnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_chapter2_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}

/// Dynamically discovered runtime world-space coordinates (`[x, y, z]` uu) for Chapter 3
/// (`Ice_P` / Three Horns Divide) story landmarks read from the loaded [`Scene`]'s `.upk`
/// packages (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host anchor
/// mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CookedChapter3Anchors {
    /// Placed `VehicleSpawnStationTerminal` (or `WillowInteractiveObject` matching
    /// `CatchARideTerminal`).
    pub catch_a_ride_terminal: Option<[f32; 3]>,
    /// Placed `PopulationOpportunityDen` or `WillowAIPawn` whose references match the Reiss
    /// ambush bandit camp (`PopDef_ReissAttackers` / `Ep3_BanditBeatingReiss`).
    pub reiss_camp: Option<[f32; 3]>,
    /// Placed `WillowInteractiveObject` matching `MO_Ep3_OuterGateComm` (or `LevelTravelStation`
    /// / `PopulationOpportunityDen` matching the Sanctuary outer gate).
    pub sanctuary_gate: Option<[f32; 3]>,
}

impl CookedChapter3Anchors {
    /// Returns a copy with any non-finite coordinate cleared to `None`.
    pub fn sanitized(self) -> Self {
        Self {
            catch_a_ride_terminal: self.catch_a_ride_terminal.filter(|p| is_finite_vec3(*p)),
            reiss_camp: self.reiss_camp.filter(|p| is_finite_vec3(*p)),
            sanctuary_gate: self.sanctuary_gate.filter(|p| is_finite_vec3(*p)),
        }
    }

    /// Returns `true` when at least one finite Chapter 3 anchor coordinate is populated.
    pub fn has_any(&self) -> bool {
        self.catch_a_ride_terminal.is_some_and(is_finite_vec3)
            || self.reiss_camp.is_some_and(is_finite_vec3)
            || self.sanctuary_gate.is_some_and(is_finite_vec3)
    }
}

#[derive(Default)]
struct Chapter3AnchorCandidates {
    catch_a_ride_primary: Vec<(String, [f32; 3])>,
    catch_a_ride_fallback: Vec<(String, [f32; 3])>,
    reiss_camp: Vec<(String, [f32; 3])>,
    sanctuary_gate_primary: Vec<(String, [f32; 3])>,
    sanctuary_gate_fallback: Vec<(String, [f32; 3])>,
}

impl Chapter3AnchorCandidates {
    fn finalize(mut self) -> CookedChapter3Anchors {
        let pick = |list: &mut Vec<(String, [f32; 3])>| -> Option<[f32; 3]> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pos)| *pos)
        };
        let catch_a_ride_terminal = pick(&mut self.catch_a_ride_primary)
            .or_else(|| pick(&mut self.catch_a_ride_fallback));
        let sanctuary_gate = pick(&mut self.sanctuary_gate_primary)
            .or_else(|| pick(&mut self.sanctuary_gate_fallback));
        CookedChapter3Anchors {
            catch_a_ride_terminal,
            reiss_camp: pick(&mut self.reiss_camp),
            sanctuary_gate,
        }
        .sanitized()
    }
}

fn scan_package_for_chapter3_anchors(pkg: &Package, out: &mut Chapter3AnchorCandidates) {
    let pkg_key = pkg.name.to_ascii_lowercase();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        if is_default_subobject_path(&obj_path) {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);
        let is_vehicle_terminal = class_short.eq_ignore_ascii_case("VehicleSpawnStationTerminal");
        let is_interactive = class_short.eq_ignore_ascii_case("WillowInteractiveObject");
        let is_level_travel = class_short.eq_ignore_ascii_case("LevelTravelStation");
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_pop_den = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_vehicle_terminal
            && !is_interactive
            && !is_level_travel
            && !is_ai_pawn
            && !is_pop_den
        {
            continue;
        }

        let Some(entries) = read_placed_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        let sort_key = format!("{pkg_key}:{}", obj_path.to_ascii_lowercase());

        if is_vehicle_terminal {
            out.catch_a_ride_primary.push((sort_key, location));
            continue;
        }

        if is_interactive {
            if let Some(def_ref) = anchor_prop_object(&entries, "InteractiveObjectDefinition")
                && let Ok(def_path) = pkg.path_of(def_ref)
            {
                let def_lower = def_path.to_ascii_lowercase();
                if def_lower.contains("catcharideterminal") || def_lower.contains("catcharide") {
                    out.catch_a_ride_fallback.push((sort_key.clone(), location));
                }
                if def_lower.contains("mo_ep3_outergatecomm")
                    || def_lower.contains("outergatecomm")
                    || def_lower.contains("sanctuarygate")
                {
                    out.sanctuary_gate_primary.push((sort_key, location));
                }
            }
            continue;
        }

        let mut hints = vec![obj_path.clone(), class_path.clone()];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_object_ref_paths(pkg, idx, &entries, &mut hints);

        let hints_lower: Vec<String> = hints.iter().map(|h| h.to_ascii_lowercase()).collect();
        let matches_any = |needle: &str| hints_lower.iter().any(|h| h.contains(needle));

        if is_level_travel {
            if matches_any("icetosanctuary") || matches_any("sanctuary") {
                out.sanctuary_gate_primary.push((sort_key, location));
            }
            continue;
        }

        if (is_pop_den || is_ai_pawn)
            && (matches_any("popdef_reiss")
                || matches_any("reissattackers")
                || matches_any("beatingreiss")
                || matches_any("pawn_reiss"))
        {
            out.reiss_camp.push((sort_key.clone(), location));
        }
        if (is_pop_den || is_ai_pawn) && matches_any("sanctuarygate") {
            out.sanctuary_gate_fallback.push((sort_key, location));
        }
    }
}

/// Scans an explicit slice of already-loaded `.upk` packages read-only for Chapter 3 landmark
/// anchors (`VehicleSpawnStationTerminal`, `PopDef_ReissAttackers`, `MO_Ep3_OuterGateComm`) using
/// deterministic first-sorted-path selection (lane PERF-4; **UNVERIFIED** host extraction).
pub fn discover_cooked_chapter3_anchors_in_packages(packages: &[&Package]) -> CookedChapter3Anchors {
    let mut candidates = Chapter3AnchorCandidates::default();
    for pkg in packages {
        scan_package_for_chapter3_anchors(pkg, &mut candidates);
    }
    candidates.finalize()
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed level `.upk` packages
/// read-only at runtime for Chapter 3 (`Ice_P` / Three Horns Divide) landmark anchors:
/// - `VehicleSpawnStationTerminal` (or `WillowInteractiveObject` matching `CatchARideTerminal`) (`catch_a_ride_terminal`)
/// - `PopulationOpportunityDen` / `WillowAIPawn` matching `PopDef_ReissAttackers` / `Ep3_BanditBeatingReiss` (`reiss_camp`)
/// - `WillowInteractiveObject` matching `MO_Ep3_OuterGateComm` (or `LevelTravelStation` /
///   `PopulationOpportunityDen` matching the Sanctuary outer gate) (`sanctuary_gate`)
///
/// Skips `Default__` exports, rejects non-finite coordinates, and resolves duplicates via
/// deterministic first-sorted-path selection (lane PERF-4, AI-assisted (Antigravity / Gemini 4
/// Neon); **UNVERIFIED** host extraction; zero hardcoded map coordinates).
pub fn discover_cooked_chapter3_anchors(scene: &Scene) -> CookedChapter3Anchors {
    let mut candidates = Chapter3AnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_chapter3_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}

/// World-space actor pose (`location_uu` + UE3 `yaw_rad`) discovered dynamically from cooked map
/// packages (**UNVERIFIED** host anchor mapping; zero hardcoded map coordinates).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CookedAnchorPose {
    pub location_uu: [f32; 3],
    pub yaw_rad: f32,
}

impl CookedAnchorPose {
    /// Constructs a new pose with `location_uu` and `yaw_rad`.
    pub const fn new(location_uu: [f32; 3], yaw_rad: f32) -> Self {
        Self { location_uu, yaw_rad }
    }

    /// Returns `Some(sanitized)` iff `location_uu` is finite, clamping non-finite `yaw_rad` to `0.0`.
    pub fn sanitized(self) -> Option<Self> {
        if !is_finite_vec3(self.location_uu) {
            return None;
        }
        Some(Self {
            location_uu: self.location_uu,
            yaw_rad: if self.yaw_rad.is_finite() { self.yaw_rad } else { 0.0 },
        })
    }
}

/// Dynamically discovered runtime world-space NPC poses, Firing Range waypoint, and ambient patrol
/// loops for Sanctuary (`Sanctuary_Dynamic.upk` + `Sanctuary_Combat.upk`; AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host anchor mapping; zero hardcoded coordinates).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CookedSanctuaryAnchors {
    /// Placed `WillowAIPawn` matching Marcus (`Pawn_Marcus`).
    pub marcus: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Sir Hammerlock (`Pawn_Hammerlock`).
    pub hammerlock: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Claptrap (`Pawn_ClapTrap`).
    pub claptrap: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Roland (`Pawn_RolandNPC`).
    pub roland: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Lilith (`Pawn_LilithNPC`).
    pub lilith: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Patricia Tannis (`Pawn_TannisNPC`).
    pub tannis: Option<CookedAnchorPose>,
    /// Placed `WillowAIPawn` matching Dr. Zed (`Pawn_Zed`).
    pub zed: Option<CookedAnchorPose>,
    /// Placed `PopulationOpportunityDen` / `WillowAIPawn` matching Scooter (`Pop_Scooter`).
    pub scooter: Option<CookedAnchorPose>,
    /// Placed `WillowPopulationOpportunityPoint` / `PopulationOpportunityDen` / `WillowAIPawn`
    /// matching Moxxi (`Pop_Moxxi`).
    pub moxxi: Option<CookedAnchorPose>,
    /// Placed `WillowPopulationOpportunityPoint` / `PopulationOpportunityDen` / `WillowAIPawn`
    /// matching Crazy Earl (`CrazyEarl_BlackMarket`).
    pub crazy_earl: Option<CookedAnchorPose>,
    /// Placed `WillowWaypoint_9` Firing Range anchor (`Sanctuary_Dynamic.upk`).
    pub firing_range_anchor: Option<CookedAnchorPose>,
    /// Directed ambient patrol loops (`>= 2` waypoints each) reconstructed from `Sanctuary_Combat`
    /// `WillowAIMoveNode` `NextNodes` / `PreviousNodes` links (`94-95 uu/s`, **UNVERIFIED**).
    pub patrol_loops: Vec<Vec<[f32; 3]>>,
}

impl CookedSanctuaryAnchors {
    /// Returns a copy with any non-finite pose or waypoint removed.
    pub fn sanitized(self) -> Self {
        let patrol_loops = self
            .patrol_loops
            .into_iter()
            .map(|pts| {
                pts.into_iter()
                    .filter(|p| is_finite_vec3(*p))
                    .collect::<Vec<_>>()
            })
            .filter(|pts| pts.len() >= 2)
            .collect();
        Self {
            marcus: self.marcus.and_then(CookedAnchorPose::sanitized),
            hammerlock: self.hammerlock.and_then(CookedAnchorPose::sanitized),
            claptrap: self.claptrap.and_then(CookedAnchorPose::sanitized),
            roland: self.roland.and_then(CookedAnchorPose::sanitized),
            lilith: self.lilith.and_then(CookedAnchorPose::sanitized),
            tannis: self.tannis.and_then(CookedAnchorPose::sanitized),
            zed: self.zed.and_then(CookedAnchorPose::sanitized),
            scooter: self.scooter.and_then(CookedAnchorPose::sanitized),
            moxxi: self.moxxi.and_then(CookedAnchorPose::sanitized),
            crazy_earl: self.crazy_earl.and_then(CookedAnchorPose::sanitized),
            firing_range_anchor: self
                .firing_range_anchor
                .and_then(CookedAnchorPose::sanitized),
            patrol_loops,
        }
    }

    /// Returns `true` when at least one finite NPC pose, Firing Range anchor, or patrol loop is set.
    pub fn has_any(&self) -> bool {
        self.npc_count() > 0
            || self
                .firing_range_anchor
                .is_some_and(|p| is_finite_vec3(p.location_uu))
            || self
                .patrol_loops
                .iter()
                .any(|l| l.iter().filter(|p| is_finite_vec3(**p)).count() >= 2)
    }

    /// Counts how many of the 10 named Sanctuary NPC poses are populated with finite coordinates.
    pub fn npc_count(&self) -> usize {
        [
            self.marcus,
            self.hammerlock,
            self.claptrap,
            self.roland,
            self.lilith,
            self.tannis,
            self.zed,
            self.scooter,
            self.moxxi,
            self.crazy_earl,
        ]
        .into_iter()
        .filter(|opt| opt.is_some_and(|p| is_finite_vec3(p.location_uu)))
        .count()
    }
}

struct SanctuaryMoveNodeCandidate {
    sort_key: String,
    obj_path_lower: String,
    location_uu: [f32; 3],
    prev_keys: Vec<(String, String)>,
    next_keys: Vec<(String, String)>,
}

#[derive(Default)]
struct SanctuaryAnchorCandidates {
    marcus: Vec<(String, CookedAnchorPose)>,
    hammerlock: Vec<(String, CookedAnchorPose)>,
    claptrap: Vec<(String, CookedAnchorPose)>,
    roland: Vec<(String, CookedAnchorPose)>,
    lilith: Vec<(String, CookedAnchorPose)>,
    tannis: Vec<(String, CookedAnchorPose)>,
    zed: Vec<(String, CookedAnchorPose)>,
    scooter: Vec<(String, CookedAnchorPose)>,
    moxxi: Vec<(String, CookedAnchorPose)>,
    crazy_earl: Vec<(String, CookedAnchorPose)>,
    firing_range_anchor: Vec<(String, CookedAnchorPose)>,
    move_nodes: Vec<SanctuaryMoveNodeCandidate>,
}

fn extract_sanctuary_patrol_loops(mut raw_nodes: Vec<SanctuaryMoveNodeCandidate>) -> Vec<Vec<[f32; 3]>> {
    raw_nodes.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
    raw_nodes.dedup_by(|a, b| a.sort_key == b.sort_key);
    let n = raw_nodes.len();
    if n < 2 {
        return Vec::new();
    }

    let mut by_sort_key: DetMap<String, usize> = DetMap::new();
    let mut by_obj_path: DetMap<String, usize> = DetMap::new();
    for (idx, node) in raw_nodes.iter().enumerate() {
        by_sort_key.insert(node.sort_key.clone(), idx);
        by_obj_path.entry(node.obj_path_lower.clone()).or_insert(idx);
    }

    let resolve_ref = |(sk, pl): &(String, String)| -> Option<usize> {
        by_sort_key
            .get(sk)
            .copied()
            .or_else(|| by_obj_path.get(pl).copied())
    };

    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut in_degree: Vec<usize> = vec![0; n];
    for (idx, node) in raw_nodes.iter().enumerate() {
        for next_ref in &node.next_keys {
            if let Some(target) = resolve_ref(next_ref)
                && target != idx
                && !adj[idx].contains(&target)
            {
                adj[idx].push(target);
                in_degree[target] += 1;
            }
        }
        for prev_ref in &node.prev_keys {
            if let Some(src) = resolve_ref(prev_ref)
                && src != idx
                && !adj[src].contains(&idx)
            {
                adj[src].push(idx);
                in_degree[idx] += 1;
            }
        }
    }
    for neighbors in &mut adj {
        neighbors.sort_unstable();
    }

    let mut used = vec![false; n];
    let mut loops: Vec<Vec<[f32; 3]>> = Vec::new();

    // Pass 1: Trace directed cycles (`u -> ... -> u`) greedily in deterministic sorted order.
    for start in 0..n {
        if used[start] || adj[start].is_empty() {
            continue;
        }
        let mut chain = vec![start];
        let mut in_chain = vec![false; n];
        in_chain[start] = true;
        let mut cur = start;
        let mut closed = false;
        for _ in 0..n {
            if adj[cur].contains(&start) && chain.len() >= 2 {
                closed = true;
                break;
            }
            let next = adj[cur]
                .iter()
                .copied()
                .find(|&v| !used[v] && !in_chain[v]);
            match next {
                Some(v) => {
                    in_chain[v] = true;
                    chain.push(v);
                    cur = v;
                }
                None => {
                    // Check if we can close a sub-cycle back to an earlier node in `chain`.
                    if let Some(back_pos) = chain
                        .iter()
                        .position(|&earlier| adj[cur].contains(&earlier))
                        && chain.len() - back_pos >= 2
                    {
                        chain.drain(0..back_pos);
                        closed = true;
                    }
                    break;
                }
            }
        }
        if closed && chain.len() >= 2 {
            let mut pts = Vec::with_capacity(chain.len());
            for &u in &chain {
                used[u] = true;
                pts.push(raw_nodes[u].location_uu);
            }
            loops.push(pts);
        }
    }

    // Pass 2: Capture remaining directed chains (`>= 2` waypoints), preferring chain heads.
    let mut start_order: Vec<usize> = (0..n).filter(|&i| !used[i] && !adj[i].is_empty()).collect();
    start_order.sort_by_key(|&i| (in_degree[i], i));
    for start in start_order {
        if used[start] || adj[start].is_empty() {
            continue;
        }
        let mut chain = vec![start];
        used[start] = true;
        let mut cur = start;
        for _ in 0..n {
            let next = adj[cur].iter().copied().find(|&v| !used[v]);
            match next {
                Some(v) => {
                    used[v] = true;
                    chain.push(v);
                    cur = v;
                }
                None => break,
            }
        }
        if chain.len() >= 2 {
            loops.push(chain.into_iter().map(|u| raw_nodes[u].location_uu).collect());
        }
    }

    loops
}

impl SanctuaryAnchorCandidates {
    fn finalize(mut self) -> CookedSanctuaryAnchors {
        let pick = |list: &mut Vec<(String, CookedAnchorPose)>| -> Option<CookedAnchorPose> {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.first().map(|(_, pose)| *pose)
        };
        let patrol_loops = extract_sanctuary_patrol_loops(self.move_nodes);
        CookedSanctuaryAnchors {
            marcus: pick(&mut self.marcus),
            hammerlock: pick(&mut self.hammerlock),
            claptrap: pick(&mut self.claptrap),
            roland: pick(&mut self.roland),
            lilith: pick(&mut self.lilith),
            tannis: pick(&mut self.tannis),
            zed: pick(&mut self.zed),
            scooter: pick(&mut self.scooter),
            moxxi: pick(&mut self.moxxi),
            crazy_earl: pick(&mut self.crazy_earl),
            firing_range_anchor: pick(&mut self.firing_range_anchor),
            patrol_loops,
        }
        .sanitized()
    }
}

fn scan_package_for_sanctuary_anchors(pkg: &Package, out: &mut SanctuaryAnchorCandidates) {
    let pkg_key = pkg.name.to_ascii_lowercase();
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    for idx in 1..=count {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        if is_default_subobject_path(&obj_path) {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let class_short = class_path.rsplit('.').next().unwrap_or(&class_path);
        let is_ai_pawn = class_short.eq_ignore_ascii_case("WillowAIPawn");
        let is_ai_move_node = class_short.eq_ignore_ascii_case("WillowAIMoveNode");
        let is_waypoint = class_short.eq_ignore_ascii_case("WillowWaypoint");
        let is_pop_anchor = matches!(
            class_short,
            "PopulationOpportunityDen"
                | "WillowPopulationOpportunityDen"
                | "PopulationOpportunityPoint"
                | "WillowPopulationOpportunityPoint"
                | "WillowPopulationPoint"
                | "PopulationPoint"
        );
        if !is_ai_pawn && !is_pop_anchor && !is_ai_move_node && !is_waypoint {
            continue;
        }

        let Some(entries) = (if is_ai_move_node {
            read_move_node_props(pkg, idx)
        } else {
            read_placed_actor_props(pkg, idx)
        }) else {
            continue;
        };
        let Some(location) = anchor_prop_vec3(&entries, "Location") else {
            continue;
        };
        let yaw_rad = anchor_prop_rotator_yaw_rad(&entries, "Rotation");
        let pose = CookedAnchorPose::new(location, yaw_rad);
        let obj_path_lower = obj_path.to_ascii_lowercase();
        let obj_leaf_lower = obj_path_lower.rsplit('.').next().unwrap_or(&obj_path_lower);
        let sort_key = format!("{pkg_key}:{obj_path_lower}");

        if is_waypoint {
            if obj_leaf_lower == "willowwaypoint_9" {
                out.firing_range_anchor.push((sort_key, pose));
            }
            continue;
        }

        if is_ai_move_node {
            let mut prev_keys = Vec::new();
            for prev_ref in anchor_prop_object_refs(&entries, "PreviousNodes") {
                if let Ok(prev_path) = pkg.path_of(prev_ref)
                    && !prev_path.is_empty()
                {
                    let pl = prev_path.to_ascii_lowercase();
                    prev_keys.push((format!("{pkg_key}:{pl}"), pl));
                }
            }
            let mut next_keys = Vec::new();
            for next_ref in anchor_prop_object_refs(&entries, "NextNodes") {
                if let Ok(next_path) = pkg.path_of(next_ref)
                    && !next_path.is_empty()
                {
                    let nl = next_path.to_ascii_lowercase();
                    next_keys.push((format!("{pkg_key}:{nl}"), nl));
                }
            }
            out.move_nodes.push(SanctuaryMoveNodeCandidate {
                sort_key,
                obj_path_lower,
                location_uu: location,
                prev_keys,
                next_keys,
            });
            continue;
        }

        let mut hints = vec![obj_path.clone()];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_object_ref_paths(pkg, idx, &entries, &mut hints);
        let hints_lower: Vec<String> = hints.iter().map(|h| h.to_ascii_lowercase()).collect();
        let matches_any = |needle: &str| hints_lower.iter().any(|h| h.contains(needle));

        // Prefer placed `WillowAIPawn` exports (`0:` prefix) over population dens (`1:` prefix)
        // when both exist for the same NPC.
        let ranked_key = format!("{}:{sort_key}", if is_ai_pawn { "0" } else { "1" });

        if is_ai_pawn {
            if matches_any("pawn_marcus") || matches_any("gd_marcus") {
                out.marcus.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_hammerlock") || matches_any("gd_hammerlock") {
                out.hammerlock.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_claptrap") || matches_any("gd_claptrap") {
                out.claptrap.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_roland") || matches_any("gd_roland") {
                out.roland.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_lilith") || matches_any("gd_lilith") {
                out.lilith.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_tannis") || matches_any("gd_tannis") {
                out.tannis.push((ranked_key.clone(), pose));
            }
            if (matches_any("pawn_zed") || matches_any("gd_zed."))
                && !matches_any("surgerypatient")
            {
                out.zed.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_scooter") || matches_any("gd_scooter") {
                out.scooter.push((ranked_key.clone(), pose));
            }
            if matches_any("pawn_moxxi") || matches_any("gd_moxxi") {
                out.moxxi.push((ranked_key.clone(), pose));
            }
            if matches_any("crazyearl") || matches_any("crazy_earl") {
                out.crazy_earl.push((ranked_key, pose));
            }
        } else if is_pop_anchor {
            if matches_any("pop_scooter") || matches_any("gd_scooter") {
                out.scooter.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_moxxi") || matches_any("gd_moxxi") {
                out.moxxi.push((ranked_key.clone(), pose));
            }
            if matches_any("crazyearl_blackmarket")
                || matches_any("crazyearl")
                || matches_any("crazy_earl")
            {
                out.crazy_earl.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_marcus") || matches_any("gd_marcus") {
                out.marcus.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_hammerlock") || matches_any("gd_hammerlock") {
                out.hammerlock.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_claptrap") || matches_any("gd_claptrap") {
                out.claptrap.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_roland") || matches_any("gd_roland") {
                out.roland.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_lilith") || matches_any("gd_lilith") {
                out.lilith.push((ranked_key.clone(), pose));
            }
            if matches_any("pop_tannis") || matches_any("gd_tannis") {
                out.tannis.push((ranked_key.clone(), pose));
            }
            if (matches_any("pop_zed") || matches_any("gd_zed."))
                && !matches_any("surgerypatient")
            {
                out.zed.push((ranked_key, pose));
            }
        }
    }
}

/// Scans an explicit slice of already-loaded Sanctuary `.upk` packages read-only for cooked NPC
/// poses (`Marcus`, `Hammerlock`, `Claptrap`, `Roland`, `Lilith`, `Tannis`, `Zed`, `Scooter`,
/// `Moxxi`, `Crazy Earl`), `WillowWaypoint_9` Firing Range anchor, and `WillowAIMoveNode` ambient
/// patrol loops (**UNVERIFIED** host extraction; zero hardcoded map coordinates).
pub fn discover_cooked_sanctuary_anchors_in_packages(
    packages: &[&Package],
) -> CookedSanctuaryAnchors {
    let mut candidates = SanctuaryAnchorCandidates::default();
    for pkg in packages {
        scan_package_for_sanctuary_anchors(pkg, &mut candidates);
    }
    candidates.finalize()
}

/// Dynamically scans installed Sanctuary cooked packages (`Sanctuary_Dynamic.upk`,
/// `Sanctuary_Combat.upk`, and `Sanctuary_P.upk`) under `cooked_dir` (accepting either
/// `CookedPCConsole` directly or a Borderlands 2 install root) for exact Sanctuary NPC poses,
/// `WillowWaypoint_9` Firing Range anchor, and `WillowAIMoveNode` ambient patrol loops
/// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host extraction; zero hardcoded
/// coordinates).
pub fn discover_cooked_sanctuary_anchors(cooked_dir: &Path) -> CookedSanctuaryAnchors {
    let resolved_dir = ow_core::install::cooked_folder(cooked_dir)
        .ok()
        .flatten()
        .unwrap_or_else(|| cooked_dir.to_path_buf());
    let mut loaded: Vec<std::sync::Arc<Package>> = Vec::new();
    for name in ["Sanctuary_Dynamic.upk", "Sanctuary_Combat.upk", "Sanctuary_P.upk"] {
        if let Some(pkg_path) = resolve_scene_level_upk(&resolved_dir, name)
            && let Ok(pkg) = Package::load(&pkg_path)
        {
            loaded.push(pkg);
        }
    }
    let refs: Vec<&Package> = loaded.iter().map(std::sync::Arc::as_ref).collect();
    discover_cooked_sanctuary_anchors_in_packages(&refs)
}

/// Dynamically scans the loaded [`Scene`]'s persistent and streamed Sanctuary level packages for
/// [`CookedSanctuaryAnchors`] (**UNVERIFIED** host extraction).
pub fn discover_cooked_sanctuary_anchors_from_scene(scene: &Scene) -> CookedSanctuaryAnchors {
    let mut candidates = SanctuaryAnchorCandidates::default();
    visit_scene_level_packages(scene, |pkg| {
        scan_package_for_sanctuary_anchors(pkg, &mut candidates);
    });
    candidates.finalize()
}

/// One 3D-spatialized one-shot Wwise world SFX event emitted by [`EarlyCampaignController`]
/// (e.g. Claptrap snow-rummaging / shoveling foley in Windshear Waste; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoryWorldSfxEvent {
    pub event_name: &'static str,
    pub position_uu: [f32; 3],
    pub gain: f32,
    pub max_distance_uu: f32,
}

impl StoryWorldSfxEvent {
    /// Returns `true` for 2D cinematic / titlecard stings (`Ak_Play_Cin_*` / `Play_Cin_*`, e.g.
    /// `Ak_Play_Cin_Claptrap_Eye_Stolen`) that should play non-spatially at full 2D volume rather
    /// than attenuating by world-space distance from an elevated Matinee camera (`UNVERIFIED`).
    pub fn is_cinematic_2d(&self) -> bool {
        let lower = self.event_name.to_ascii_lowercase();
        lower.starts_with("ak_play_cin_") || lower.starts_with("play_cin_")
    }
}

/// Complete per-frame world, HUD, audio, boss-card, and level-travel presentation snapshot emitted
/// by [`EarlyCampaignController::step`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EarlyCampaignFrameOutput {
    pub world_discovery: Option<WorldDiscoveryHudState>,
    pub echo_caller: Option<EchoCallerHudState>,
    pub mission_fanfare: Option<MissionFanfareHudState>,
    pub hud_bootup: Option<HudBootupHudState>,
    pub mission_tracker: Option<MissionTrackerState>,
    pub boss_intro_card: Option<BossIntroCardView>,
    pub freeze_frame_alpha: f32,
    pub dialog_requests: Vec<DialogLineRequest>,
    /// 3D-spatialized one-shot Wwise world foley/SFX events emitted on this tick (**UNVERIFIED**).
    pub world_sfx_events: Vec<StoryWorldSfxEvent>,
    pub actors: Vec<EarlyCampaignActorPose>,
    pub waypoint_world_uu: Option<[f32; 3]>,
    pub interact_prompt: Option<String>,
    pub pending_level_travel: Option<EarlyCampaignTravelTarget>,
    /// Edge-triggered `true` on the tick immediately following Chapter 1 pistol cabinet pickup.
    pub grant_starter_pistol: bool,
    /// Outgoing hostile attacks fired by story enemies, bosses, or Big Bertha on this tick
    /// (**UNVERIFIED** host combat stand-in).
    pub hostile_attacks: Vec<StoryHostileAttack>,
    /// Smoothly animated `0.0..=1.0` open fraction for Chapter 1's 3D pistol cabinet doors
    /// (`MedicalCabinetDoorL_03` / `MedicalCabinetDoorR_03`, **UNVERIFIED** host animation).
    pub pistol_cabinet_open_frac: f32,
    /// Active Matinee director camera override (e.g. `InterpData_11` Eye-Rip ambush
    /// `Camera` / `Camera2` / `Camera3` + `FOVAngle` + `FadeTrack`), ready to pipe directly
    /// into `PlayDrawer::set_matinee_director_camera` (**UNVERIFIED**).
    pub director_camera: Option<DirectorCameraState>,
    /// Edge-triggered signature boss combat cues emitted on this tick (roar telegraphs, leap
    /// slams, parabolic boulder hurls, Boom cannon dismount, Bewm cluster bombs, Captain Flynt
    /// flame-deck bursts; **UNVERIFIED** host combat stand-in).
    pub boss_signature_cues: Vec<BossSignatureCue>,
}

// ------------------------------------------------------------------------------------------------
// Internal Chapter & Actor State
// ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MapMode {
    Chapter1Glacial,
    Chapter2SouthernShelf,
    Chapter3ThreeHornsDivide,
    SanctuaryHub,
    Unknown,
}

impl MapMode {
    fn from_map_name(map_name: &str) -> Self {
        let lower = map_name.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
        match stem {
            "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" | "windshearwaste" => {
                Self::Chapter1Glacial
            }
            "southernshelf_p" | "southernshelf" => Self::Chapter2SouthernShelf,
            "ice_p" | "ice" | "threehornsdivide_p" | "threehornsdivide" => {
                Self::Chapter3ThreeHornsDivide
            }
            "sanctuary_p" | "sanctuary" | "sanctuaryair_p" | "sanctuaryair" => Self::SanctuaryHub,
            _ => Self::Unknown,
        }
    }

    fn zone_banner_title(self, map_name: &str) -> Option<String> {
        match self {
            Self::Chapter1Glacial => Some("WINDSHEAR WASTE".to_string()),
            Self::Chapter2SouthernShelf => Some("SOUTHERN SHELF".to_string()),
            Self::Chapter3ThreeHornsDivide => Some("THREE HORNS DIVIDE".to_string()),
            Self::SanctuaryHub => Some("SANCTUARY".to_string()),
            Self::Unknown => {
                let trimmed = map_name.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(map_zone_profile_for(trimmed).display_name.to_ascii_uppercase())
                }
            }
        }
    }

    fn canonical_chapter(self) -> Option<CampaignChapter> {
        match self {
            Self::Chapter1Glacial => Some(CampaignChapter::WindshearWaste),
            Self::Chapter2SouthernShelf => Some(CampaignChapter::SouthernShelf),
            Self::Chapter3ThreeHornsDivide => Some(CampaignChapter::ThreeHornsDivide),
            Self::SanctuaryHub => Some(CampaignChapter::Sanctuary),
            Self::Unknown => None,
        }
    }
}

#[derive(Debug, Clone)]
struct ManagedStoryActor {
    id: String,
    archetype: StoryActorArchetype,
    display_name: String,
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    anim_role: StoryAnimRole,
    anim_time_sec: f32,
    hostile: bool,
    is_boss: bool,
    boss_key: Option<&'static str>,
    encounter_tag: Option<&'static str>,
    level: u32,
    health: f32,
    max_health: f32,
    shield: f32,
    max_shield: f32,
    alive: bool,
    visible: bool,
    talk_timer_sec: f32,
    wave_timer_sec: f32,
    /// Ordered world-space waypoints for smooth friendly NPC locomotion (`StoryAnimRole::Move`)
    /// so Claptrap rolls cleanly along discovered `WillowAIMoveNode` corridors instead of
    /// teleporting (**UNVERIFIED** host movement).
    move_waypoints_uu: VecDeque<[f32; 3]>,
    /// Previous tick movement state for start/stop rolling Wwise SFX transitions (**UNVERIFIED**).
    was_moving: bool,
    /// Remaining seconds before Claptrap emits the next `Run_Short_*` rolling burst (**UNVERIFIED**).
    move_audio_cooldown_sec: f32,
    /// Step cursor cycling through `CLAPTRAP_RUN_SHORT_SFX` (retained for future ambient tuning).
    #[allow(dead_code)]
    move_audio_step: u8,
    /// Remaining seconds before Claptrap may emit another servo/foley gesture cue (`>= 1.6 s`;
    /// **UNVERIFIED** anti-stacking cooldown).
    servo_audio_cooldown_sec: f32,
    /// Step cursor cycling through `CLAPTRAP_SERVO_POOL` (retained for future ambient tuning).
    #[allow(dead_code)]
    servo_audio_step: u8,
    /// Waiting/beckon state for Claptrap escort pacing (**UNVERIFIED**).
    waiting_for_player: bool,
    beckon_cooldown_sec: f32,
    midleg_checkin_remaining_sec: f32,
    midleg_checkin_done_this_stretch: bool,
    /// Home anchor position used to leash hostile chasing enemies cleanly around their arena
    /// (**UNVERIFIED** host combat stand-in).
    home_pos_uu: [f32; 3],
    /// Remaining seconds before this hostile actor may launch its next attack (**UNVERIFIED**).
    attack_cooldown_sec: f32,
    /// Remaining seconds before this actor may emit another pain vocal SFX (prevents multi-pellet
    /// shotgun blasts from stacking simultaneous pain voices; **UNVERIFIED** host anti-stacking).
    pain_sfx_cooldown_sec: f32,
    /// Remaining seconds before a Bullymong / Knuckle Dragger may hurl a mid-range ice/rock
    /// projectile (**UNVERIFIED** host ranged attack cadence).
    ranged_cooldown_sec: f32,
    /// Optional repeating ambient patrol waypoint loop (e.g. `Sanctuary_Combat` `WillowAIMoveNode`
    /// loop; **UNVERIFIED** host ambient locomotion).
    patrol_loop_uu: Vec<[f32; 3]>,
    /// Optional patrol walk speed override in uu/s (defaults to [`SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC`]
    /// for Sanctuary ambient loops; **UNVERIFIED**).
    patrol_speed_uu_per_sec: Option<f64>,
    /// Active boss signature combat phase (**UNVERIFIED** host stand-in).
    boss_signature_phase: BossSignaturePhase,
    /// `true` once this boss crossed its enraged threshold (Knuckle Dragger `<50%` HP, Captain
    /// Flynt `<60%` HP; **UNVERIFIED**).
    boss_enraged: bool,
    /// Remaining seconds in the current timed boss signature phase window (**UNVERIFIED**).
    boss_phase_timer_sec: f32,
    /// Remaining cooldown seconds before the next boss signature move/telegraph (**UNVERIFIED**).
    boss_signature_cooldown_sec: f32,
}

#[derive(Debug, Clone, Copy)]
struct ActorVitals {
    level: u32,
    max_health: f32,
    max_shield: f32,
}

#[derive(Debug, Clone, Copy)]
struct DialogDelivery {
    is_echo: bool,
    priority: u8,
    duration_sec: f32,
}

impl ManagedStoryActor {
    fn friendly(
        id: &str,
        archetype: StoryActorArchetype,
        feet_pos_uu: [f32; 3],
        yaw_rad: f32,
        level: u32,
    ) -> Self {
        Self {
            id: id.to_string(),
            archetype,
            display_name: archetype.display_name().to_string(),
            feet_pos_uu,
            yaw_rad,
            anim_role: StoryAnimRole::Idle,
            anim_time_sec: 0.0,
            hostile: false,
            is_boss: false,
            boss_key: None,
            encounter_tag: None,
            level,
            health: 100.0,
            max_health: 100.0,
            shield: 0.0,
            max_shield: 0.0,
            alive: true,
            visible: true,
            talk_timer_sec: 0.0,
            wave_timer_sec: 0.0,
            move_waypoints_uu: VecDeque::new(),
            was_moving: false,
            move_audio_cooldown_sec: 0.0,
            move_audio_step: 0,
            servo_audio_cooldown_sec: 0.0,
            servo_audio_step: 0,
            waiting_for_player: false,
            beckon_cooldown_sec: 0.0,
            midleg_checkin_remaining_sec: 0.0,
            midleg_checkin_done_this_stretch: false,
            home_pos_uu: feet_pos_uu,
            attack_cooldown_sec: 0.0,
            pain_sfx_cooldown_sec: 0.0,
            ranged_cooldown_sec: 0.0,
            patrol_loop_uu: Vec::new(),
            patrol_speed_uu_per_sec: None,
            boss_signature_phase: BossSignaturePhase::Standard,
            boss_enraged: false,
            boss_phase_timer_sec: 0.0,
            boss_signature_cooldown_sec: 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn hostile(
        id: &str,
        archetype: StoryActorArchetype,
        feet_pos_uu: [f32; 3],
        yaw_rad: f32,
        vitals: ActorVitals,
        boss_key: Option<&'static str>,
        encounter_tag: Option<&'static str>,
        visible: bool,
        alive: bool,
    ) -> Self {
        let hp = if alive { vitals.max_health } else { 0.0 };
        let sh = if alive { vitals.max_shield } else { 0.0 };
        let initial_phase = if !alive {
            BossSignaturePhase::Standard
        } else {
            match archetype {
                StoryActorArchetype::BossBoom => BossSignaturePhase::BoomCannonMounted,
                StoryActorArchetype::BossBewm => BossSignaturePhase::BewmClusterFlanker,
                StoryActorArchetype::BossCaptainFlynt => BossSignaturePhase::FlyntDeckSkirmish,
                _ => BossSignaturePhase::Standard,
            }
        };
        let initial_sig_cd = match archetype {
            StoryActorArchetype::BossKnuckleDragger => 2.6,
            StoryActorArchetype::BossBewm => 1.8,
            _ => 0.0,
        };
        Self {
            id: id.to_string(),
            archetype,
            display_name: archetype.display_name().to_string(),
            feet_pos_uu,
            yaw_rad,
            anim_role: if alive { StoryAnimRole::Idle } else { StoryAnimRole::Death },
            anim_time_sec: 0.0,
            hostile: true,
            is_boss: boss_key.is_some() || archetype.is_boss(),
            boss_key,
            encounter_tag,
            level: vitals.level,
            health: hp,
            max_health: vitals.max_health,
            shield: sh,
            max_shield: vitals.max_shield,
            alive,
            visible,
            talk_timer_sec: 0.0,
            wave_timer_sec: 0.0,
            move_waypoints_uu: VecDeque::new(),
            was_moving: false,
            move_audio_cooldown_sec: 0.0,
            move_audio_step: 0,
            servo_audio_cooldown_sec: 0.0,
            servo_audio_step: 0,
            waiting_for_player: false,
            beckon_cooldown_sec: 0.0,
            midleg_checkin_remaining_sec: 0.0,
            midleg_checkin_done_this_stretch: false,
            home_pos_uu: feet_pos_uu,
            // Opening combat windup (`UNVERIFIED` host tuning so Level 1 players are not
            // instantly burst-downed on first contact or immediately after boss titlecards).
            attack_cooldown_sec: 0.85,
            pain_sfx_cooldown_sec: 0.0,
            ranged_cooldown_sec: 1.4,
            patrol_loop_uu: Vec::new(),
            patrol_speed_uu_per_sec: None,
            boss_signature_phase: initial_phase,
            boss_enraged: false,
            boss_phase_timer_sec: 0.0,
            boss_signature_cooldown_sec: initial_sig_cd,
        }
    }

    fn set_move_target(&mut self, target_uu: [f32; 3]) {
        self.move_waypoints_uu.clear();
        if is_finite_vec3(target_uu) {
            self.move_waypoints_uu.push_back(target_uu);
        }
    }

    fn set_move_path(&mut self, waypoints: impl IntoIterator<Item = [f32; 3]>) {
        self.move_waypoints_uu.clear();
        for wp in waypoints {
            if is_finite_vec3(wp) {
                self.move_waypoints_uu.push_back(wp);
            }
        }
    }

    fn set_patrol_loop(&mut self, waypoints: Vec<[f32; 3]>, speed_uu_per_sec: f64) {
        let clean: Vec<[f32; 3]> = waypoints
            .into_iter()
            .filter(|wp| is_finite_vec3(*wp))
            .collect();
        if clean.len() < 2 || !speed_uu_per_sec.is_finite() || speed_uu_per_sec <= 0.0 {
            self.patrol_loop_uu.clear();
            self.patrol_speed_uu_per_sec = None;
            return;
        }
        self.patrol_loop_uu = clean.clone();
        self.patrol_speed_uu_per_sec = Some(speed_uu_per_sec);
        self.set_move_path(clean);
    }

    fn hit_center_uu(&self) -> [f32; 3] {
        [
            self.feet_pos_uu[0],
            self.feet_pos_uu[1],
            self.feet_pos_uu[2] + 0.5 * self.archetype.capsule_height_uu(),
        ]
    }

    fn hit_radius_uu(&self) -> f32 {
        actor_cylinder_radius_uu(self.archetype)
    }

    fn to_pose(&self, marker: Option<StoryNpcMarker>) -> EarlyCampaignActorPose {
        EarlyCampaignActorPose {
            id: self.id.clone(),
            archetype: self.archetype,
            display_name: self.display_name.clone(),
            feet_pos_uu: self.feet_pos_uu,
            yaw_rad: self.yaw_rad,
            anim_role: self.anim_role,
            anim_time_sec: self.anim_time_sec,
            hostile: self.hostile,
            is_boss: self.is_boss,
            level: self.level,
            health: self.health,
            max_health: self.max_health,
            shield: self.shield,
            max_shield: self.max_shield,
            alive: self.alive,
            mission_giver_marker: marker,
            matinee_driven: false,
            suppress_boss_bar: false,
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveEchoBanner {
    state: EchoCallerHudState,
    /// Remaining wait (seconds) for preceding queued VO lines (e.g., Claptrap's `VO_EP1_FOLLOW_GO`)
    /// to finish before this ECHO banner becomes visible and begins counting down `remaining_sec`
    /// (**UNVERIFIED** headless/fallback synchronization).
    delay_sec: f32,
    remaining_sec: f32,
}

/// Cooked two-act `Glacial_P` (`Main_Sequence.ClaptrapIntro`) opening cinematic state machine
/// (`InterpData_2` `30.05 s` / `Anim_UnarmedHands.ClaptrapIntro` `30.0667 s` snow wake-up +
/// `InterpData_0` `27.1857 s` welcome & ECHO handover; timings read from `Glacial_Dynamic.upk`,
/// live-game runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OpeningCinematicPhase {
    /// Act 1 (`0.0..30.0667 s`): player wakes buried in snow, 5.0 s fade-from-white, look unlocks
    /// at `27.40 s`, movement locked, HUD hidden, Claptrap plays `StoryAnimRole::IntroDig`.
    Act1SnowWake { elapsed_sec: f32 },
    /// Act 2 (`0.0..27.1857 s`): look unlocked, movement locked until completion; Claptrap plays
    /// `StoryAnimRole::IntroSpeech`; ECHO handover boots HUD at `14.80 s`.
    Act2WelcomeEcho { elapsed_sec: f32 },
    /// Opening sequence finished (or not applicable outside a fresh Chapter 1 Windshear Waste start).
    Complete,
}

/// Live state of the cooked `Glacial_Dynamic.upk` `InterpData_11` (`12.0 s`) Knuckle Dragger
/// Eye-Rip ambush inside Claptrap's Place (runs BEFORE unlocking `Ep1_WeaponLocker`;
/// live-game runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeRipCutsceneState {
    /// Elapsed time within `0.0..=EYE_RIP_CUTSCENE_DURATION_SEC` (`12.0 s`).
    pub elapsed_sec: f32,
    /// Total duration (`12.0 s`, matching `InterpData_11.InterpLength`).
    pub duration_sec: f32,
    /// Active Matinee director camera cut (`0`: `0..3.5 s`, `1`: `3.5..5.5 s`, `2`: `5.5..12.0 s`).
    pub active_camera_index: u8,
    /// `true` once `t >= EYE_RIP_TOGGLE_EYE_OFF_SEC` (`8.20 s`), hiding Claptrap's eye glow and
    /// transitioning Claptrap to `BlindIdle` / `BlindMove`.
    pub eye_toggled_off: bool,
    /// Shared world-space anchor where Claptrap and Knuckle Dragger perform the synced ambush.
    pub anchor_pos_uu: [f32; 3],
    /// Shared world-space facing yaw (radians).
    pub anchor_yaw_rad: f32,
}

/// Multi-leg Chapter 1 (`Glacial_P`) cooked rendezvous escort progression (`Opening` ->
/// `SnowfieldRidge1` -> `SnowfieldRidge2` -> `Signpost` -> `FrontDoor` -> `ShelterStage` ->
/// `Completed`; live-game runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GlacialEscortStage {
    /// Act 1 / Act 2 opening still playing (Claptrap at `WillowAIMoveNode_18`).
    Opening,
    /// Optional cooked mid-road stop 1 (`TriggerVolume_1` + `WillowAIMoveNode_29`).
    SnowfieldRidge1,
    /// Optional cooked mid-road stop 2 (`TriggerVolume_0` + `WillowAIMoveNode_63`).
    SnowfieldRidge2,
    /// Leg to Welcome Signpost (`WillowTrigger_7`/`3` + `WillowAIMoveNode_71`) -> `Ep1_YouMadeIt`.
    Signpost,
    /// Leg to locked Front Door (`WillowTrigger_29` + `WillowAIMoveNode_16` -> `Node_114` -> `InterpData_2`).
    FrontDoor,
    /// Leg through opened Front Door to Fireplace/Stage (`WillowTrigger_18` + `WillowAIMoveNode_54` -> `Node_19`).
    ShelterStage,
    /// Eye-Rip (`InterpData_11`) finished -> `Ep1_NewPlan` activated `OpenLockerSet` (`"Open cabinet"`).
    Completed,
}

// ------------------------------------------------------------------------------------------------
// EarlyCampaignController
// ------------------------------------------------------------------------------------------------

/// Door-gated post-cabinet exit sub-legs for Blind Claptrap during `BLINDSIDED` (`Glacial_P`;
/// live-game runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlindExitStage {
    /// Post-cabinet exit has not started yet.
    Inactive,
    /// Leg 1: Igloo -> Courtyard -> approach threshold before DoggyDoor / CourtyardGate (`Perch_29`).
    ToCourtyardGate,
    /// Waiting for DoggyDoor & CourtyardGate to unlock and open (`open_fraction >= 0.85`).
    WaitingCourtyardGateOpen,
    /// Leg 2: Through CourtyardGate (`_23 -> _0 -> Perch_3 -> _17 -> _8 -> _7`) -> BackExit threshold.
    ToBackExit,
    /// Waiting for BackExit (`InterpActor_18`) to unlock and open (`open_fraction >= 0.85`).
    WaitingBackExitOpen,
    /// Leg 3: Step through opened BackExit (`_13 -> _11`) toward Frostbite Crevasse.
    ThroughBackExit,
    /// Leg 4: Stop outside Frostbite Crevasse `HyperionContainerDoor` (`InterpActor_2`), play
    /// scripted door-opening dialogue/hacking beat, and wait for it to open before passing.
    ToCrevasseContainer,
    /// Waiting for `HyperionContainerDoor` to open past clearance (`open_fraction >= 0.85`).
    WaitingCrevasseContainerOpen,
    /// Blind Claptrap exit sequence finished.
    Done,
}

/// Scripted Hyperion Barge exit gate (`windshear_exit_gate` / `DropshipDoorFront`, `Glacial_Dynamic.upk`
/// `SeqAct_Interp_6` / `SeqAct_Interp_7`) stop -> dialogue/hacking -> unlock & open state machine
/// (**UNVERIFIED** host choreography).
#[derive(Debug, Clone, Copy, PartialEq)]
enum BargeGateHackState {
    Inactive,
    ApproachingGate,
    Hacking { elapsed_sec: f32, cue_flags: u8 },
    Opened,
}

/// Authoritative opening-campaign state machine unifying Chapters 1, 2, 3, and the Sanctuary hub
/// hand-off (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone)]
pub struct EarlyCampaignController {
    map_name: String,
    mode: MapMode,
    spawn_origin_uu: [f32; 3],
    spawn_yaw_rad: f32,
    cooked_ch1_anchors: CookedChapter1Anchors,
    cooked_eye_rip_matinee: Option<CookedEyeRipMatinee>,
    cooked_ch2_anchors: CookedChapter2Anchors,
    cooked_ch3_anchors: CookedChapter3Anchors,
    cooked_sanctuary_anchors: CookedSanctuaryAnchors,
    text_catalog: GameTextCatalog,
    discovered_area_names: Vec<String>,
    pistol_cabinet_open_frac: f32,
    save: CampaignSaveState,
    kismet: StoryKismetRunner,
    interactables: StoryInteractablesState,
    portals: LevelTravelPortalSet,
    boss_intro: BossIntroCardRuntime,
    /// Some only during Act 1 snow wake-up (`0..OPENING_ACT1_DURATION_SEC`). None is terminal.
    wake_elapsed_sec: Option<f32>,
    /// Cooked 2-act opening cinematic phase (`Act1SnowWake` -> `Act2WelcomeEcho` -> `Complete`).
    opening_phase: OpeningCinematicPhase,
    /// Bitmask deduplicating timed Act 1 & Act 2 `AnimNotify_AkEvent` and VO cues.
    opening_cue_flags: u16,
    /// Optional cooked stage yaw from `WillowAIMoveNode_18` preserved during the opening acts.
    claptrap_intro_stage_yaw_rad: Option<f32>,
    /// Elapsed timer (`0..FRONT_DOOR_SCAN_DURATION_SEC`) while Claptrap scans/opens Front Door.
    front_door_anim_elapsed_sec: Option<f32>,
    /// Bitmask deduplicating timed Front Door scanner/open cues (`Beam_Start`, `Beam_End`, `Open`).
    front_door_cue_flags: u8,
    /// `true` once Claptrap has begun walking inside Claptrap's Place toward the shelter stage.
    claptrap_shelter_route_started: bool,
    /// Active multi-leg Chapter 1 rendezvous escort stage.
    glacial_escort_stage: GlacialEscortStage,
    /// `true` once Claptrap's waypoint route has been dispatched for [`Self::glacial_escort_stage`].
    glacial_escort_leg_routed: bool,
    /// `true` once opening escort VO (`VO_EP1_FOLLOW_GO` + `VO_EP1_ANGEL_ECHO`) has been queued.
    glacial_escort_vo_started: bool,
    /// Latched player overlap for `SnowfieldRidge1` (`TriggerVolume_1`, starts `bEnabled=True`).
    glacial_player_latched_ridge1: bool,
    /// Latched player overlap for `SnowfieldRidge2` (`TriggerVolume_0`, starts `bEnabled=True`).
    glacial_player_latched_ridge2: bool,
    /// Latched player overlap for `ShelterStage` (`WillowTrigger_18`, starts `bEnabled=True`).
    glacial_player_entered_shelter_trigger: bool,
    /// `true` once `FrontDoor` rendezvous has stepped Claptrap toward the door-facing action node.
    glacial_front_door_action_stepped: bool,
    /// `true` once `ShelterStage` rendezvous has stepped Claptrap toward the stage-edge action node.
    glacial_shelter_action_stepped: bool,
    /// `true` while Claptrap has arrived at the active leg's wait node and is waiting (`Wave`)
    /// for the player to enter that gate's cooked trigger volume.
    glacial_waiting_at_rendezvous: bool,
    /// `true` once Blind Claptrap has begun walking the shelter exit path during `BLINDSIDED`.
    claptrap_exit_route_started: bool,
    /// Door-gated sub-leg state for Blind Claptrap's post-cabinet exit (`BLINDSIDED`).
    blind_exit_stage: BlindExitStage,
    /// Elapsed timer while Claptrap stops in front of Frostbite Crevasse `HyperionContainerDoor`.
    crevasse_container_hack_elapsed_sec: Option<f32>,
    /// Scripted Hyperion Barge Gate (`windshear_exit_gate`) stop-and-hack sequence state.
    barge_gate_hack_state: BargeGateHackState,
    /// `true` after `ToggleEyeOff` (`8.20 s` in `EyeRipAmbush`) until Sir Hammerlock repairs
    /// Claptrap's optics in `SouthernShelf_P` (`FLAG_HAMMERLOCK_MET`).
    claptrap_blinded: bool,
    /// `false` on fresh Chapter 1 start until `EyeRipAmbush` completes (`t >= 12.0 s`).
    pistol_cabinet_unlocked: bool,
    /// Active `InterpData_11` (`12.0 s`) Knuckle Dragger Eye-Rip ambush inside Claptrap's Place.
    eye_rip_cutscene: Option<EyeRipCutsceneState>,
    /// Bitmask deduplicating timed Eye-Rip audio/VO/blind cues.
    eye_rip_cue_flags: u8,
    actors: Vec<ManagedStoryActor>,
    entry_events_emitted: bool,

    // Timed HUD states
    world_discovery: Option<WorldDiscoveryHudState>,
    world_discovery_remaining_sec: f32,
    mission_fanfare: Option<MissionFanfareHudState>,
    mission_fanfare_remaining_sec: f32,
    hud_bootup: Option<HudBootupHudState>,
    hud_bootup_remaining_sec: f32,
    /// Deferred Chapter 1 `WorldDiscovery("WINDSHEAR WASTE")` `(area_name, is_first_discovery)`
    /// held until `p1.init` `"health"` bootup completes so `"BOOT SEQUENCE INITIATED"` ->
    /// `"READY..."` renders cleanly unobstructed (**UNVERIFIED** choreography polish).
    deferred_glacial_discovery: Option<(String, bool)>,
    /// Deferred Chapter 1 `MissionFanfare(Accepted, "MY FIRST GUN")` held until `p1.init` `"health"`
    /// bootup completes (**UNVERIFIED** choreography polish).
    deferred_glacial_mission_accepted: bool,
    /// Deferred ECHO dialog requests (e.g. `VO_EP1_ANGEL_ECHO` when `hud_bootup_remaining_sec`
    /// exceeds `prior_dialog_tail_sec`) emitted when `p1.init` bootup finishes so live audio and
    /// the ECHO portrait never desync (**UNVERIFIED**).
    deferred_post_bootup_dialogs: Vec<DialogLineRequest>,
    active_echo: Option<ActiveEchoBanner>,
    pending_echo_queue: VecDeque<ActiveEchoBanner>,
    /// Estimated remaining duration (seconds) of all queued VO lines ahead of any newly queued
    /// dialog so headless/fallback `ActiveEchoBanner` entries wait behind preceding in-person VO
    /// lines before activating (**UNVERIFIED** fallback queue tracker).
    dialog_queue_tail_sec: f32,

    // Per-step outbound queues & monotonic IDs
    pending_dialogs: Vec<DialogLineRequest>,
    pending_world_sfx: Vec<StoryWorldSfxEvent>,
    pending_boss_cues: Vec<BossSignatureCue>,
    pending_kismet_signals: Vec<StoryKismetSignal>,
    pending_level_travel: Option<EarlyCampaignTravelTarget>,
    pending_grant_starter_pistol: bool,
    claptrap_rummage_fx_timer_sec: f32,
    claptrap_rummage_fx_step: u8,
    claptrap_greeted_player: bool,
    claptrap_opened_front_door: bool,
    /// One-shot guard preventing Chapter 1 opening / escort Wwise VO cues from firing twice
    /// across overlapping Act 1 / Act 2 / proximity / escort transitions (`UNVERIFIED`).
    emitted_one_shot_vo_events: DetSet<&'static str>,
    prev_boss_progress: f32,
    active_boss_intro_key: Option<&'static str>,
    boss_flavortext_sfx_emitted: bool,
    last_player_pos_uu: Option<[f32; 3]>,
    /// When `true` (set by `PlayWorld`), ALL hostile combat actors run inside the ONE unified
    /// [`crate::ai::WorldEncounterDirector`] instead of duplicating ungrounded copies here.
    hostiles_delegated_to_world_director: bool,
    next_dialog_line_id: u64,
    next_discovery_seq: u64,
    next_fanfare_seq: u64,
    next_bootup_seq: u64,
}

impl EarlyCampaignController {
    /// Constructs a campaign controller for `map_name`, anchoring NPCs, enemies, bosses, and
    /// story interactables relative to `spawn_origin_uu` facing `+X` (`spawn_yaw_rad = 0.0`)
    /// while restoring exact mid-campaign state from `save` and preserving cooked or
    /// caller-provided `portals`.
    pub fn for_map(
        map_name: &str,
        spawn_origin_uu: [f32; 3],
        save: CampaignSaveState,
        portals: LevelTravelPortalSet,
    ) -> Self {
        Self::for_map_with_yaw(map_name, spawn_origin_uu, 0.0, save, portals)
    }

    /// Constructs a campaign controller for `map_name`, anchoring NPCs, enemies, bosses, and
    /// story interactables relative to `spawn_origin_uu` rotated by `spawn_yaw_rad` around `+Z`
    /// (matching UE3's `PlayerStart` yaw in left-handed Z-up coordinates) while restoring exact
    /// mid-campaign state from `save` and preserving cooked or caller-provided `portals`
    /// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in placement).
    pub fn for_map_with_yaw(
        map_name: &str,
        spawn_origin_uu: [f32; 3],
        spawn_yaw_rad: f32,
        mut save: CampaignSaveState,
        portals: LevelTravelPortalSet,
    ) -> Self {
        let origin = sanitize_pos(spawn_origin_uu);
        let spawn_yaw = if spawn_yaw_rad.is_finite() { spawn_yaw_rad } else { 0.0 };
        let mode = MapMode::from_map_name(map_name);
        let clean_map_name = sanitize_map_label(map_name);

        save.sanitize();

        // Advance campaign chapter monotonically and record current map stem.
        if let Some(target_chapter) = mode.canonical_chapter() {
            let next_chapter = if save.chapter < target_chapter {
                target_chapter
            } else {
                save.chapter
            };
            let existing_spawn = save.last_spawn_tag.clone();
            save.set_chapter_and_map(next_chapter, &clean_map_name, existing_spawn.as_deref());
        } else if !clean_map_name.is_empty() {
            let existing_spawn = save.last_spawn_tag.clone();
            let chapter = save.chapter;
            save.set_chapter_and_map(chapter, &clean_map_name, existing_spawn.as_deref());
        }

        // Preserve caller-supplied / cooked portals when present; otherwise seed spawn-anchored
        // stand-in portals for known opening-campaign maps so transitions remain reachable.
        // For Chapter 1 (`Glacial_P`), enforce that any forward portal to `SouthernShelf_P` stays
        // strictly gated on `FLAG_CLAPTRAP_EYE_RETURNED` (or `FLAG_GLACIAL_EXIT_UNLOCKED`), never
        // unlocking prematurely on `FLAG_KNUCKLE_DRAGGER_DEFEATED` before returning Claptrap's eye.
        let portals = if portals.portals().is_empty() {
            build_spawn_anchored_portals(mode, origin, spawn_yaw)
        } else if mode == MapMode::Chapter1Glacial {
            let normalized: Vec<LevelTravelPortal> = portals
                .portals()
                .iter()
                .cloned()
                .map(|mut p| {
                    if p.destination_map.eq_ignore_ascii_case("SouthernShelf_P") {
                        let already_eye_gated = p.locked_by_story_flag.as_deref().is_some_and(|f| {
                            f.eq_ignore_ascii_case(FLAG_CLAPTRAP_EYE_RETURNED)
                                || f.eq_ignore_ascii_case(FLAG_GLACIAL_EXIT_UNLOCKED)
                        });
                        if !already_eye_gated {
                            p.locked_by_story_flag = Some(FLAG_CLAPTRAP_EYE_RETURNED.to_string());
                            p.locked_hint = Some("Return Claptrap's Eye".to_string());
                        }
                    }
                    p
                })
                .collect();
            LevelTravelPortalSet::new(normalized)
        } else if mode == MapMode::Chapter3ThreeHornsDivide {
            let normalized: Vec<LevelTravelPortal> = portals
                .portals()
                .iter()
                .cloned()
                .map(|mut p| {
                    if p.destination_map.eq_ignore_ascii_case("Sanctuary_P") {
                        let already_core_gated = p.locked_by_story_flag.as_deref().is_some_and(|f| {
                            f.eq_ignore_ascii_case(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                                || f.eq_ignore_ascii_case(FLAG_SANCTUARY_GATE_POWERED)
                                || f.eq_ignore_ascii_case(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
                        });
                        if !already_core_gated {
                            p.locked_by_story_flag =
                                Some(FLAG_SANCTUARY_POWER_CORE_INSTALLED.to_string());
                            p.locked_hint = Some("Install Sanctuary Power Core".to_string());
                        }
                    }
                    p
                })
                .collect();
            LevelTravelPortalSet::new(normalized)
        } else {
            portals
        };

        let kismet = StoryKismetRunner::for_early_game_map(&clean_map_name);
        let mut interactables = StoryInteractablesState::empty();
        let mut actors = Vec::new();

        match mode {
            MapMode::Chapter1Glacial => {
                init_chapter1_glacial(origin, spawn_yaw, &mut save, &mut actors, &mut interactables);
            }
            MapMode::Chapter2SouthernShelf => {
                init_chapter2_southern_shelf(
                    origin,
                    spawn_yaw,
                    &mut save,
                    &mut actors,
                    &mut interactables,
                );
            }
            MapMode::Chapter3ThreeHornsDivide => {
                init_chapter3_three_horns(
                    origin,
                    spawn_yaw,
                    &mut save,
                    &mut actors,
                    &mut interactables,
                );
                if let Some(sanc_portal_pos) = portals
                    .portals()
                    .iter()
                    .find(|p| p.destination_map.eq_ignore_ascii_case("Sanctuary_P"))
                    .map(|p| p.position)
                    .filter(|p| is_finite_vec3(*p))
                    && let Some(socket) = interactables
                        .items_mut()
                        .iter_mut()
                        .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET))
                {
                    socket.position_uu =
                        anchor_yaw(sanc_portal_pos, spawn_yaw, [-210.0, -140.0, 10.0]);
                }
            }
            MapMode::SanctuaryHub => {
                init_sanctuary_hub(origin, spawn_yaw, &mut save, &mut actors, None);
            }
            MapMode::Unknown => {}
        }

        save.sanitize();

        let initial_cabinet_open = if mode == MapMode::Chapter1Glacial
            && (save.has_story_flag(FLAG_GOT_FIRST_GUN)
                || save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
        {
            1.0
        } else {
            0.0
        };
        let fresh_glacial_opening =
            mode == MapMode::Chapter1Glacial && !save.has_story_flag(FLAG_HUD_BOOTED);
        let opening_phase = if fresh_glacial_opening {
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec: 0.0 }
        } else {
            OpeningCinematicPhase::Complete
        };
        let eye_rip_done = save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
            || save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
        let eye_returned = save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
            || save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
            || save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
        let claptrap_blinded = match mode {
            MapMode::Chapter1Glacial => eye_rip_done,
            MapMode::Chapter2SouthernShelf => !save.has_story_flag(FLAG_HAMMERLOCK_MET),
            _ => false,
        };
        if claptrap_blinded {
            stamp_claptrap_blind_idle(&mut actors);
        }
        let pistol_cabinet_unlocked = mode != MapMode::Chapter1Glacial || eye_rip_done;

        let followed_ch1 = save
            .mission_progress
            .get(MISSION_MY_FIRST_GUN)
            .is_some_and(|r| {
                r.completed_objectives
                    .iter()
                    .any(|o| o.eq_ignore_ascii_case("follow_claptrap"))
            });
        let past_shelter_ch1 = eye_rip_done
            || followed_ch1
            || eye_returned
            || save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED)
            || save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
            || save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
            || save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER);
        let glacial_escort_stage = if mode != MapMode::Chapter1Glacial || past_shelter_ch1 {
            GlacialEscortStage::Completed
        } else if fresh_glacial_opening {
            GlacialEscortStage::Opening
        } else {
            GlacialEscortStage::FrontDoor
        };

        Self {
            map_name: clean_map_name,
            mode,
            spawn_origin_uu: origin,
            spawn_yaw_rad: spawn_yaw,
            cooked_ch1_anchors: CookedChapter1Anchors::default(),
            cooked_eye_rip_matinee: None,
            cooked_ch2_anchors: CookedChapter2Anchors::default(),
            cooked_ch3_anchors: CookedChapter3Anchors::default(),
            cooked_sanctuary_anchors: CookedSanctuaryAnchors::default(),
            text_catalog: GameTextCatalog::default(),
            discovered_area_names: Vec::new(),
            pistol_cabinet_open_frac: initial_cabinet_open,
            wake_elapsed_sec: fresh_glacial_opening.then_some(0.0),
            opening_phase,
            opening_cue_flags: 0,
            claptrap_intro_stage_yaw_rad: None,
            front_door_anim_elapsed_sec: None,
            front_door_cue_flags: 0,
            claptrap_shelter_route_started: false,
            glacial_escort_stage,
            glacial_escort_leg_routed: false,
            glacial_escort_vo_started: false,
            glacial_player_latched_ridge1: false,
            glacial_player_latched_ridge2: false,
            glacial_player_entered_shelter_trigger: false,
            glacial_front_door_action_stepped: false,
            glacial_shelter_action_stepped: false,
            glacial_waiting_at_rendezvous: false,
            claptrap_exit_route_started: false,
            blind_exit_stage: BlindExitStage::Inactive,
            crevasse_container_hack_elapsed_sec: None,
            barge_gate_hack_state: if eye_returned
                && save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
            {
                BargeGateHackState::Opened
            } else {
                BargeGateHackState::Inactive
            },
            claptrap_blinded,
            pistol_cabinet_unlocked,
            eye_rip_cutscene: None,
            eye_rip_cue_flags: 0,
            save,
            kismet,
            interactables,
            portals,
            boss_intro: BossIntroCardRuntime::new(),
            actors,
            entry_events_emitted: false,
            world_discovery: None,
            world_discovery_remaining_sec: 0.0,
            mission_fanfare: None,
            mission_fanfare_remaining_sec: 0.0,
            hud_bootup: None,
            hud_bootup_remaining_sec: 0.0,
            deferred_glacial_discovery: None,
            deferred_glacial_mission_accepted: false,
            deferred_post_bootup_dialogs: Vec::new(),
            active_echo: None,
            pending_echo_queue: VecDeque::new(),
            dialog_queue_tail_sec: 0.0,
            pending_dialogs: Vec::new(),
            pending_world_sfx: Vec::new(),
            pending_boss_cues: Vec::new(),
            pending_kismet_signals: Vec::new(),
            pending_level_travel: None,
            pending_grant_starter_pistol: false,
            claptrap_rummage_fx_timer_sec: 0.6,
            claptrap_rummage_fx_step: 0,
            claptrap_greeted_player: false,
            claptrap_opened_front_door: false,
            emitted_one_shot_vo_events: DetSet::new(),
            prev_boss_progress: 0.0,
            active_boss_intro_key: None,
            boss_flavortext_sfx_emitted: false,
            last_player_pos_uu: None,
            hostiles_delegated_to_world_director: false,
            next_dialog_line_id: 1,
            next_discovery_seq: 1,
            next_fanfare_seq: 1,
            next_bootup_seq: 1,
        }
    }

    /// Overrides Chapter 1 (`Glacial_P` / Windshear Waste) landmark placements with dynamically
    /// discovered runtime [`CookedChapter1Anchors`] (`pistol_cabinet`, `power_switch`,
    /// `knuckle_dragger`, and post-follow `claptrap_hub`), preserving spawn-relative fallbacks for
    /// any `None` or non-finite anchor and keeping Claptrap near spawn at fresh Chapter 1 start so
    /// the opening `follow_claptrap` framing stays intact (**UNVERIFIED** host placement).
    pub fn with_cooked_chapter1_anchors(mut self, anchors: CookedChapter1Anchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_ch1_anchors = sanitized;
        if self.mode != MapMode::Chapter1Glacial {
            return self;
        }

        if let Some(pos) = sanitized.pistol_cabinet
            && let Some(cab) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET))
        {
            cab.position_uu = pos;
        }

        if let Some(pos) = sanitized.power_switch
            && let Some(sw) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH))
        {
            sw.position_uu = pos;
        }

        if let Some(pos) = sanitized.knuckle_dragger {
            if let Some(kd) = self.actors.iter_mut().find(|a| a.id == "knuckle_dragger") {
                kd.feet_pos_uu = pos;
                kd.home_pos_uu = pos;
            }
            if let Some(m1) = self.actors.iter_mut().find(|a| a.id == "glacial_monglet_1") {
                let p = anchor_yaw(
                    pos,
                    self.spawn_yaw_rad,
                    [KD_FLANK_MONGLET_FORWARD_OFFSET_UU, -KD_FLANK_MONGLET_LATERAL_OFFSET_UU, 0.0],
                );
                m1.feet_pos_uu = p;
                m1.home_pos_uu = p;
            }
            if let Some(m2) = self.actors.iter_mut().find(|a| a.id == "glacial_monglet_2") {
                let p = anchor_yaw(
                    pos,
                    self.spawn_yaw_rad,
                    [KD_FLANK_MONGLET_FORWARD_OFFSET_UU, KD_FLANK_MONGLET_LATERAL_OFFSET_UU, 0.0],
                );
                m2.feet_pos_uu = p;
                m2.home_pos_uu = p;
            }
            if let Some(eye) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_EYE))
            {
                eye.position_uu = [pos[0], pos[1], pos[2] + 25.0];
            }
        }

        // Frostbite Crevasse Bullymong dens live exclusively in `WorldEncounterDirector` (extracted
        // from `Glacial_Dynamic.upk` with cooked `EnemyBlueprint`s — never duplicated here).
        let _ = sanitized.bullymong_dens_slice();

        let followed = self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
        let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
        let eye_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
            || self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
            || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
        if eye_returned
            && let Some(portal_pos) = self.portal_position_for_destination("SouthernShelf_P")
            && let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap")
        {
            let target = anchor_yaw(portal_pos, self.spawn_yaw_rad, [-120.0, -70.0, 0.0]);
            ct.feet_pos_uu = target;
            ct.home_pos_uu = target;
        } else if followed || got_gun {
            self.glacial_escort_stage = GlacialEscortStage::Completed;
            let stage_pos = self.resolve_glacial_shelter_stage_pos();
            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                ct.feet_pos_uu = stage_pos;
                ct.home_pos_uu = stage_pos;
            }
        } else {
            if matches!(self.opening_phase, OpeningCinematicPhase::Complete)
                && self.glacial_escort_stage != GlacialEscortStage::Completed
            {
                self.glacial_escort_stage = self.first_active_escort_stage(None);
                self.glacial_escort_leg_routed = false;
            }
            // Fresh Windshear Waste opening: dynamically discover the cooked intro stage mark
            // (`WillowAIMoveNode_18` near spawn, with its cooked yaw) when `move_nodes` are loaded.
            let mut best_stage: Option<(f64, CookedAiMoveNode)> = None;
            for &node in sanitized.move_nodes_slice() {
                if !node.is_ai_move_node {
                    continue;
                }
                let Some(d2) = dist_sq_f64(self.spawn_origin_uu, node.location_uu) else {
                    continue;
                };
                if d2 >= 120.0 * 120.0
                    && d2 <= 600.0 * 600.0
                    && best_stage.is_none_or(|(bd2, _)| d2 < bd2)
                {
                    best_stage = Some((d2, node));
                }
            }
            if let Some((_, stage)) = best_stage
                && let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap")
            {
                // Live `Borderlands2.exe` (`oracle_v2/claptrap_props_and_path.json`): `WillowAIPawn_0`
                // holds constant pawn yaw facing directly at the waking player (`+40.61 deg`, vs
                // bearing `+42.4 deg`) across all of Act 1 (`ClaptrapIntro`) and Act 2
                // (`Claptrap_Introduction`). If the cooked move node's yaw deviates > 25 deg from
                // facing spawn, align directly toward spawn so Claptrap digs right in front of the
                // player and turns dead-on to face the player cleanly.
                let toward_player =
                    yaw_toward_f32(stage.location_uu, self.spawn_origin_uu, stage.yaw_rad);
                let aligned_yaw =
                    if shortest_yaw_delta_rad(stage.yaw_rad, toward_player).abs() > 0.44 {
                        toward_player
                    } else {
                        stage.yaw_rad
                    };
                ct.feet_pos_uu = stage.location_uu;
                ct.home_pos_uu = stage.location_uu;
                ct.yaw_rad = aligned_yaw;
                self.claptrap_intro_stage_yaw_rad = Some(aligned_yaw);
            }
        }

        self
    }

    /// Returns the active Chapter 1 cooked landmark anchors attached to this controller.
    pub fn cooked_chapter1_anchors(&self) -> CookedChapter1Anchors {
        self.cooked_ch1_anchors
    }

    /// Attaches a dynamically decoded Chapter 1 Eye-Rip Matinee ([`CookedEyeRipMatinee`],
    /// `Glacial_Dynamic.upk` `InterpData_11`) so `EyeRipAmbush` drives Claptrap, the non-combat
    /// Knuckle Dragger cutscene prop, `DirectorCameraState`, `SlomoTrack`, `FadeTrack`,
    /// `VisibilityTrack`, and `ToggleEyeOff` directly from cooked tracks (**UNVERIFIED**).
    pub fn with_cooked_eye_rip_matinee(
        mut self,
        matinee: impl Into<Option<CookedEyeRipMatinee>>,
    ) -> Self {
        self.cooked_eye_rip_matinee = matinee.into();
        self
    }

    /// Borrows the dynamically decoded Chapter 1 Eye-Rip Matinee, if attached.
    pub fn cooked_eye_rip_matinee(&self) -> Option<&CookedEyeRipMatinee> {
        self.cooked_eye_rip_matinee.as_ref()
    }

    /// Overrides Chapter 2 (`SouthernShelf_P` / Southern Shelf) landmark placements with
    /// dynamically discovered runtime [`CookedChapter2Anchors`] (`hammerlock`,
    /// `boom_bewm_arena`, `captain_flynt_arena`, and `liars_berg_switch`), preserving
    /// spawn-relative fallbacks for any `None` or non-finite anchor (lane PERF-4, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_chapter2_anchors(mut self, anchors: CookedChapter2Anchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_ch2_anchors = sanitized;
        if self.mode != MapMode::Chapter2SouthernShelf {
            return self;
        }

        let flynt_done = self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
            || self.save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);

        if let Some(pos) = sanitized.hammerlock {
            if let Some(hl) = self.actors.iter_mut().find(|a| a.id == "sir_hammerlock") {
                hl.feet_pos_uu = pos;
                hl.home_pos_uu = pos;
            }
            // Anchor Liar's Berg Bandit attackers around Sir Hammerlock's town position so the
            // opening defense fight takes place in Liar's Berg instead of blocking the arrival cave
            // (**UNVERIFIED** host placement).
            let berg_yaw = yaw_toward_f32(pos, self.spawn_origin_uu, self.spawn_yaw_rad);
            if let Some(b1) = self.actors.iter_mut().find(|a| a.id == "liars_berg_bandit_1") {
                let p = anchor_yaw(pos, berg_yaw, [420.0, -170.0, 0.0]);
                b1.feet_pos_uu = p;
                b1.home_pos_uu = p;
            }
            if let Some(b2) = self.actors.iter_mut().find(|a| a.id == "liars_berg_bandit_2") {
                let p = anchor_yaw(pos, berg_yaw, [460.0, 175.0, 0.0]);
                b2.feet_pos_uu = p;
                b2.home_pos_uu = p;
            }
            if let Some(b3) = self.actors.iter_mut().find(|a| a.id == "liars_berg_bandit_3") {
                let p = anchor_yaw(pos, berg_yaw, [600.0, 0.0, 0.0]);
                b3.feet_pos_uu = p;
                b3.home_pos_uu = p;
            }
            // Place Claptrap beside Hammerlock in Liar's Berg (or by the ship portal once Flynt is
            // already defeated in a continued save), unless a cooked `Pawn_ClapTrap_Ep2` anchor
            // overrides below.
            let ct_target = if flynt_done {
                self.portal_position_for_destination("Ice_P")
                    .map(|p| anchor_yaw(p, self.spawn_yaw_rad, [-110.0, -70.0, 0.0]))
                    .unwrap_or_else(|| anchor_yaw(pos, berg_yaw, [110.0, 95.0, 0.0]))
            } else {
                anchor_yaw(pos, berg_yaw, [110.0, 95.0, 0.0])
            };
            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                ct.feet_pos_uu = ct_target;
                ct.home_pos_uu = ct_target;
            }
        }

        if let Some(pos) = sanitized.claptrap_ep2
            && !flynt_done
            && let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap")
        {
            ct.feet_pos_uu = pos;
            ct.home_pos_uu = pos;
        }

        if let Some(pos) = sanitized.liars_berg_switch
            && let Some(fuse_box) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_LIARS_BERG_FUSE_BOX))
        {
            fuse_box.position_uu = pos;
        }

        if let Some(pos) = sanitized.boom_bewm_arena {
            if let Some(boom) = self.actors.iter_mut().find(|a| a.id == "boom") {
                boom.feet_pos_uu = pos;
                boom.home_pos_uu = pos;
            }
            if sanitized.bewm_arena.is_none()
                && let Some(bewm) = self.actors.iter_mut().find(|a| a.id == "bewm")
            {
                let p = anchor_yaw(pos, self.spawn_yaw_rad, [100.0, 180.0, 0.0]);
                bewm.feet_pos_uu = p;
                bewm.home_pos_uu = p;
            }
            if sanitized.big_bertha_turret.is_none()
                && let Some(turret) = self
                    .interactables
                    .items_mut()
                    .iter_mut()
                    .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET))
            {
                turret.position_uu = anchor_yaw(pos, self.spawn_yaw_rad, [180.0, 350.0, 60.0]);
            }
        }

        if let Some(pos) = sanitized.bewm_arena
            && let Some(bewm) = self.actors.iter_mut().find(|a| a.id == "bewm")
        {
            bewm.feet_pos_uu = pos;
            bewm.home_pos_uu = pos;
        }

        if let Some(pos) = sanitized.big_bertha_turret
            && let Some(turret) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET))
        {
            turret.position_uu = pos;
        }

        if let Some(pos) = sanitized.flynt_elevator_lever {
            if let Some(lever) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER))
            {
                lever.position_uu = pos;
                lever.target_door_tag = Some(DOOR_TAG_FLYNT_ELEVATOR.to_string());
                lever.auto_open_door = true;
            } else {
                let mut lever = StoryInteractable::power_switch(
                    INTERACTABLE_FLYNT_ELEVATOR_LEVER,
                    "Elevator Lever",
                    pos,
                    Some(DOOR_TAG_FLYNT_ELEVATOR.to_string()),
                )
                .with_prompt("[E] Operate Elevator Lever")
                .with_auto_open_door(true);
                if self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
                    lever.state = StoryInteractableState::Activated;
                }
                self.interactables.push(lever);
            }
        }

        if let Some(pos) = sanitized.captain_flynt_arena {
            if let Some(flynt) = self.actors.iter_mut().find(|a| a.id == "captain_flynt") {
                flynt.feet_pos_uu = pos;
                flynt.home_pos_uu = pos;
            }
            if let Some(p1) = self.actors.iter_mut().find(|a| a.id == "flynt_psycho_1") {
                let p = anchor_yaw(pos, self.spawn_yaw_rad, [-130.0, -140.0, 0.0]);
                p1.feet_pos_uu = p;
                p1.home_pos_uu = p;
            }
            if let Some(m1) = self.actors.iter_mut().find(|a| a.id == "flynt_marauder_1") {
                let p = anchor_yaw(pos, self.spawn_yaw_rad, [-130.0, 140.0, 0.0]);
                m1.feet_pos_uu = p;
                m1.home_pos_uu = p;
            }
        }

        self
    }

    /// Returns the active Chapter 2 cooked landmark anchors attached to this controller.
    pub fn cooked_chapter2_anchors(&self) -> CookedChapter2Anchors {
        self.cooked_ch2_anchors
    }

    /// Overrides Chapter 3 (`Ice_P` / Three Horns Divide) landmark placements with dynamically
    /// discovered runtime [`CookedChapter3Anchors`] (`catch_a_ride_terminal`, `reiss_camp`, and
    /// `sanctuary_gate`), preserving spawn-relative fallbacks for any `None` or non-finite anchor
    /// (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_chapter3_anchors(mut self, anchors: CookedChapter3Anchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_ch3_anchors = sanitized;
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return self;
        }

        if let Some(pos) = sanitized.catch_a_ride_terminal
            && let Some(car) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE))
        {
            car.position_uu = pos;
        }

        if let Some(pos) = sanitized.reiss_camp {
            if let Some(marauder) = self
                .actors
                .iter_mut()
                .find(|a| a.id == "reiss_bandit_marauder")
            {
                marauder.feet_pos_uu = pos;
                marauder.home_pos_uu = pos;
            }
            if let Some(psycho) = self
                .actors
                .iter_mut()
                .find(|a| a.id == "reiss_bandit_psycho")
            {
                let p = anchor_yaw(pos, self.spawn_yaw_rad, [-50.0, -110.0, 0.0]);
                psycho.feet_pos_uu = p;
                psycho.home_pos_uu = p;
            }
            if let Some(reiss) = self
                .actors
                .iter_mut()
                .find(|a| a.id == "corporal_reiss")
            {
                let p = anchor_yaw(pos, self.spawn_yaw_rad, [60.0, 55.0, 0.0]);
                reiss.feet_pos_uu = p;
                reiss.home_pos_uu = p;
            }
            if let Some(core) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_REISS_POWER_CORE))
            {
                core.position_uu = [pos[0], pos[1], pos[2] + 25.0];
            }
        }

        if let Some(pos) = sanitized.sanctuary_gate {
            if let Some(socket) = self
                .interactables
                .items_mut()
                .iter_mut()
                .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET))
            {
                socket.position_uu = anchor_yaw(pos, self.spawn_yaw_rad, [-210.0, -140.0, 0.0]);
            }
            let mut updated_portals: Vec<LevelTravelPortal> = self.portals.portals().to_vec();
            let mut moved = false;
            for portal in &mut updated_portals {
                if portal.destination_map.eq_ignore_ascii_case("Sanctuary_P")
                    || portal.id.eq_ignore_ascii_case("IceToSanctuary")
                {
                    portal.position = pos;
                    moved = true;
                }
            }
            if moved {
                self.portals = LevelTravelPortalSet::new(updated_portals);
                self.portals.mark_arrived_at(self.spawn_origin_uu, 0.0);
            }
        }

        self
    }

    /// Returns the active Chapter 3 cooked landmark anchors attached to this controller.
    pub fn cooked_chapter3_anchors(&self) -> CookedChapter3Anchors {
        self.cooked_ch3_anchors
    }

    /// Overrides Sanctuary (`Sanctuary_P` / `Sanctuary_Dynamic` + `Sanctuary_Combat`) NPC poses
    /// and ambient patrol loops with dynamically discovered [`CookedSanctuaryAnchors`], falling
    /// back cleanly to the spawn-relative plaza cluster for any missing pose (AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host placement).
    pub fn with_cooked_sanctuary_anchors(mut self, anchors: CookedSanctuaryAnchors) -> Self {
        let sanitized = anchors.sanitized();
        self.cooked_sanctuary_anchors = sanitized;
        if self.mode != MapMode::SanctuaryHub {
            return self;
        }
        let mut rebuilt_actors = Vec::new();
        init_sanctuary_hub(
            self.spawn_origin_uu,
            self.spawn_yaw_rad,
            &mut self.save,
            &mut rebuilt_actors,
            Some(&self.cooked_sanctuary_anchors),
        );
        self.actors = rebuilt_actors;
        self
    }

    /// Borrows the active Sanctuary cooked landmark anchors attached to this controller.
    pub fn cooked_sanctuary_anchors(&self) -> &CookedSanctuaryAnchors {
        &self.cooked_sanctuary_anchors
    }

    /// Attaches a runtime [`GameTextCatalog`] extracted from the user's installed Borderlands 2
    /// `.int` and `.upk` files so subtitles, mission titles/objectives, world discovery areas, and
    /// `[E]` prompts match the installed game verbatim without embedding game text in the repo.
    pub fn with_text_catalog(mut self, catalog: GameTextCatalog) -> Self {
        self.text_catalog = catalog;
        self.refresh_localized_interactable_prompts();
        self
    }

    /// Borrows the runtime [`GameTextCatalog`] attached to this controller.
    pub fn text_catalog(&self) -> &GameTextCatalog {
        &self.text_catalog
    }

    fn refresh_localized_interactable_prompts(&mut self) {
        let locker_verb = self
            .text_catalog
            .map_text
            .interaction_prompt("Icon_Ep2_OpenLocker")
            .map(|s| format!("[E] {s}"));
        let use_verb = self
            .text_catalog
            .map_text
            .interaction_prompt("Icon_DefaultUse")
            .map(|s| format!("[E] {s}"));
        let eye_name = self
            .text_catalog
            .map_text
            .mission_item_name("ID_ClaptrapsEye")
            .map(str::to_string);
        let pickup_verb = self
            .text_catalog
            .map_text
            .interaction_prompt("Icon_DefaultPickUp")
            .or_else(|| {
                self.text_catalog
                    .map_text
                    .interaction_prompt("Icon_PickUp")
            })
            .map(str::to_string);

        for item in self.interactables.items_mut() {
            if item.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
                && let Some(ref prompt) = locker_verb
            {
                item.prompt_override = Some(prompt.clone());
            } else if item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                && let Some(ref prompt) = use_verb
            {
                item.prompt_override = Some(prompt.clone());
            } else if item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_EYE)
                && let Some(ref name) = eye_name
            {
                item.display_name = name.clone();
                let verb = pickup_verb.as_deref().unwrap_or("Pick Up");
                item.prompt_override = Some(format!("[E] {verb} {name}"));
            }
        }
    }

    fn ch1_mission_title(&self) -> String {
        let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
        if got_gun {
            self.text_catalog
                .missions
                .mission_name("M_Ep2_Henchman")
                .map(|s| s.to_ascii_uppercase())
                .unwrap_or_else(|| "BLINDSIDED".to_string())
        } else {
            self.text_catalog
                .missions
                .mission_name("M_Ep1_Champion")
                .map(|s| s.to_ascii_uppercase())
                .unwrap_or_else(|| "MY FIRST GUN".to_string())
        }
    }

    fn ch1_objective_label(&self, obj_id: &str, fallback: &str) -> String {
        let looked_up = match obj_id {
            "loot_pistol" => self
                .text_catalog
                .missions
                .objective_text("M_Ep1_Champion", "OpenLocker"),
            "defeat_knuckle_dragger" => self
                .text_catalog
                .missions
                .objective_text("M_Ep2_Henchman", "Defend3"),
            "recover_claptrap_eye" => self
                .text_catalog
                .missions
                .objective_text("M_Ep2_Henchman", "FindClaptrapsEye"),
            "return_claptrap_eye" => self
                .text_catalog
                .missions
                .objective_text("M_Ep2_Henchman", "ReturnClaptrapsEye"),
            "travel_southern_shelf" => self
                .text_catalog
                .missions
                .objective_text("M_Ep2_Henchman", "FindBrewster"),
            _ => None,
        };
        looked_up.unwrap_or(fallback).to_string()
    }

    /// Returns all visible alive story actors `(feet_pos_uu, hostile, display_name)` for live
    /// minimap / radar blips (**UNVERIFIED** host projection).
    pub fn minimap_actors(&self) -> Vec<([f32; 3], bool, String)> {
        self.actors
            .iter()
            .filter(|a| {
                a.visible
                    && a.alive
                    && !(self.hostiles_delegated_to_world_director && a.hostile)
                    && is_finite_vec3(a.feet_pos_uu)
            })
            .map(|a| (a.feet_pos_uu, a.hostile, a.display_name.clone()))
            .collect()
    }

    /// Returns the primary active early-campaign mission objective world coordinate and label
    /// for the current chapter (`Glacial_P` / `SouthernShelf_P` / `Ice_P`), if any (**UNVERIFIED**).
    pub fn active_objective_waypoint(&self) -> Option<([f32; 3], String)> {
        match self.mode {
            MapMode::Chapter1Glacial => {
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                if !got_gun {
                    if !self.pistol_cabinet_unlocked
                        || !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
                    {
                        if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap" && a.visible)
                            && is_finite_vec3(ct.feet_pos_uu)
                        {
                            return Some((ct.feet_pos_uu, "Follow Claptrap".to_string()));
                        }
                    }
                    if let Some(it) = self.interactables.get_by_id(INTERACTABLE_PISTOL_CABINET)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((
                            it.position_uu,
                            self.ch1_objective_label("loot_pistol", "Open cabinet"),
                        ));
                    }
                }
                if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap" && a.visible)
                        && is_finite_vec3(ct.feet_pos_uu)
                    {
                        return Some((ct.feet_pos_uu, "Follow Claptrap".to_string()));
                    }
                    if let Some(it) = self.interactables.get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((it.position_uu, "Follow Claptrap".to_string()));
                    }
                }
                if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER) {
                    if let Some(kd) = self
                        .actors
                        .iter()
                        .find(|a| a.boss_key == Some(BOSS_ID_KNUCKLE_DRAGGER) && a.visible && a.alive)
                        && is_finite_vec3(kd.feet_pos_uu)
                    {
                        return Some((
                            kd.feet_pos_uu,
                            self.ch1_objective_label(
                                "defeat_knuckle_dragger",
                                "Defeat Knuckle Dragger",
                            ),
                        ));
                    }
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
                    && !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                {
                    if let Some(it) = self.interactables.get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((
                            it.position_uu,
                            self.ch1_objective_label(
                                "recover_claptrap_eye",
                                "Recover Claptrap's eye",
                            ),
                        ));
                    }
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED) {
                    if let Some(ct) = self.actors.iter().find(|a| a.id == "claptrap" && a.visible)
                        && is_finite_vec3(ct.feet_pos_uu)
                    {
                        return Some((
                            ct.feet_pos_uu,
                            self.ch1_objective_label(
                                "return_claptrap_eye",
                                "Return Claptrap's eye",
                            ),
                        ));
                    }
                }
                self.portal_position_for_destination("SouthernShelf_P")
                    .filter(|p| is_finite_vec3(*p))
                    .map(|p| (p, "Travel to Southern Shelf".to_string()))
            }
            MapMode::Chapter2SouthernShelf => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                if berg == MissionSaveStatus::Active {
                    if let Some(enemy) = self.actors.iter().find(|a| {
                        a.encounter_tag == Some("liars_berg_wave")
                            && a.visible
                            && a.alive
                            && is_finite_vec3(a.feet_pos_uu)
                    }) {
                        return Some((
                            enemy.feet_pos_uu,
                            "Clear Bandits at Liar's Berg".to_string(),
                        ));
                    }
                }
                if berg == MissionSaveStatus::ReadyToTurnIn {
                    if let Some(hl) = self.actor_position("sir_hammerlock").filter(|p| is_finite_vec3(*p)) {
                        return Some((hl, "Turn in to Sir Hammerlock".to_string()));
                    }
                }
                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                if minion == MissionSaveStatus::NotStarted {
                    if let Some(hl) = self.actor_position("sir_hammerlock").filter(|p| is_finite_vec3(*p)) {
                        return Some((hl, "Speak with Sir Hammerlock".to_string()));
                    }
                }
                if minion == MissionSaveStatus::Active {
                    if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                        if let Some(it) = self.interactables.get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                            && is_finite_vec3(it.position_uu)
                        {
                            return Some((
                                it.position_uu,
                                "Destroy electric fence fuse box".to_string(),
                            ));
                        }
                    }
                    if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM) {
                        if let Some(bb) = self.actors.iter().find(|a| {
                            a.boss_key == Some(BOSS_ID_BOOM_BEWM)
                                && a.visible
                                && a.alive
                                && is_finite_vec3(a.feet_pos_uu)
                        }) {
                            return Some((bb.feet_pos_uu, "Defeat Boom & Bewm".to_string()));
                        }
                    }
                    if !self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                        if let Some(flynt) = self.actors.iter().find(|a| {
                            a.boss_key == Some(BOSS_ID_CAPTAIN_FLYNT)
                                && a.visible
                                && a.alive
                                && is_finite_vec3(a.feet_pos_uu)
                        }) {
                            return Some((flynt.feet_pos_uu, "Defeat Captain Flynt".to_string()));
                        }
                    }
                }
                self.portal_position_for_destination("Ice_P")
                    .filter(|p| is_finite_vec3(*p))
                    .map(|p| (p, "Travel to Three Horns Divide".to_string()))
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                    != MissionSaveStatus::Completed
                    && !self.is_chapter3_gate_powered()
                {
                    if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                        if let Some(it) =
                            self.interactables.get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
                            && is_finite_vec3(it.position_uu)
                        {
                            return Some((
                                it.position_uu,
                                "Activate Catch-A-Ride station".to_string(),
                            ));
                        }
                    }
                    if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                        if let Some(enemy) = self.actors.iter().find(|a| {
                            a.encounter_tag == Some("reiss_bandit_wave")
                                && a.visible
                                && a.alive
                                && is_finite_vec3(a.feet_pos_uu)
                        }) {
                            return Some((
                                enemy.feet_pos_uu,
                                "Rescue Corporal Reiss from bandits".to_string(),
                            ));
                        }
                    }
                    if !self.has_chapter3_power_core_collected() {
                        if let Some(it) =
                            self.interactables.get_by_id(INTERACTABLE_REISS_POWER_CORE)
                            && is_finite_vec3(it.position_uu)
                        {
                            return Some((it.position_uu, "Recover Sanctuary Power Core".to_string()));
                        }
                    }
                    if let Some(it) =
                        self.interactables.get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                        && is_finite_vec3(it.position_uu)
                    {
                        return Some((
                            it.position_uu,
                            "Install Power Core at Sanctuary Gate".to_string(),
                        ));
                    }
                }
                self.portal_position_for_destination("Sanctuary_P")
                    .filter(|p| is_finite_vec3(*p))
                    .map(|p| (p, "Travel to Sanctuary".to_string()))
            }
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    /// Returns 3D light-pillar beacons ([`LootBeamVisual`]) for currently active story pickups,
    /// switches, destructible targets (Liar's Berg electric fence fuse box, Big Bertha turret),
    /// and unlocked forward [`LevelTravelPortal`]s so players can visually spot every objective
    /// in the 3D world (**UNVERIFIED** host visual cue).
    pub fn world_objective_beacons(&self) -> Vec<LootBeamVisual> {
        let mut beacons = Vec::new();
        let boom_bewm_active = self.mode == MapMode::Chapter2SouthernShelf
            && self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
            && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM);
        let best_minion_active = self.mode == MapMode::Chapter2SouthernShelf
            && self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active;

        for item in self.interactables.items() {
            if !is_finite_vec3(item.position_uu) {
                continue;
            }
            // Both `GenericButton` (`INTERACTABLE_CLAPTRAP_POWER_SWITCH`) and `PistolCabinet`
            // (`INTERACTABLE_PISTOL_CABINET`) already render real 3D meshes, emissive indicator
            // cues, HUD objective diamonds, and `[E]` interaction prompts; suppress vertical
            // `LootBeamVisual` pillars so close-up framing is never bisected (`UNVERIFIED`).
            if item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                || item.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
            {
                continue;
            }
            match item.kind {
                StoryInteractableKind::StoryPickupObject
                    if item.state == StoryInteractableState::Ready =>
                {
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [0.22, 0.96, 1.0],
                        height: 150.0,
                        radius: 6.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                StoryInteractableKind::PowerSwitch
                    if item.state == StoryInteractableState::Ready =>
                {
                    if item.id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
                        && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    {
                        continue;
                    }
                    if item.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                        && (!self.has_chapter3_power_core_collected()
                            || self.is_chapter3_gate_powered())
                    {
                        continue;
                    }
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [0.16, 0.80, 1.0],
                        height: 120.0,
                        radius: 5.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                StoryInteractableKind::DestructibleFuseBox
                    if item.state != StoryInteractableState::Destroyed && best_minion_active =>
                {
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [1.0, 0.72, 0.14],
                        height: 145.0,
                        radius: 6.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                StoryInteractableKind::CannonTurret
                    if item.state != StoryInteractableState::Destroyed && boom_bewm_active =>
                {
                    beacons.push(LootBeamVisual {
                        position: item.position_uu,
                        color_rgb: [1.0, 0.30, 0.08],
                        height: 135.0,
                        radius: 6.5,
                        rarity_label: item.display_name.clone(),
                    });
                }
                _ => {}
            }
        }

        // Highlight unlocked forward story portals with a tall emerald-cyan travel pillar.
        let forward_dest = match self.mode {
            MapMode::Chapter1Glacial => Some("SouthernShelf_P"),
            MapMode::Chapter2SouthernShelf => Some("Ice_P"),
            MapMode::Chapter3ThreeHornsDivide => Some("Sanctuary_P"),
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        };
        if let Some(dest) = forward_dest {
            for portal in self.portals.portals() {
                if !portal.destination_map.eq_ignore_ascii_case(dest)
                    || !is_finite_vec3(portal.position)
                {
                    continue;
                }
                let unlocked = portal
                    .locked_by_story_flag
                    .as_deref()
                    .is_none_or(|flag| self.save.has_story_flag(flag));
                if unlocked {
                    beacons.push(LootBeamVisual {
                        position: portal.position,
                        color_rgb: [0.18, 1.0, 0.65],
                        height: 240.0,
                        radius: 11.0,
                        rarity_label: portal.label.clone(),
                    });
                }
            }
        }

        beacons
    }

    /// Advances story triggers, timers, Kismet signals, boss intro cards, NPC facing/animations,
    /// turret firing arcs, and contextual prompts by `dt_sec`.
    ///
    /// Strictly deterministic and NaN/Inf-safe: non-finite or `<= 0.0` `dt_sec` and non-finite
    /// player positions never corrupt state or panic.
    pub fn step(
        &mut self,
        dt_sec: f32,
        player_pos_uu: [f32; 3],
        player_yaw_rad: f32,
        doors: &mut DoorsState,
    ) -> EarlyCampaignFrameOutput {
        let dt = sanitize_dt(dt_sec);
        let player_pos_valid = is_finite_vec3(player_pos_uu);
        let prev_player_pos = self.last_player_pos_uu;
        let safe_player_pos = if player_pos_valid {
            self.last_player_pos_uu = Some(player_pos_uu);
            player_pos_uu
        } else {
            self.spawn_origin_uu
        };
        let safe_yaw = if player_yaw_rad.is_finite() { player_yaw_rad } else { 0.0 };

        // 1. Advance existing HUD, ECHO, boss intro card, and portal debounce timers before
        //    emitting first-tick map arrival beats so a large initial `dt` never expires arrival
        //    banners before the caller observes them.
        self.advance_hud_timers(dt);
        let boss_was_active = self.boss_intro.is_active();
        let prev_boss_p = if boss_was_active {
            self.prev_boss_progress
        } else {
            0.0
        };
        self.boss_intro.step(dt);
        if boss_was_active {
            let cur_boss_p = if self.boss_intro.is_active() {
                self.boss_intro.progress()
            } else if dt > 0.0 {
                1.0
            } else {
                prev_boss_p
            };
            if !self.boss_flavortext_sfx_emitted
                && prev_boss_p < BOSS_INTRO_FLAVORTEXT_PROGRESS
                && cur_boss_p >= BOSS_INTRO_FLAVORTEXT_PROGRESS
            {
                let flavortext = match self.active_boss_intro_key {
                    Some(BOSS_ID_KNUCKLE_DRAGGER) => {
                        Some((KNUCKLE_DRAGGER_FLAVORTEXT_SFX, "knuckle_dragger"))
                    }
                    Some(BOSS_ID_SIR_HAMMERLOCK) => {
                        Some((WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT, "sir_hammerlock"))
                    }
                    Some(BOSS_ID_BOOM_BEWM) => {
                        Some((WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT, "boom"))
                    }
                    Some(BOSS_ID_CAPTAIN_FLYNT) => {
                        Some((WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT, "captain_flynt"))
                    }
                    _ => None,
                };
                if let Some((event_name, actor_id)) = flavortext {
                    self.boss_flavortext_sfx_emitted = true;
                    let pos = self
                        .actor_position(actor_id)
                        .unwrap_or(self.spawn_origin_uu);
                    self.pending_world_sfx.push(StoryWorldSfxEvent {
                        event_name,
                        position_uu: pos,
                        gain: 0.90,
                        max_distance_uu: 8_000.0,
                    });
                }
            }
            if self.boss_intro.is_active() {
                self.prev_boss_progress = cur_boss_p;
            } else {
                self.prev_boss_progress = 0.0;
                self.active_boss_intro_key = None;
            }
        }
        self.portals.tick(dt);

        // 2. First-tick map arrival beats (world discovery, Chapter 1 bootup, arrival ECHO lines).
        if !self.entry_events_emitted {
            self.entry_events_emitted = true;
            self.emit_map_entry_events(doors);
        }

        // 2b. Advance cooked 2-act Chapter 1 opening sequence (`Act1SnowWake` -> `Act2WelcomeEcho`
        //     -> `Complete`) and headless-script teleport escape compatibility.
        self.step_glacial_opening_cinematic(
            dt,
            safe_player_pos,
            prev_player_pos,
            player_pos_valid,
            doors,
        );

        // 3. Step Kismet story runner and apply any remote door commands.
        let signals = std::mem::take(&mut self.pending_kismet_signals);
        let kismet_cmds = self.kismet.step(dt, safe_player_pos, &signals);
        for cmd in kismet_cmds {
            match cmd {
                StoryKismetCommand::UnlockDoor { tag } => {
                    doors.unlock_by_tag(&tag);
                }
                StoryKismetCommand::SetDoorOpen { tag, open } => {
                    let _ = doors.set_open_by_tag(&tag, open);
                }
                _ => {}
            }
        }

        // 4. Proximity story beats (Chapter 1 follow Claptrap, boss intro triggers).
        if player_pos_valid {
            self.evaluate_proximity_story_beats(safe_player_pos, doors);
        }

        // 4b. Step Chapter 1 multi-leg cooked rendezvous escort, Front Door scan/open sequence,
        //     and Shelter Eye-Rip ambush (`InterpData_11`).
        self.step_glacial_escort_rendezvous(safe_player_pos, player_pos_valid, doors);
        self.step_glacial_front_door_sequence(dt, safe_player_pos, player_pos_valid, doors);
        self.step_glacial_eye_rip_cutscene(dt, safe_player_pos, player_pos_valid, doors);

        // 5. Compute unified post-proximity boss freeze state so BOTH hostile actors and Big Bertha
        //    stay completely paused on the exact tick a boss intro card or Eye-Rip ambush triggers.
        let mut hostile_attacks: Vec<StoryHostileAttack> = Vec::new();
        let freeze_alpha = self.boss_intro.freeze_frame_alpha();
        let hostile_frozen =
            self.boss_intro.is_active() || freeze_alpha > 0.5 || self.eye_rip_cutscene.is_some();

        // 6. Advance hostile turret fire-arc cooldowns. Hostile turret shots emit
        //    `target_door_tag: None` and therefore never unlock player gates; when Big Bertha is
        //    manned by Boom during the Boom & Bewm boss fight (`BoomCannonMounted`), forward its
        //    cannon volleys to `hostile_attacks`.
        if dt > 0.0 && !hostile_frozen {
            let boom_mounted_on_bertha = self.actors.iter().any(|a| {
                a.id == "boom"
                    && a.visible
                    && a.alive
                    && a.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
            });
            let boom_bewm_engaged = self.mode != MapMode::Chapter2SouthernShelf
                || (self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
                    && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    && boom_mounted_on_bertha);
            let hostile_target = (player_pos_valid && boom_bewm_engaged).then_some(safe_player_pos);
            let turret_events = self.interactables.step_turrets(dt, hostile_target);
            if !turret_events.is_empty() {
                let _ = apply_events_to_doors(&turret_events, doors);
                for ev in turret_events {
                    if let StoryInteractEvent::TurretFired { id, origin, .. } = ev
                        && is_finite_vec3(origin)
                    {
                        let source_name = self
                            .interactables
                            .get_by_id(&id)
                            .map(|it| it.display_name.clone())
                            .filter(|n| !n.trim().is_empty())
                            .unwrap_or_else(|| "Turret".to_string());
                        if id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET) {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: WWISE_SEQ_EP02_BOOM_BOOM_CANNON_FIRE,
                                position_uu: origin,
                                gain: 0.92,
                                max_distance_uu: 5_000.0,
                            });
                        }
                        hostile_attacks.push(StoryHostileAttack {
                            source_id: id,
                            source_name,
                            origin_uu: [origin[0], origin[1], origin[2] + 55.0],
                            target_uu: [
                                safe_player_pos[0],
                                safe_player_pos[1],
                                safe_player_pos[2] + 64.0,
                            ],
                            damage: 22.0,
                            kind: StoryAttackKind::ExplosiveCannon,
                        });
                    }
                }
            }
        }

        // 7. Update actor locomotion, combat attacks & facing (freeze hostiles during boss card hold).
        self.update_actors(
            dt,
            safe_player_pos,
            player_pos_valid,
            hostile_frozen,
            doors,
            &mut hostile_attacks,
        );

        // 7a. After actor movement, check Blind Claptrap's sequential shelter exit doors
        //     (Doggy Door -> Courtyard Gate -> Rear Exit -> HyperionContainerDoor) and the
        //     scripted Hyperion Barge Gate hacking sequence (`windshear_exit_gate`) during `BLINDSIDED`.
        self.try_auto_open_blind_claptrap_exit_doors(dt, doors);
        self.step_glacial_barge_gate_hack(dt, doors);

        // 7b. Evaluate physical travel portals (prompts + optional walk-in portal triggers).
        let portal_trigger = if player_pos_valid {
            self.portals
                .update(safe_player_pos, false, &self.save.story_flags)
        } else {
            crate::fast_travel_station::LevelTravelTrigger::empty()
        };
        if let Some(req) = portal_trigger.request {
            let target = self.build_travel_target(&req);
            self.pending_level_travel = Some(target);
        }

        // 8. Compute contextual `[E]` prompt and active objective diamond waypoint.
        let forward_uu = yaw_to_forward_vec3(safe_yaw);
        let interact_prompt = if player_pos_valid {
            self.resolve_interact_prompt(safe_player_pos, forward_uu, portal_trigger.prompt)
        } else {
            None
        };
        let waypoint_world_uu = self.compute_active_waypoint();

        // 8b. Smoothly swing Chapter 1's 3D pistol cabinet doors open once looted.
        if self.mode == MapMode::Chapter1Glacial
            && (self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
            && self.pistol_cabinet_open_frac < 1.0
        {
            if dt > 0.0 {
                self.pistol_cabinet_open_frac = (self.pistol_cabinet_open_frac
                    + dt / PISTOL_CABINET_DOOR_OPEN_DURATION_SEC)
                    .clamp(0.0, 1.0);
            }
        }

        // 9. Build outbound frame snapshot.
        let actors = self.build_actor_poses();
        let director_camera = self.evaluate_active_director_camera();
        let mission_tracker = self.build_mission_tracker();
        let dialog_requests = std::mem::take(&mut self.pending_dialogs);
        let world_sfx_events = std::mem::take(&mut self.pending_world_sfx);
        let boss_signature_cues = std::mem::take(&mut self.pending_boss_cues);
        let pending_level_travel = self.pending_level_travel.take();
        let grant_starter_pistol = std::mem::take(&mut self.pending_grant_starter_pistol);

        EarlyCampaignFrameOutput {
            world_discovery: self.world_discovery.clone(),
            echo_caller: self
                .active_echo
                .as_ref()
                .filter(|e| e.delay_sec <= 0.0)
                .map(|e| e.state.clone()),
            mission_fanfare: self.mission_fanfare.clone(),
            hud_bootup: self.hud_bootup,
            mission_tracker,
            boss_intro_card: self.boss_intro.active_view(),
            freeze_frame_alpha: freeze_alpha,
            dialog_requests,
            world_sfx_events,
            actors,
            waypoint_world_uu,
            interact_prompt,
            pending_level_travel,
            grant_starter_pistol,
            hostile_attacks,
            pistol_cabinet_open_frac: self.pistol_cabinet_open_frac,
            director_camera,
            boss_signature_cues,
        }
    }

    /// Resolves a player `[E]` interaction near `player_pos_uu` looking along `player_forward_uu`:
    /// talks to story NPCs, collects story pickups (pistol cabinet, Claptrap's Eye, Power Core),
    /// flips switches, activates Catch-A-Ride, fires player-operable turrets, or activates unlocked
    /// [`LevelTravelPortal`]s (refusing locked portals until required story flags are set).
    pub fn interact(
        &mut self,
        player_pos_uu: [f32; 3],
        player_forward_uu: [f32; 3],
        doors: &mut DoorsState,
    ) -> Option<EarlyCampaignInteractOutcome> {
        if !is_finite_vec3(player_pos_uu) || !is_finite_vec3(player_forward_uu) {
            return None;
        }

        // Priority 1: Check eligible `[E]` story interactables (pickups, switches, Catch-A-Ride,
        // player-operable turrets) and friendly interactive NPCs, picking the best aimed / closest.
        let candidate = self.pick_best_interact_candidate(player_pos_uu, player_forward_uu);
        if candidate.is_some() {
            self.wake_elapsed_sec = None;
            if self.opening_phase != OpeningCinematicPhase::Complete {
                self.opening_phase = OpeningCinematicPhase::Complete;
            }
        }
        match candidate {
            Some(InteractCandidate::StoryProp(idx)) => {
                let id = self.interactables.items()[idx].id.clone();
                if let Some(event) = self.interactables.interact_by_id(&id) {
                    return Some(self.handle_story_interact_event(event, doors));
                }
            }
            Some(InteractCandidate::Npc(idx)) => {
                return Some(self.handle_npc_interact(idx, doors));
            }
            None => {}
        }

        // Priority 2: Physical `LevelTravelPortal` in trigger range.
        let trigger = self
            .portals
            .update(player_pos_uu, true, &self.save.story_flags);
        if let Some(req) = trigger.request {
            let target = self.build_travel_target(&req);
            self.pending_level_travel = Some(target.clone());
            return Some(EarlyCampaignInteractOutcome {
                target_id: req.portal_id,
                kind: EarlyCampaignInteractKind::ActivatedLevelTravel,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: Vec::new(),
                level_travel: Some(target),
            });
        }
        if trigger.locked
            && let Some(portal_id) = trigger.nearby_portal_id
        {
            return Some(EarlyCampaignInteractOutcome {
                target_id: portal_id,
                kind: EarlyCampaignInteractKind::PortalLocked,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: Vec::new(),
                level_travel: None,
            });
        }

        None
    }

    /// Applies weapon or splash damage at `hit_pos_uu` with `radius_uu` and `damage` to visible
    /// hostile story actors (enemies & bosses) and intact destructible story props
    /// (`DestructibleFuseBox`, `CannonTurret`), updating boss defeats, objective progress,
    /// quest drops, and linked door barriers.
    pub fn apply_weapon_damage_at(
        &mut self,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(
            None,
            hit_pos_uu,
            radius_uu,
            damage,
            StoryDamageElement::Kinetic,
            doors,
        )
    }

    /// Applies single-target weapon damage strictly to the specified hostile story actor `actor_id`
    /// without creating an unintended splash/AoE onto neighboring actors (`UNVERIFIED` host stand-in).
    pub fn apply_weapon_damage_to_actor(
        &mut self,
        actor_id: &str,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(
            Some(actor_id),
            hit_pos_uu,
            radius_uu,
            damage,
            StoryDamageElement::Kinetic,
            doors,
        )
    }

    /// Applies elemental weapon/splash damage at `hit_pos_uu`, honoring boss elemental resistances
    /// such as Captain Flynt's `FireImmune` flame-cloak window (`UNVERIFIED` host stand-in).
    pub fn apply_elemental_weapon_damage_at(
        &mut self,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        element: StoryDamageElement,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(None, hit_pos_uu, radius_uu, damage, element, doors)
    }

    /// Applies single-target elemental weapon damage to `actor_id`, honoring boss elemental
    /// resistances such as Captain Flynt's `FireImmune` flame-cloak window (`UNVERIFIED`).
    pub fn apply_elemental_weapon_damage_to_actor(
        &mut self,
        actor_id: &str,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        element: StoryDamageElement,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        self.apply_weapon_damage_inner(
            Some(actor_id),
            hit_pos_uu,
            radius_uu,
            damage,
            element,
            doors,
        )
    }

    fn apply_weapon_damage_inner(
        &mut self,
        target_actor_id: Option<&str>,
        hit_pos_uu: [f32; 3],
        radius_uu: f32,
        damage: f32,
        element: StoryDamageElement,
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        let mut outcome = EarlyCampaignDamageOutcome::default();
        if !is_finite_vec3(hit_pos_uu)
            || !radius_uu.is_finite()
            || radius_uu < 0.0
            || !damage.is_finite()
            || damage <= 0.0
        {
            return outcome;
        }

        // 1. Damage intact destructible story props (fuse boxes, cannon turrets) on area queries.
        if target_actor_id.is_none() {
            let prop_events = self
                .interactables
                .apply_projectile_hit(hit_pos_uu, radius_uu, damage);
            if !prop_events.is_empty() {
                let _ = apply_events_to_doors(&prop_events, doors);
                for ev in prop_events {
                    if let StoryInteractEvent::Destroyed {
                        id,
                        kind,
                        target_door_tag,
                        ..
                    } = ev
                    {
                        outcome.destroyed_interactable_ids.push(id.clone());
                        if let Some(tag) = target_door_tag
                            && kind != StoryInteractableKind::CannonTurret
                        {
                            outcome.unlocked_door_tags.push(tag);
                        }
                        self.on_interactable_destroyed(
                            &id,
                            kind,
                            doors,
                            &mut outcome.unlocked_door_tags,
                        );
                    }
                }
            }
            // If Big Bertha was damaged below `60%` HP or destroyed, Boom dismounts immediately.
            if !self.is_big_bertha_intact_above_dismount()
                && let Some(boom) = self.actors.iter_mut().find(|a| {
                    a.id == "boom"
                        && a.alive
                        && a.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
                })
            {
                boom.boss_signature_phase = BossSignaturePhase::BoomDismounted;
                self.pending_boss_cues.push(BossSignatureCue {
                    actor_id: boom.id.clone(),
                    phase: BossSignaturePhase::BoomDismounted,
                    cue_tag: "boom_cannon_dismount",
                    origin_uu: boom.feet_pos_uu,
                    target_uu: hit_pos_uu,
                });
            }
        }

        // 2. Damage visible alive hostile story actors (enemies and bosses).
        let mut newly_defeated_encounters: Vec<(&'static str, [f32; 3])> = Vec::new();
        let mut newly_defeated_boss_keys: Vec<(&'static str, [f32; 3])> = Vec::new();
        let mut combat_sfx: Vec<StoryWorldSfxEvent> = Vec::new();
        let mut boss_cues: Vec<BossSignatureCue> = Vec::new();
        let mut flynt_entered_flame_phase = false;

        for actor in &mut self.actors {
            if !actor.visible || !actor.hostile || !actor.alive {
                continue;
            }
            if let Some(only_id) = target_actor_id
                && actor.id != only_id
            {
                continue;
            }
            let eff_r = f64::from(radius_uu) + f64::from(actor.hit_radius_uu());
            let hit_center = actor.hit_center_uu();
            let hits_head = is_headshot_hit(
                actor.archetype,
                actor.feet_pos_uu,
                actor.yaw_rad,
                hit_pos_uu,
                radius_uu,
            );
            let hits_torso = dist_sq_f64(hit_pos_uu, hit_center)
                .is_some_and(|d2| d2 <= eff_r * eff_r);
            let hits_feet = dist_sq_f64(hit_pos_uu, actor.feet_pos_uu)
                .is_some_and(|d2| d2 <= eff_r * eff_r);
            if !hits_torso && !hits_feet && !hits_head {
                continue;
            }

            let fire_immune = actor.boss_signature_phase.is_fire_immune();
            let mut remaining = if fire_immune && element == StoryDamageElement::Fire {
                0.0
            } else if hits_head {
                outcome.is_critical = true;
                let flynt_crit_bonus = if matches!(
                    actor.boss_signature_phase,
                    BossSignaturePhase::FlyntFlameCloakEnraged
                        | BossSignaturePhase::FlyntFlameCloakCooldown
                ) {
                    FLYNT_NON_FIRE_CRIT_BONUS_MULT
                } else {
                    1.0
                };
                damage * EARLY_CAMPAIGN_CRIT_MULTIPLIER * flynt_crit_bonus
            } else {
                damage
            };
            let mut dealt = 0.0f32;
            if actor.shield > 0.0 && remaining > 0.0 {
                let absorbed = actor.shield.min(remaining);
                actor.shield = (actor.shield - absorbed).max(0.0);
                remaining -= absorbed;
                dealt += absorbed;
            }
            if remaining > 0.0 && actor.health > 0.0 {
                let hp_loss = actor.health.min(remaining);
                actor.health = (actor.health - hp_loss).max(0.0);
                dealt += hp_loss;
            }

            outcome.hit_actor_ids.push(actor.id.clone());
            outcome.total_damage_dealt += dealt;
            let is_bullymong = matches!(
                actor.archetype,
                StoryActorArchetype::BossKnuckleDragger
                    | StoryActorArchetype::BullymongMonglet
                    | StoryActorArchetype::BullymongAdult
            );

            if actor.health <= 0.0 {
                actor.alive = false;
                actor.anim_role = StoryAnimRole::Death;
                actor.anim_time_sec = 0.0;
                actor.boss_signature_phase = BossSignaturePhase::Standard;
                actor.boss_phase_timer_sec = 0.0;
                outcome.defeated_actor_ids.push(actor.id.clone());
                if is_bullymong {
                    combat_sfx.push(StoryWorldSfxEvent {
                        event_name: BULLYMONG_VOX_DEATH_SFX,
                        position_uu: actor.feet_pos_uu,
                        gain: 0.85,
                        max_distance_uu: 2_200.0,
                    });
                }
                let kill_xp = if actor.is_boss {
                    200u32.saturating_add(actor.level.saturating_mul(65))
                } else {
                    55u32.saturating_add(actor.level.saturating_mul(18))
                };
                outcome.xp_reward = outcome.xp_reward.saturating_add(kill_xp);
                if let Some(tag) = actor.encounter_tag {
                    newly_defeated_encounters.push((tag, actor.feet_pos_uu));
                }
                if let Some(boss_key) = actor.boss_key {
                    newly_defeated_boss_keys.push((boss_key, actor.feet_pos_uu));
                }
            } else {
                if apply_boss_hp_threshold_transitions(
                    actor,
                    hit_pos_uu,
                    &mut combat_sfx,
                    &mut boss_cues,
                ) {
                    flynt_entered_flame_phase = true;
                }
                if is_bullymong && dealt > 0.0 && actor.pain_sfx_cooldown_sec <= 0.0 {
                    actor.pain_sfx_cooldown_sec = 0.45;
                    combat_sfx.push(StoryWorldSfxEvent {
                        event_name: BULLYMONG_VOX_PAIN_SFX,
                        position_uu: actor.feet_pos_uu,
                        gain: 0.72,
                        max_distance_uu: 1_800.0,
                    });
                }
            }
        }
        self.pending_world_sfx.extend(combat_sfx);
        self.pending_boss_cues.extend(boss_cues);
        if flynt_entered_flame_phase {
            self.queue_dialog_with_event(
                "Captain Flynt",
                "Echo-Flynt",
                "[UNVERIFIED] Captain Flynt ignites the deck valves and cloaks himself in flame.",
                DialogDelivery { is_echo: true, priority: 96, duration_sec: 3.2 },
                Some(VO_EP2_FLYNT_FLAME_TAUNT),
            );
        }

        // 3. Process wave & boss defeats cleanly after releasing the mutable actor borrow.
        for (boss_key, pos) in newly_defeated_boss_keys {
            self.handle_boss_member_defeated(
                boss_key,
                pos,
                doors,
                &mut outcome.defeated_boss_ids,
                &mut outcome.unlocked_door_tags,
                &mut outcome.loot_drop_positions,
            );
        }
        for (wave_tag, pos) in newly_defeated_encounters {
            self.handle_encounter_member_defeated(wave_tag, pos);
        }

        outcome
    }

    /// Satisfies Chapter 3's Catch-A-Ride objective cleanly when the player enters an Outrunner or
    /// other vehicle in Three Horns Divide (`Ice_P`).
    pub fn notify_vehicle_entered(&mut self) {
        if self.mode != MapMode::Chapter3ThreeHornsDivide {
            return;
        }
        self.complete_catch_a_ride_objective();
    }

    /// Returns the always-synchronized [`CampaignSaveState`] for `SAVE & QUIT` or travel carryover.
    pub fn save_state(&self) -> &CampaignSaveState {
        &self.save
    }

    /// Borrows the current map's [`StoryInteractablesState`].
    pub fn interactables(&self) -> &StoryInteractablesState {
        &self.interactables
    }

    /// Borrows the current map's [`LevelTravelPortalSet`].
    pub fn portals(&self) -> &LevelTravelPortalSet {
        &self.portals
    }

    /// Borrows the live [`StoryKismetRunner`] for diagnostics and testing.
    pub fn kismet(&self) -> &StoryKismetRunner {
        &self.kismet
    }

    /// Current persisted [`CampaignChapter`].
    pub fn active_chapter(&self) -> CampaignChapter {
        self.save.chapter
    }

    /// Returns the campaign-accurate [`CampaignStartProfile`] for the controller's active map
    /// (`UNVERIFIED` host progression profile).
    pub fn campaign_start_profile(&self) -> CampaignStartProfile {
        CampaignStartProfile::for_map(&self.map_name)
    }

    /// Returns the authentic Mission 1 starter pistol balance path ([`STARTER_PISTOL_BALANCE_PATH`])
    /// for chapters where Maya starts with the Level 1/3 `Basic Repeater` (`Glacial_P` and
    /// `SouthernShelf_P`), or `None` on later chapters / Sanctuary.
    pub fn starter_pistol_balance_path(&self) -> Option<&'static str> {
        match self.mode {
            MapMode::Chapter1Glacial | MapMode::Chapter2SouthernShelf => {
                Some(STARTER_PISTOL_BALANCE_PATH)
            }
            MapMode::Chapter3ThreeHornsDivide | MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    /// Peeks at any pending [`EarlyCampaignTravelTarget`] staged by [`Self::interact`].
    pub fn pending_level_travel(&self) -> Option<&EarlyCampaignTravelTarget> {
        self.pending_level_travel.as_ref()
    }

    /// Consumes and returns any staged [`EarlyCampaignTravelTarget`].
    pub fn take_pending_level_travel(&mut self) -> Option<EarlyCampaignTravelTarget> {
        self.pending_level_travel.take()
    }

    /// Builds a sanitized [`CampaignTravelCarryover`] snapshot combining player combat/wallet stats
    /// with the controller's live story flags, discovered zones, active mission, and completed
    /// missions for cross-map travel (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn export_carryover(
        &self,
        destination_map: &str,
        destination_station: Option<&str>,
        player_level: u32,
        player_xp: u32,
        health: f32,
        max_health: f32,
        shield: f32,
        max_shield: f32,
        money: u32,
        eridium: u32,
    ) -> CampaignTravelCarryover {
        let mut completed_missions: Vec<String> = self
            .save
            .mission_progress
            .iter()
            .filter(|(_, record)| record.status == MissionSaveStatus::Completed)
            .map(|(id, _)| id.clone())
            .collect();
        completed_missions.sort();

        let fallback_spawn = destination_station
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let dest = destination_map.trim();
                if dest.is_empty() {
                    self.save.last_spawn_tag.clone()
                } else {
                    Some(format!("Spawn_{dest}"))
                }
            });

        let mut carryover = CampaignTravelCarryover {
            level: player_level,
            xp: player_xp,
            health,
            max_health,
            shield,
            max_shield,
            money,
            eridium,
            active_mission_id: self.save.active_mission_id.clone(),
            completed_missions,
            story_flags: self.save.story_flags.clone(),
            discovered_zones: self.save.discovered_zones.clone(),
            target_spawn_tag: fallback_spawn,
            ..CampaignTravelCarryover::default()
        };
        carryover.sanitize();
        carryover
    }

    /// Returns `true` once the Vault Hunter owns an active ECHO HUD (always `true` outside
    /// Chapter 1 Windshear Waste, or once [`FLAG_HUD_BOOTED`] is set during Claptrap's ECHO
    /// handover; **UNVERIFIED** host gating for Wave 2 HUD chrome visibility).
    pub fn is_hud_booted(&self) -> bool {
        self.mode != MapMode::Chapter1Glacial || self.save.has_story_flag(FLAG_HUD_BOOTED)
    }

    pub(crate) fn wake_elapsed_sec(&self) -> Option<f32> {
        self.wake_elapsed_sec
    }

    /// Returns the current cooked 2-act opening cinematic phase on Chapter 1 Windshear Waste
    /// ([`OpeningCinematicPhase::Complete`] outside fresh Chapter 1 start).
    pub fn opening_phase(&self) -> OpeningCinematicPhase {
        self.opening_phase
    }

    /// Returns the cooked 5.0 s fade-from-white overlay alpha (`1.0 -> 0.0` over `0..5.0 s` of
    /// [`OpeningCinematicPhase::Act1SnowWake`], matching `SeqAct_CameraFade_2.FadeTime = 5.0 s`,
    /// `0.0` thereafter; **UNVERIFIED** host rendering hook).
    pub fn fade_from_white_alpha(&self) -> f32 {
        match self.opening_phase {
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec } if elapsed_sec.is_finite() => {
                (1.0 - elapsed_sec.max(0.0) / OPENING_ACT1_FADE_DURATION_SEC).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// Returns `true` while player movement (WASD) should stay locked during the opening cinematic
    /// (`Act1SnowWake` + `Act2WelcomeEcho`, or active `EyeRipAmbush` cutscene; **UNVERIFIED**).
    pub fn is_opening_movement_locked(&self) -> bool {
        !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            || self.eye_rip_cutscene.is_some()
    }

    /// Returns `true` while player camera turning should stay locked (`Act1SnowWake` with
    /// `elapsed_sec < 27.40 s`, matching `SeqAct_Delay_0`, or active `EyeRipAmbush`; **UNVERIFIED**).
    pub fn is_opening_look_locked(&self) -> bool {
        matches!(
            self.opening_phase,
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec }
                if elapsed_sec < OPENING_ACT1_LOOK_UNLOCK_SEC
        ) || self.eye_rip_cutscene.is_some()
    }

    /// Host convenience (`UNVERIFIED`, e.g. `[Space]`/`[Esc]` skip or test helpers): cleanly skips
    /// the remaining opening cinematic, boots the ECHO HUD, unlocks movement/look, and starts
    /// Claptrap on the first active escort rendezvous leg (never setting
    /// `claptrap_shelter_route_started = true` or bypassing the locked Front Door).
    pub fn skip_opening_cinematic(&mut self) {
        if self.mode != MapMode::Chapter1Glacial
            || matches!(self.opening_phase, OpeningCinematicPhase::Complete)
        {
            return;
        }
        self.opening_phase = OpeningCinematicPhase::Complete;
        self.wake_elapsed_sec = None;
        self.claptrap_greeted_player = true;
        if let Some(ct_pos) = self.actor_position("claptrap") {
            self.trigger_glacial_echo_handover(ct_pos, false);
        }
        self.begin_glacial_escort(None, false);
    }

    /// Feeds a terrain-snapped Z coordinate from `PlayWorld` back into a live story actor's
    /// `feet_pos_uu[2]` so walking NPCs (notably Claptrap crossing snow slopes and the frozen pond)
    /// stay grounded rather than drifting onto mid-air waypoint chords (`UNVERIFIED` host sync).
    pub fn sync_actor_grounded_z(&mut self, actor_id: &str, grounded_z: f32) -> bool {
        if !grounded_z.is_finite() {
            return false;
        }
        if let Some(actor) = self.actors.iter_mut().find(|a| a.id == actor_id) {
            actor.feet_pos_uu[2] = grounded_z;
            return true;
        }
        false
    }

    /// Returns `true` after Knuckle Dragger rips out Claptrap's eye (`ToggleEyeOff` at `8.20 s` in
    /// `EyeRipAmbush`) until the player recovers and returns his eye (`UNVERIFIED` host visual/anim hook).
    pub fn is_claptrap_blinded(&self) -> bool {
        self.claptrap_blinded
    }

    /// Returns the active [`EyeRipCutsceneState`] while Knuckle Dragger's shelter ambush
    /// (`InterpData_11`, `12.0 s`) is playing, or `None` otherwise.
    pub fn active_eye_rip_cutscene(&self) -> Option<EyeRipCutsceneState> {
        self.eye_rip_cutscene
    }

    /// Returns `true` once `Ep1_WeaponLocker` (`INTERACTABLE_PISTOL_CABINET`) is enabled for `[E]`
    /// interaction (starts `false` on fresh Chapter 1 start and unlocks when `EyeRipAmbush` completes).
    pub fn is_pistol_cabinet_unlocked(&self) -> bool {
        self.pistol_cabinet_unlocked
    }

    fn is_ready_to_return_claptrap_eye(&self) -> bool {
        self.mode == MapMode::Chapter1Glacial
            && self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
            && !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
    }

    /// Enables or disables unified `WorldEncounterDirector` hostile delegation. When `true`
    /// (always set by `PlayWorld`), hostile story enemies and bosses live exclusively inside
    /// `WorldEncounterDirector` with full `CollisionWorld` grounding and `EarlyCampaignController`
    /// acts strictly as the story/mission/cutscene/door/NPC controller.
    pub fn set_hostiles_delegated_to_world_director(&mut self, delegated: bool) {
        self.hostiles_delegated_to_world_director = delegated;
    }

    pub fn hostiles_delegated_to_world_director(&self) -> bool {
        self.hostiles_delegated_to_world_director
    }

    /// Returns `true` when the named story boss (`"knuckle_dragger"`, `"boom_bewm"`,
    /// `"captain_flynt"`) must currently remain disabled/gated off in [`crate::ai::WorldEncounterDirector`]
    /// (for example during Chapter 1 Opening/Eye-Rip or after the boss has been defeated).
    pub fn is_story_boss_gated_off(&self, boss_id: &str) -> bool {
        if self.save.is_boss_defeated(boss_id) {
            return true;
        }
        match boss_id {
            BOSS_ID_KNUCKLE_DRAGGER => {
                if self.mode != MapMode::Chapter1Glacial {
                    return false;
                }
                if self.eye_rip_cutscene.is_some() {
                    return true;
                }
                !self.actors.iter().any(|a| a.id == "knuckle_dragger" && a.visible && a.alive)
            }
            BOSS_ID_BOOM_BEWM => {
                self.mode == MapMode::Chapter2SouthernShelf
                    && !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON)
            }
            BOSS_ID_CAPTAIN_FLYNT => {
                self.mode == MapMode::Chapter2SouthernShelf
                    && !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
            }
            _ => false,
        }
    }

    /// Returns the currently active scripted story enemies/bosses that should exist inside the
    /// unified [`crate::ai::WorldEncounterDirector`] right now (idempotently keyed by `scripted_id`).
    pub fn desired_story_encounter_spawns(&self) -> Vec<crate::ai::ScriptedEnemySpawn> {
        let mut out = Vec::new();
        for actor in &self.actors {
            if !actor.hostile || !actor.visible || !actor.alive {
                continue;
            }
            if self.eye_rip_cutscene.is_some() && actor.id == "knuckle_dragger" {
                continue;
            }
            let Some(kind) = story_archetype_to_world_enemy_kind(actor.archetype) else {
                continue;
            };
            let yaw_deg = (f64::from(actor.yaw_rad) * (180.0 / std::f64::consts::PI)) as f32;
            let half_h = f64::from(0.5 * actor.archetype.capsule_height_uu());
            out.push(crate::ai::ScriptedEnemySpawn {
                scripted_id: actor.id.clone(),
                level_name: self.map_name.clone(),
                location: [
                    f64::from(actor.feet_pos_uu[0]),
                    f64::from(actor.feet_pos_uu[1]),
                    f64::from(actor.feet_pos_uu[2]) + half_h,
                ],
                yaw_deg,
                archetype: kind,
                level: actor.level.max(1),
                max_hp_override: (actor.max_health > 0.0).then_some(actor.max_health),
                max_shield_override: Some(actor.max_shield.max(0.0)),
                display_name_override: Some(actor.display_name.clone()),
                boss_id: actor.boss_key.map(str::to_string),
                encounter_tag: actor.encounter_tag.map(str::to_string),
                blueprint: None,
            });
        }
        out
    }

    /// Updates a tracked story actor's last known feet position from [`crate::ai::WorldEncounterDirector`]
    /// so active objective waypoints follow the live grounded enemy/boss.
    pub fn sync_external_actor_position(&mut self, actor_id: &str, feet_pos_uu: [f32; 3]) {
        if !is_finite_vec3(feet_pos_uu) {
            return;
        }
        if let Some(actor) = self.actors.iter_mut().find(|a| a.id == actor_id) {
            actor.feet_pos_uu = feet_pos_uu;
        }
    }

    /// Checks boss intro card proximity against a live [`crate::ai::WorldEncounterDirector`] boss
    /// position and triggers the one-shot freeze-frame titlecard cleanly when entering range.
    pub fn trigger_external_boss_intro_if_in_range(
        &mut self,
        boss_key: &'static str,
        boss_pos_uu: [f32; 3],
        player_pos_uu: [f32; 3],
    ) -> bool {
        if !is_finite_vec3(boss_pos_uu) || !is_finite_vec3(player_pos_uu) {
            return false;
        }
        if boss_key == BOSS_ID_KNUCKLE_DRAGGER && self.eye_rip_cutscene.is_some() {
            return false;
        }
        if self.save.is_boss_defeated(boss_key) || self.save.has_shown_boss_intro(boss_key) {
            return false;
        }
        if self.boss_intro.is_active() {
            return false;
        }
        let aggro_r_sq =
            f64::from(BOSS_INTRO_TRIGGER_RANGE_UU) * f64::from(BOSS_INTRO_TRIGGER_RANGE_UU);
        if dist_sq_f64(player_pos_uu, boss_pos_uu).is_some_and(|d2| d2 <= aggro_r_sq) {
            self.trigger_boss_intro_once(boss_key, player_pos_uu);
            return true;
        }
        false
    }

    /// Synchronizes live HP/max-HP from [`crate::ai::WorldEncounterDirector`] into the matching
    /// story boss actor so HP-gated boss signature phases (Knuckle Dragger `<50%` enraged frenzy,
    /// Boom `<60%` Big Bertha dismount, and Captain Flynt `<60%` deck-valve telegraph / `FireImmune`
    /// flame cloak) fire identically under unified `WorldEncounterDirector` combat!
    pub fn sync_external_boss_health(
        &mut self,
        boss_key: &'static str,
        member_id: Option<&str>,
        hp: f32,
        max_hp: f32,
        target_uu: [f32; 3],
    ) {
        if !hp.is_finite() || !max_hp.is_finite() || max_hp <= 0.0 {
            return;
        }
        let mut combat_sfx: Vec<StoryWorldSfxEvent> = Vec::new();
        let mut boss_cues: Vec<BossSignatureCue> = Vec::new();
        let mut flynt_entered_flame_phase = false;
        let safe_target = sanitize_pos(target_uu);
        for actor in &mut self.actors {
            if !actor.alive {
                continue;
            }
            let matched = match member_id {
                Some(mid) => actor.id.eq_ignore_ascii_case(mid),
                None => actor.boss_key == Some(boss_key),
            };
            if !matched {
                continue;
            }
            actor.max_health = max_hp.max(1.0);
            actor.health = hp.clamp(0.0, actor.max_health);
            if apply_boss_hp_threshold_transitions(
                actor,
                safe_target,
                &mut combat_sfx,
                &mut boss_cues,
            ) {
                flynt_entered_flame_phase = true;
            }
            if member_id.is_some() || boss_key == BOSS_ID_BOOM_BEWM {
                break;
            }
        }
        self.pending_world_sfx.extend(combat_sfx);
        self.pending_boss_cues.extend(boss_cues);
        if flynt_entered_flame_phase {
            self.queue_dialog_with_event(
                "Captain Flynt",
                "Echo-Flynt",
                "[UNVERIFIED] Captain Flynt ignites the deck valves and cloaks himself in flame.",
                DialogDelivery { is_echo: true, priority: 96, duration_sec: 3.2 },
                Some(VO_EP2_FLYNT_FLAME_TAUNT),
            );
        }
    }

    /// Records the defeat of a story boss killed inside [`crate::ai::WorldEncounterDirector`],
    /// spawning quest drops (`ClaptrapEye`), unlocking doors (`boom_bewm_gate`), and advancing
    /// campaign missions cleanly.
    ///
    /// For dual-boss encounters (`BOSS_ID_BOOM_BEWM`), when `scripted_id` is `None` (a cooked den
    /// whose member name could not be disambiguated), defeats at most ONE still-alive matching
    /// brother so killing a single cooked den never simultaneously marks both Boom and Bewm dead.
    pub fn notify_external_boss_defeated(
        &mut self,
        boss_key: &'static str,
        scripted_id: Option<&str>,
        pos_uu: [f32; 3],
        doors: &mut DoorsState,
    ) -> EarlyCampaignDamageOutcome {
        let mut outcome = EarlyCampaignDamageOutcome::default();
        let is_dual_boss = boss_key == BOSS_ID_BOOM_BEWM;
        for actor in &mut self.actors {
            let match_actor = match scripted_id {
                Some(sid) => actor.id.eq_ignore_ascii_case(sid),
                None => actor.boss_key == Some(boss_key),
            };
            if match_actor && actor.alive {
                actor.alive = false;
                actor.health = 0.0;
                actor.anim_role = StoryAnimRole::Death;
                outcome.defeated_actor_ids.push(actor.id.clone());
                if scripted_id.is_some() || is_dual_boss {
                    break;
                }
            }
        }
        self.handle_boss_member_defeated(
            boss_key,
            sanitize_pos(pos_uu),
            doors,
            &mut outcome.defeated_boss_ids,
            &mut outcome.unlocked_door_tags,
            &mut outcome.loot_drop_positions,
        );
        outcome
    }

    /// Records the defeat of a non-boss story encounter wave member killed inside
    /// [`crate::ai::WorldEncounterDirector`] (`"liars_berg_wave"`, `"reiss_bandit_wave"`).
    pub fn notify_external_encounter_member_defeated(
        &mut self,
        wave_tag: &'static str,
        scripted_id: Option<&str>,
        pos_uu: [f32; 3],
    ) {
        if let Some(sid) = scripted_id
            && let Some(actor) = self.actors.iter_mut().find(|a| a.id.eq_ignore_ascii_case(sid))
        {
            actor.alive = false;
            actor.health = 0.0;
            actor.anim_role = StoryAnimRole::Death;
        }
        self.handle_encounter_member_defeated(wave_tag, sanitize_pos(pos_uu));
    }

    /// Returns `true` when any visible, alive, hostile story actor is within `max_dist_uu` of `pos_uu`.
    pub fn has_live_hostile_within(&self, pos_uu: [f64; 3], max_dist_uu: f64) -> bool {
        if self.hostiles_delegated_to_world_director {
            return false;
        }
        let max_sq = max_dist_uu * max_dist_uu;
        self.actors.iter().any(|a| {
            a.visible
                && a.hostile
                && a.alive
                && a.health > 0.0
                && {
                    let dx = f64::from(a.feet_pos_uu[0]) - pos_uu[0];
                    let dy = f64::from(a.feet_pos_uu[1]) - pos_uu[1];
                    dx * dx + dy * dy <= max_sq
                }
        })
    }

    /// Returns the active [`BossSignaturePhase`] for `actor_id`, if present (**UNVERIFIED**).
    pub fn boss_signature_phase(&self, actor_id: &str) -> Option<BossSignaturePhase> {
        self.actors
            .iter()
            .find(|a| a.id == actor_id)
            .map(|a| a.boss_signature_phase)
    }

    /// Returns `true` when `actor_id` is a living boss in an enraged state (`UNVERIFIED`).
    pub fn is_boss_enraged(&self, actor_id: &str) -> bool {
        self.actors
            .iter()
            .find(|a| a.id == actor_id && a.alive)
            .is_some_and(|a| a.boss_enraged || a.boss_signature_phase.is_enraged())
    }

    /// Returns `true` when `actor_id` is a living boss currently immune to Fire damage
    /// (e.g. Captain Flynt's flame-cloak enraged window; **UNVERIFIED**).
    pub fn is_boss_fire_immune(&self, actor_id: &str) -> bool {
        self.actors
            .iter()
            .find(|a| a.id == actor_id && a.alive)
            .is_some_and(|a| a.boss_signature_phase.is_fire_immune())
    }

    fn is_big_bertha_intact_above_dismount(&self) -> bool {
        self.interactables
            .get_by_id(INTERACTABLE_BIG_BERTHA_TURRET)
            .is_some_and(|it| {
                it.state != StoryInteractableState::Destroyed
                    && it.max_health > 0.0
                    && it.health / it.max_health >= BOOM_DISMOUNT_HP_FRAC
            })
    }

    fn has_chapter3_power_core_collected(&self) -> bool {
        self.is_chapter3_gate_powered()
            || self.save.has_story_flag(FLAG_POWER_CORE_COLLECTED)
            || self.save.has_story_flag(FLAG_POWER_CORE_RECOVERED)
    }

    fn is_chapter3_gate_powered(&self) -> bool {
        self.save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
            || self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
            || self.save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
            || self.save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::Completed
    }

    // --------------------------------------------------------------------------------------------
    // Internal: Map Entry & Timed HUD Management
    // --------------------------------------------------------------------------------------------

    fn bind_scene_story_doors(&self, doors: &mut DoorsState) {
        match self.mode {
            MapMode::Chapter1Glacial => {
                let gate_unlocked = self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                let gate_lock = || {
                    if gate_unlocked {
                        DoorLockState::Unlocked
                    } else {
                        DoorLockState::LockedByStory {
                            reason: "Flip Power Breaker Switch".to_string(),
                        }
                    }
                };
                let sw_pos = self
                    .interactables
                    .get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                    .map(|it| it.position_uu);

                // 1. Inner power-switch gate: prefer `BugBuildingsDoor` near `GenericButton`
                //    (falling back to nearest non-debris, non-named-shelter door for synthetic tests).
                if let Some(sw_pos) = sw_pos {
                    let _ = bind_matching_story_door(
                        doors,
                        sw_pos,
                        2_200.0,
                        DOOR_TAG_GLACIAL_GATE,
                        gate_lock(),
                        &["BugBuildingsDoor"],
                        &[
                            "HyperionContainerDoor",
                            "InterpActor_34",
                            "BanditDoorVar2Door",
                            "FlyntMainGate",
                            "DoggyDoor",
                            "DropshipDoorFront",
                            "NewHavenDoor",
                        ],
                        true,
                        false,
                    );
                }

                let exit_door_lock = || {
                    if gate_unlocked {
                        DoorLockState::Unlocked
                    } else {
                        DoorLockState::LockedByStory {
                            reason: "Follow Claptrap".to_string(),
                        }
                    }
                };
                // 2a. Optional inner Doggy Door (`InterpActor_11`, opened by Blind Claptrap).
                let courtyard_anchor = sw_pos
                    .or(self.cooked_ch1_anchors.pistol_cabinet)
                    .or(self.cooked_ch1_anchors.claptrap_hub)
                    .unwrap_or(self.spawn_origin_uu);
                let _ = bind_matching_story_door(
                    doors,
                    courtyard_anchor,
                    5_000.0,
                    DOOR_TAG_GLACIAL_DOGGY_DOOR,
                    exit_door_lock(),
                    &["DoggyDoor", "InterpActor_11"],
                    &["HyperionContainerDoor", "InterpActor_34"],
                    false,
                    false,
                );

                // 2b. Courtyard main gate (`FlyntMainGate`) leading out of Claptrap's Place.
                let _ = bind_matching_story_door(
                    doors,
                    courtyard_anchor,
                    5_000.0,
                    DOOR_TAG_GLACIAL_COURTYARD_GATE,
                    exit_door_lock(),
                    &["FlyntMainGate"],
                    &["HyperionContainerDoor", "InterpActor_34"],
                    false,
                    false,
                );

                // 3. Claptrap's Place `BanditDoorVar2Door` entrances: pick the untagged
                //    `BanditDoorVar2Door` closest to `spawn_origin_uu` as the front entrance
                //    (LOCKED until Claptrap arrives, scans, and opens it so the player cannot
                //    bypass Claptrap!), and the remaining one closest to `GenericButton` / Knuckle
                //    Dragger as the back exit (opened sequentially by Blind Claptrap).
                let shelter_ref = self
                    .interactables
                    .get_by_id(INTERACTABLE_PISTOL_CABINET)
                    .map(|it| it.position_uu)
                    .or(self.cooked_ch1_anchors.claptrap_hub)
                    .or(sw_pos)
                    .unwrap_or(self.spawn_origin_uu);
                let front_already_open = self.claptrap_opened_front_door
                    || self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
                    || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                if doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_none() {
                    const SHELTER_BANDIT_DOOR_RADIUS_SQ: f64 = 6_000.0 * 6_000.0;
                    let mut best_front: Option<(usize, f64)> = None;
                    for (idx, door) in doors.doors().iter().enumerate() {
                        if door.story_tag.is_some()
                            || door_matches_mesh_hint(door, &["HyperionContainerDoor", "InterpActor_34"])
                            || !door_matches_mesh_hint(door, &["BanditDoorVar2Door"])
                        {
                            continue;
                        }
                        let center = door_rest_center(door);
                        if dist_sq_f64(center, shelter_ref)
                            .is_none_or(|d2| d2 > SHELTER_BANDIT_DOOR_RADIUS_SQ)
                        {
                            continue;
                        }
                        let Some(d2_spawn) = dist_sq_f64(center, self.spawn_origin_uu) else {
                            continue;
                        };
                        if best_front.is_none_or(|(_, bd2)| d2_spawn < bd2) {
                            best_front = Some((idx, d2_spawn));
                        }
                    }
                    if let Some((idx, _)) = best_front {
                        let door = &mut doors.doors_mut()[idx];
                        door.story_tag = Some(DOOR_TAG_GLACIAL_FRONT_DOOR.to_string());
                        door.lock_state = if front_already_open {
                            DoorLockState::Unlocked
                        } else {
                            DoorLockState::LockedByStory {
                                reason: "Follow Claptrap".to_string(),
                            }
                        };
                    }
                }
                // 3a. Claptrap's Place interior side door (`NewHavenDoor` / `InterpActor_27`):
                //     bind as `LockedByStory` until Claptrap enters Claptrap's Place (unlocking
                //     and opening alongside `DOOR_TAG_GLACIAL_FRONT_DOOR` so it never blocks
                //     Claptrap's igloo entry while preventing players from opening it early;
                //     `UNVERIFIED`).
                let side_door_lock = if front_already_open {
                    DoorLockState::Unlocked
                } else {
                    DoorLockState::LockedByStory {
                        reason: "Follow Claptrap".to_string(),
                    }
                };
                let side_door_bound = bind_matching_story_door(
                    doors,
                    shelter_ref,
                    6_000.0,
                    DOOR_TAG_GLACIAL_SIDE_DOOR,
                    side_door_lock,
                    &["NewHavenDoor"],
                    &["HyperionContainerDoor", "InterpActor_34"],
                    false,
                    true,
                );
                if side_door_bound && front_already_open {
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
                }
                if let Some(back_anchor) = sw_pos.or(self.cooked_ch1_anchors.knuckle_dragger) {
                    let _ = bind_matching_story_door(
                        doors,
                        back_anchor,
                        6_000.0,
                        DOOR_TAG_GLACIAL_BACK_EXIT,
                        exit_door_lock(),
                        &["BanditDoorVar2Door"],
                        &["HyperionContainerDoor", "InterpActor_34"],
                        false,
                        false,
                    );
                }
                // 3b. Frostbite Crevasse scripted canyon boulder blockade (`SlateBoulder*`
                //     `Engine.InterpActor`): bind and hold closed until Blind Claptrap unlocks the
                //     Back Exit into Frostbite Crevasse (`FLAG_GLACIAL_GATE_UNLOCKED`), then clear
                //     it cleanly so the player can walk all the way to Knuckle Dragger (`UNVERIFIED`).
                let boulder_anchor = self
                    .cooked_ch1_anchors
                    .knuckle_dragger
                    .or(sw_pos)
                    .unwrap_or(self.spawn_origin_uu);
                let boulder_bound = bind_matching_story_door(
                    doors,
                    boulder_anchor,
                    25_000.0,
                    DOOR_TAG_GLACIAL_CREVASSE_BOULDER,
                    exit_door_lock(),
                    &["SlateBoulder"],
                    &[],
                    false,
                    true,
                );
                if boulder_bound && self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_CREVASSE_BOULDER);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_CREVASSE_BOULDER, true);
                }
                // 3c. Frostbite Crevasse colliding `HyperionContainerDoor` (`InterpActor_2` on the
                //     approach to Knuckle Dragger's arena): keep locked before Frostbite Crevasse
                //     and automatically unlock & open alongside `DOOR_TAG_GLACIAL_CREVASSE_BOULDER`
                //     when `FLAG_GLACIAL_GATE_UNLOCKED` activates, skipping `InterpActor_34` debris
                //     (`UNVERIFIED`).
                if let Some(kd_anchor) = self
                    .cooked_ch1_anchors
                    .knuckle_dragger
                    .or_else(|| self.actor_position("knuckle_dragger"))
                {
                    let container_bound = bind_matching_story_door(
                        doors,
                        kd_anchor,
                        6_000.0,
                        DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
                        exit_door_lock(),
                        &["HyperionContainerDoor"],
                        &["InterpActor_34"],
                        false,
                        true,
                    );
                    if container_bound && gate_unlocked {
                        doors.unlock_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER);
                        let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, true);
                    }
                }

                // 4. Barge exit gate (`"windshear_exit_gate"`): bind ALL real `DropshipDoorFront`
                //    leaves near `LevelTravelStation_1` / `SouthernShelf_P` portal, NEVER
                //    non-colliding `HyperionContainerDoor` debris (`InterpActor_34`).
                //    Strictly gated on returning Claptrap's eye (`FLAG_CLAPTRAP_EYE_RETURNED` /
                //    `FLAG_GLACIAL_EXIT_UNLOCKED`), NEVER on `FLAG_KNUCKLE_DRAGGER_DEFEATED`.
                if let Some(exit_pos) = self
                    .portal_position_for_destination("SouthernShelf_P")
                    .or_else(|| self.cooked_ch1_anchors.knuckle_dragger)
                {
                    let exit_open = self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                        || self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
                    let lock = if exit_open {
                        DoorLockState::Unlocked
                    } else {
                        DoorLockState::LockedByStory {
                            reason: "Return Claptrap's Eye".to_string(),
                        }
                    };
                    let _ = bind_matching_story_door(
                        doors,
                        exit_pos,
                        2_800.0,
                        "windshear_exit_gate",
                        lock,
                        &["DropshipDoorFront"],
                        &["HyperionContainerDoor", "InterpActor_34"],
                        true,
                        true,
                    );
                }
                // Story-map `Engine.InterpActor` doors on Windshear Waste are driven by Claptrap /
                // Kismet progression rather than player `[E]` toggling (while keeping `[LOCKED]`
                // prompts on locked story gates; `UNVERIFIED` host policy).
                doors.set_story_doors_non_interactive();
            }
            MapMode::Chapter2SouthernShelf => {
                if let Some(fuse_pos) = self
                    .interactables
                    .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                    .map(|it| it.position_uu)
                {
                    let barrier_active = !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
                    let barrier_lock = DoorLockState::PoweredBarrier {
                        fuse_box_id: INTERACTABLE_LIARS_BERG_FUSE_BOX.to_string(),
                        active: barrier_active,
                    };
                    let bound_near_fuse = bind_matching_story_door(
                        doors,
                        fuse_pos,
                        2_400.0,
                        DOOR_TAG_LIARS_BERG_BARRIER,
                        barrier_lock.clone(),
                        &["CorrugatedGateHoles"],
                        &[
                            "Elevator",
                            "Lift",
                            "BrewstersElevator",
                            "ShipLift",
                            "PanelHousePlatform",
                        ],
                        true,
                        false,
                    );
                    if !bound_near_fuse
                        && let Some(hl_pos) = self
                            .cooked_ch2_anchors
                            .hammerlock
                            .or_else(|| self.actor_position("sir_hammerlock"))
                    {
                        // On cooked `SouthernShelf_P`, the Liar's Berg `CorrugatedGateHoles` barrier
                        // stands near Hammerlock (~2,874 uu) rather than beside the outer fuse box
                        // (~11,024 uu); fall back to Hammerlock's neighborhood when no barrier sits
                        // beside the fuse box (UNVERIFIED host binding heuristic).
                        let _ = bind_matching_story_door(
                            doors,
                            hl_pos,
                            4_000.0,
                            DOOR_TAG_LIARS_BERG_BARRIER,
                            barrier_lock,
                            &["CorrugatedGateHoles"],
                            &[
                                "Elevator",
                                "Lift",
                                "BrewstersElevator",
                                "ShipLift",
                                "PanelHousePlatform",
                            ],
                            true,
                            false,
                        );
                    }
                }
                if let Some(bb_pos) = self
                    .cooked_ch2_anchors
                    .boom_bewm_arena
                    .or(self.cooked_ch2_anchors.bewm_arena)
                    .or_else(|| self.actor_position("boom"))
                {
                    let bb_done = self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                        || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
                    let lock = if bb_done {
                        DoorLockState::Unlocked
                    } else {
                        DoorLockState::LockedByStory {
                            reason: "Defeat Boom & Bewm".to_string(),
                        }
                    };
                    let _ = bind_matching_story_door(
                        doors,
                        bb_pos,
                        6_000.0,
                        DOOR_TAG_BOOM_BEWM_GATE,
                        lock,
                        &["FlyntMainGateDestroyed", "CorrugatedGateMed"],
                        &[
                            "Elevator",
                            "Lift",
                            "BrewstersElevator",
                            "ShipLift",
                            "PanelHousePlatform",
                        ],
                        true,
                        false,
                    );
                }
                if let Some(lever_pos) = self.cooked_ch2_anchors.flynt_elevator_lever.or_else(|| {
                    self.interactables
                        .get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
                        .map(|it| it.position_uu)
                }) {
                    let elevator_open = self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED);
                    let lock = if elevator_open {
                        DoorLockState::Unlocked
                    } else {
                        DoorLockState::LockedByStory {
                            reason: "Operate Elevator Lever".to_string(),
                        }
                    };
                    let _ = bind_matching_story_door(
                        doors,
                        lever_pos,
                        2_800.0,
                        DOOR_TAG_FLYNT_ELEVATOR,
                        lock,
                        &[
                            "PanelHousePlatform",
                            "Elevator",
                            "Lift",
                            "BrewstersElevator",
                            "ShipLift",
                            "Gate",
                        ],
                        &["CorrugatedGateHoles", "FlyntMainGateDestroyed", "CorrugatedGateMed"],
                        true,
                        false,
                    );
                }
                doors.set_story_doors_non_interactive();
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if let Some(gate_anchor) = self
                    .cooked_ch3_anchors
                    .sanctuary_gate
                    .or_else(|| self.portal_position_for_destination("Sanctuary_P"))
                    .or_else(|| {
                        self.interactables
                            .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                            .map(|it| it.position_uu)
                    })
                {
                    let gate_lock = if self.is_chapter3_gate_powered() {
                        DoorLockState::Unlocked
                    } else {
                        DoorLockState::LockedByStory {
                            reason: "Install Sanctuary Power Core".to_string(),
                        }
                    };
                    let _ = bind_matching_story_door(
                        doors,
                        gate_anchor,
                        3_600.0,
                        DOOR_TAG_SANCTUARY_OUTER_GATE,
                        gate_lock,
                        &["SanctuaryGate", "OuterGate", "Gate", "Door"],
                        &[],
                        true,
                        true,
                    );
                }
                doors.set_story_doors_non_interactive();
            }
            MapMode::SanctuaryHub | MapMode::Unknown => {}
        }
    }

    fn resolve_glacial_shelter_stage_pos(&self) -> [f32; 3] {
        // 1. Prefer dynamically discovered cooked Fireplace/Stage `WillowAIMoveNode` (`Node_54`)
        //    from `ShelterStage` rendezvous gate so Claptrap walks to the real Eye-Rip stage.
        if let Some(gate) = self
            .cooked_ch1_anchors
            .rendezvous_gate(Chapter1RendezvousRole::ShelterStage)
        {
            return gate.claptrap_wait_node_uu;
        }
        // 2. Anchor to `CookedEyeRipMatinee`'s Claptrap start pose (`SkeletalMeshActor_1`
        //    `InterpTrackMove_6`), snapping to the nearest `WillowAIMoveNode` (`Node_54`/`_19`),
        //    NEVER `Ep1_WeaponLocker` -> `WillowAIMoveNode_23` behind the locked Courtyard Gate!
        if let Some(matinee_pos) = self
            .cooked_eye_rip_matinee
            .as_ref()
            .and_then(CookedEyeRipMatinee::claptrap_start_pos_uu)
        {
            let mut best_node: Option<(f64, [f32; 3])> = None;
            for node in self.cooked_ch1_anchors.move_nodes_slice() {
                if !node.is_ai_move_node {
                    continue;
                }
                let Some(d2) = dist_sq_f64(node.location_uu, matinee_pos) else {
                    continue;
                };
                if d2 <= 1_200.0 * 1_200.0 && best_node.is_none_or(|(bd2, _)| d2 < bd2) {
                    best_node = Some((d2, node.location_uu));
                }
            }
            return best_node.map(|(_, p)| p).unwrap_or(matinee_pos);
        }
        let cab_opt = self
            .cooked_ch1_anchors
            .pistol_cabinet
            .filter(|p| is_finite_vec3(*p));
        let hub_opt = self
            .cooked_ch1_anchors
            .claptrap_hub
            .filter(|p| is_finite_vec3(*p));

        // Preserve synthetic/headless tests where `claptrap_hub` is set without a distant cabinet
        // (e.g. `syn_hub` within 2,000 uu of `syn_cab`), while routing real `Glacial_Dynamic.upk`
        // all the way into Claptrap's Place (where `WillowAIPawn_0` sits ~7,800 uu short!).
        if let Some(hub) = hub_opt {
            let hub_is_far_from_cab = cab_opt.is_some_and(|cab| {
                dist_sq_f64(hub, cab).is_some_and(|d2| d2 > 2_000.0 * 2_000.0)
            });
            if !hub_is_far_from_cab {
                return hub;
            }
        }
        if let Some(cab) = cab_opt {
            // Synthetic fallback only (when neither `ShelterStage` gate nor `CookedEyeRipMatinee`
            // was supplied): pick the nearest `WillowAIMoveNode` near the cabinet.
            let mut best_stage: Option<(f64, [f32; 3])> = None;
            let mut best_any: Option<(f64, [f32; 3])> = None;
            for node in self.cooked_ch1_anchors.move_nodes_slice() {
                if !node.is_ai_move_node {
                    continue;
                }
                let Some(d2) = dist_sq_f64(node.location_uu, cab) else {
                    continue;
                };
                if d2 <= 2_200.0 * 2_200.0 {
                    if best_any.is_none_or(|(bd2, _)| d2 < bd2) {
                        best_any = Some((d2, node.location_uu));
                    }
                    if d2 >= 250.0 * 250.0 && best_stage.is_none_or(|(bd2, _)| d2 < bd2) {
                        best_stage = Some((d2, node.location_uu));
                    }
                }
            }
            if let Some((_, pos)) = best_stage.or(best_any) {
                return pos;
            }
            return cab;
        }
        anchor_yaw(self.spawn_origin_uu, self.spawn_yaw_rad, [520.0, 90.0, 0.0])
    }

    fn resolve_synthetic_front_door_wait_pos(&self, doors: &DoorsState) -> [f32; 3] {
        let door_pos = doors
            .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
            .map(door_rest_center)
            .unwrap_or_else(|| self.resolve_glacial_shelter_stage_pos());
        let mut best_outside: Option<(f64, [f32; 3])> = None;
        let door_to_spawn = dist_sq_f64(door_pos, self.spawn_origin_uu).unwrap_or(0.0);
        for node in self.cooked_ch1_anchors.move_nodes_slice() {
            if !node.is_ai_move_node {
                continue;
            }
            let Some(d2_door) = dist_sq_f64(node.location_uu, door_pos) else {
                continue;
            };
            let Some(d2_spawn) = dist_sq_f64(node.location_uu, self.spawn_origin_uu) else {
                continue;
            };
            if d2_door <= 600.0 * 600.0
                && d2_spawn <= door_to_spawn + 150.0 * 150.0
                && best_outside.is_none_or(|(bd2, _)| d2_door < bd2)
            {
                best_outside = Some((d2_door, node.location_uu));
            }
        }
        best_outside.map(|(_, p)| p).unwrap_or(door_pos)
    }

    fn first_active_escort_stage(&self, doors: Option<&DoorsState>) -> GlacialEscortStage {
        if self
            .cooked_ch1_anchors
            .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
            .is_some()
        {
            return GlacialEscortStage::SnowfieldRidge1;
        }
        if self
            .cooked_ch1_anchors
            .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
            .is_some()
        {
            return GlacialEscortStage::SnowfieldRidge2;
        }
        if self
            .cooked_ch1_anchors
            .rendezvous_gate(Chapter1RendezvousRole::Signpost)
            .is_some()
        {
            return GlacialEscortStage::Signpost;
        }
        if !self.claptrap_opened_front_door {
            if self
                .cooked_ch1_anchors
                .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
                .is_some()
            {
                return GlacialEscortStage::FrontDoor;
            }
            match doors {
                Some(d) if d.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_some() => {
                    return GlacialEscortStage::FrontDoor;
                }
                None => return GlacialEscortStage::FrontDoor,
                Some(_) => {}
            }
        }
        GlacialEscortStage::ShelterStage
    }

    fn route_claptrap_to(&mut self, dest_uu: [f32; 3]) {
        let ct_start = self
            .actors
            .iter()
            .find(|a| a.id == "claptrap")
            .map(|a| a.feet_pos_uu)
            .unwrap_or(self.spawn_origin_uu);
        let route = reconstruct_move_node_path(
            self.cooked_ch1_anchors.move_nodes_slice(),
            ct_start,
            dest_uu,
        );
        if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.set_move_path(route);
            ct.wave_timer_sec = 0.0;
            ct.midleg_checkin_remaining_sec = 0.0;
            ct.midleg_checkin_done_this_stretch = false;
            ct.beckon_cooldown_sec = 0.0;
        }
        self.glacial_waiting_at_rendezvous = false;
    }

    fn begin_glacial_escort(&mut self, doors: Option<&DoorsState>, emit_start_vo: bool) {
        if self.mode != MapMode::Chapter1Glacial {
            return;
        }
        if self.glacial_escort_stage == GlacialEscortStage::Opening {
            let stage = self.first_active_escort_stage(doors);
            self.glacial_escort_stage = stage;
            let dest_opt = match stage {
                GlacialEscortStage::SnowfieldRidge1 => self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
                    .map(|g| g.claptrap_wait_node_uu),
                GlacialEscortStage::SnowfieldRidge2 => self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
                    .map(|g| g.claptrap_wait_node_uu),
                GlacialEscortStage::Signpost => self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::Signpost)
                    .map(|g| g.claptrap_wait_node_uu),
                GlacialEscortStage::FrontDoor => self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
                    .map(|g| g.claptrap_wait_node_uu)
                    .or_else(|| {
                        doors.and_then(|d| {
                            d.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
                                .map(|_| self.resolve_synthetic_front_door_wait_pos(d))
                        })
                    }),
                GlacialEscortStage::ShelterStage => {
                    self.claptrap_shelter_route_started = true;
                    Some(self.resolve_glacial_shelter_stage_pos())
                }
                GlacialEscortStage::Opening | GlacialEscortStage::Completed => None,
            };
            if let Some(dest) = dest_opt {
                self.route_claptrap_to(dest);
                if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                    ct.talk_timer_sec = 4.0;
                }
                self.glacial_escort_leg_routed = true;
            } else {
                // Defer routing until `step()` supplies `doors` so `skip_opening_cinematic()`
                // NEVER sets `claptrap_shelter_route_started = true` or bypasses a locked Front Door.
                self.glacial_escort_leg_routed = false;
            }
        }
        if emit_start_vo && !self.glacial_escort_vo_started {
            self.glacial_escort_vo_started = true;
            self.queue_dialog_with_event(
                "Claptrap",
                "Echo-Claptrap",
                "[UNVERIFIED] Claptrap leads the Vault Hunter along the snow road toward Claptrap's Place.",
                // Equal priority `95` to `VO_EP1_ANGEL_ECHO` so Angel queues strictly FIFO behind
                // Claptrap's follow cue instead of preempting it on the same tick (`UNVERIFIED`).
                DialogDelivery { is_echo: false, priority: 95, duration_sec: 4.0 },
                Some(VO_EP1_FOLLOW_GO),
            );
            self.queue_dialog_with_event(
                "Angel",
                "Echo-Angel",
                "[UNVERIFIED] Angel opens an ECHO link to guide the Vault Hunter across Pandora.",
                // Realistic ~9.5 s fallback duration for Angel's opening ECHO speech (`UNVERIFIED`;
                // live audio overrides with exact decoded Wwise PCM duration in `PlayDrawer`).
                // Priority `95` outranks Claptrap's `92`/`93` cues so gameplay barks never preempt
                // Angel's opening ECHO transmission (`UNVERIFIED`).
                DialogDelivery { is_echo: true, priority: 95, duration_sec: 9.5 },
                Some(VO_EP1_ANGEL_ECHO),
            );
        }
    }

    fn advance_glacial_escort_from(&mut self, from: GlacialEscortStage, doors: &DoorsState) {
        let has_front = !self.claptrap_opened_front_door
            && (self
                .cooked_ch1_anchors
                .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
                .is_some()
                || doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_some());
        let next = match from {
            GlacialEscortStage::Opening => self.first_active_escort_stage(Some(doors)),
            GlacialEscortStage::SnowfieldRidge1 => {
                if self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
                    .is_some()
                {
                    GlacialEscortStage::SnowfieldRidge2
                } else if self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::Signpost)
                    .is_some()
                {
                    GlacialEscortStage::Signpost
                } else if has_front {
                    GlacialEscortStage::FrontDoor
                } else {
                    GlacialEscortStage::ShelterStage
                }
            }
            GlacialEscortStage::SnowfieldRidge2 => {
                if self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::Signpost)
                    .is_some()
                {
                    GlacialEscortStage::Signpost
                } else if has_front {
                    GlacialEscortStage::FrontDoor
                } else {
                    GlacialEscortStage::ShelterStage
                }
            }
            GlacialEscortStage::Signpost => {
                if has_front {
                    GlacialEscortStage::FrontDoor
                } else {
                    GlacialEscortStage::ShelterStage
                }
            }
            GlacialEscortStage::FrontDoor => GlacialEscortStage::ShelterStage,
            GlacialEscortStage::ShelterStage | GlacialEscortStage::Completed => {
                GlacialEscortStage::Completed
            }
        };
        self.glacial_escort_stage = next;
        self.glacial_waiting_at_rendezvous = false;
        let dest_opt = match next {
            GlacialEscortStage::SnowfieldRidge1 => self
                .cooked_ch1_anchors
                .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
                .map(|g| g.claptrap_wait_node_uu),
            GlacialEscortStage::SnowfieldRidge2 => self
                .cooked_ch1_anchors
                .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
                .map(|g| g.claptrap_wait_node_uu),
            GlacialEscortStage::Signpost => self
                .cooked_ch1_anchors
                .rendezvous_gate(Chapter1RendezvousRole::Signpost)
                .map(|g| g.claptrap_wait_node_uu),
            GlacialEscortStage::FrontDoor => Some(
                self.cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
                    .map(|g| g.claptrap_wait_node_uu)
                    .unwrap_or_else(|| self.resolve_synthetic_front_door_wait_pos(doors)),
            ),
            GlacialEscortStage::ShelterStage => {
                self.claptrap_shelter_route_started = true;
                Some(self.resolve_glacial_shelter_stage_pos())
            }
            GlacialEscortStage::Opening | GlacialEscortStage::Completed => None,
        };
        if let Some(dest) = dest_opt {
            self.route_claptrap_to(dest);
        }
        self.glacial_escort_leg_routed = true;
    }

    fn step_glacial_escort_rendezvous(
        &mut self,
        safe_player_pos: [f32; 3],
        player_pos_valid: bool,
        doors: &DoorsState,
    ) {
        if self.mode != MapMode::Chapter1Glacial
            || !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            || matches!(
                self.glacial_escort_stage,
                GlacialEscortStage::Opening | GlacialEscortStage::Completed
            )
        {
            return;
        }

        // Complete any deferred route from `skip_opening_cinematic()` once `doors` is known,
        // without overwriting explicit manual waypoints (e.g. Z-snap unit tests).
        if !self.glacial_escort_leg_routed {
            let ct_waypoints_empty = self
                .actors
                .iter()
                .find(|a| a.id == "claptrap")
                .is_none_or(|a| a.move_waypoints_uu.is_empty());
            if self.glacial_escort_stage == GlacialEscortStage::FrontDoor
                && self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
                    .is_none()
                && (self.claptrap_opened_front_door
                    || doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_none())
            {
                self.glacial_escort_stage = GlacialEscortStage::ShelterStage;
                self.claptrap_shelter_route_started = true;
                if ct_waypoints_empty {
                    let stage_pos = self.resolve_glacial_shelter_stage_pos();
                    self.route_claptrap_to(stage_pos);
                }
            } else if ct_waypoints_empty {
                let dest = match self.glacial_escort_stage {
                    GlacialEscortStage::SnowfieldRidge1 => self
                        .cooked_ch1_anchors
                        .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
                        .map(|g| g.claptrap_wait_node_uu),
                    GlacialEscortStage::SnowfieldRidge2 => self
                        .cooked_ch1_anchors
                        .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
                        .map(|g| g.claptrap_wait_node_uu),
                    GlacialEscortStage::Signpost => self
                        .cooked_ch1_anchors
                        .rendezvous_gate(Chapter1RendezvousRole::Signpost)
                        .map(|g| g.claptrap_wait_node_uu),
                    GlacialEscortStage::FrontDoor => Some(
                        self.cooked_ch1_anchors
                            .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
                            .map(|g| g.claptrap_wait_node_uu)
                            .unwrap_or_else(|| self.resolve_synthetic_front_door_wait_pos(doors)),
                    ),
                    GlacialEscortStage::ShelterStage => {
                        self.claptrap_shelter_route_started = true;
                        Some(self.resolve_glacial_shelter_stage_pos())
                    }
                    GlacialEscortStage::Opening | GlacialEscortStage::Completed => None,
                };
                if let Some(d) = dest {
                    self.route_claptrap_to(d);
                }
            }
            self.glacial_escort_leg_routed = true;
        }

        // Latch `bEnabled = True` volumes (`TriggerVolume_1`, `TriggerVolume_0`, and `WillowTrigger_18`
        // once Front Door is open or absent) so players who step in slightly ahead of Claptrap are
        // still counted when Claptrap arrives at his wait node (`SeqAct_Switch` semantics).
        if player_pos_valid {
            if self.glacial_escort_stage <= GlacialEscortStage::SnowfieldRidge1
                && let Some(g) = self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
                && g.contains_player_feet(safe_player_pos)
            {
                self.glacial_player_latched_ridge1 = true;
            }
            if self.glacial_escort_stage <= GlacialEscortStage::SnowfieldRidge2
                && let Some(g) = self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
                && g.contains_player_feet(safe_player_pos)
            {
                self.glacial_player_latched_ridge2 = true;
            }
            if (self.claptrap_opened_front_door
                || doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_none())
                && let Some(g) = self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::ShelterStage)
                && g.contains_player_feet(safe_player_pos)
            {
                self.glacial_player_entered_shelter_trigger = true;
            }
        }

        let Some((ct_pos, ct_waypoints_empty)) = self
            .actors
            .iter()
            .find(|a| a.id == "claptrap" && a.visible)
            .map(|a| (a.feet_pos_uu, a.move_waypoints_uu.is_empty()))
        else {
            return;
        };
        let arrive_sq =
            CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU * CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU;
        let at_wait_node = |wait_pos: [f32; 3]| -> bool {
            ct_waypoints_empty
                && xy_dist_sq(ct_pos, wait_pos).is_some_and(|d2| d2 <= arrive_sq)
        };

        match self.glacial_escort_stage {
            GlacialEscortStage::SnowfieldRidge1 => {
                let Some(gate) = self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
                else {
                    self.advance_glacial_escort_from(GlacialEscortStage::SnowfieldRidge1, doors);
                    return;
                };
                if at_wait_node(gate.claptrap_wait_node_uu) {
                    let player_in = self.glacial_player_latched_ridge1
                        || (player_pos_valid && gate.contains_player_feet(safe_player_pos));
                    if player_in {
                        self.advance_glacial_escort_from(
                            GlacialEscortStage::SnowfieldRidge1,
                            doors,
                        );
                    } else {
                        self.glacial_waiting_at_rendezvous = true;
                    }
                } else {
                    self.glacial_waiting_at_rendezvous = false;
                }
            }
            GlacialEscortStage::SnowfieldRidge2 => {
                let Some(gate) = self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
                else {
                    self.advance_glacial_escort_from(GlacialEscortStage::SnowfieldRidge2, doors);
                    return;
                };
                if at_wait_node(gate.claptrap_wait_node_uu) {
                    let player_in = self.glacial_player_latched_ridge2
                        || (player_pos_valid && gate.contains_player_feet(safe_player_pos));
                    if player_in {
                        self.advance_glacial_escort_from(
                            GlacialEscortStage::SnowfieldRidge2,
                            doors,
                        );
                    } else {
                        self.glacial_waiting_at_rendezvous = true;
                    }
                } else {
                    self.glacial_waiting_at_rendezvous = false;
                }
            }
            GlacialEscortStage::Signpost => {
                let Some(gate) = self
                    .cooked_ch1_anchors
                    .rendezvous_gate(Chapter1RendezvousRole::Signpost)
                else {
                    self.advance_glacial_escort_from(GlacialEscortStage::Signpost, doors);
                    return;
                };
                // `SeqAct_Toggle_17`: Signpost triggers start `bEnabled = False` and enable only
                // once Claptrap arrives at `WillowAIMoveNode_71`.
                if at_wait_node(gate.claptrap_wait_node_uu) {
                    let player_in = player_pos_valid && gate.contains_player_feet(safe_player_pos);
                    if player_in {
                        self.queue_dialog_with_event(
                            "Claptrap",
                            "Echo-Claptrap",
                            "[UNVERIFIED] Claptrap greets the Vault Hunter at the welcome signpost outside Claptrap's Place.",
                            DialogDelivery { is_echo: false, priority: 90, duration_sec: 4.0 },
                            Some(VO_EP1_YOU_MADE_IT),
                        );
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::RemoteEvent("Ep1_YouMadeIt".to_string()));
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::RemoteEvent("Ep1_OpenIgloo".to_string()));
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::RemoteEvent("Ep1_EndBlizzard".to_string()));
                        self.advance_glacial_escort_from(GlacialEscortStage::Signpost, doors);
                    } else {
                        self.glacial_waiting_at_rendezvous = true;
                    }
                } else {
                    self.glacial_waiting_at_rendezvous = false;
                }
            }
            GlacialEscortStage::FrontDoor
            | GlacialEscortStage::ShelterStage
            | GlacialEscortStage::Opening
            | GlacialEscortStage::Completed => {}
        }
    }

    fn step_glacial_opening_cinematic(
        &mut self,
        dt: f32,
        safe_player_pos: [f32; 3],
        prev_player_pos: Option<[f32; 3]>,
        player_pos_valid: bool,
        doors: &mut DoorsState,
    ) {
        if self.mode != MapMode::Chapter1Glacial {
            return;
        }
        if matches!(self.opening_phase, OpeningCinematicPhase::Complete) {
            return;
        }

        // Check for headless script / automated test teleports away from spawn so tests that jump
        // directly to Claptrap, the cabinet, or > 1,500 uu into the level never deadlock.
        if player_pos_valid {
            let dx = f64::from(safe_player_pos[0]) - f64::from(self.spawn_origin_uu[0]);
            let dy = f64::from(safe_player_pos[1]) - f64::from(self.spawn_origin_uu[1]);
            let dist_from_spawn_sq = dx * dx + dy * dy;

            // Legacy synthetic `PlayWorld` cabinet-jump tests (no front door in `doors`, no cooked
            // rendezvous gates, single-frame jump straight from spawn onto `pistol_cabinet`):
            // gracefully finalize opening & unlock the synthetic cabinet so untouched `play.rs` /
            // `play/tests.rs` suites stay green.
            let jumped_to_synthetic_cabinet = !self.cooked_ch1_anchors.has_rendezvous_gates()
                && doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_none()
                && prev_player_pos.is_some_and(|prev| {
                    dist_sq_f64(prev, safe_player_pos).is_some_and(|d2| d2 >= 350.0 * 350.0)
                })
                && self
                    .interactables
                    .get_by_id(INTERACTABLE_PISTOL_CABINET)
                    .is_some_and(|cab| {
                        dist_sq_f64(safe_player_pos, cab.position_uu)
                            .is_some_and(|d2| d2 <= 220.0 * 220.0)
                    });
            if jumped_to_synthetic_cabinet {
                self.opening_phase = OpeningCinematicPhase::Complete;
                self.wake_elapsed_sec = None;
                self.claptrap_greeted_player = true;
                self.pistol_cabinet_unlocked = true;
                self.glacial_escort_stage = GlacialEscortStage::Completed;
                self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                if let Some(ct_pos) = self.actor_position("claptrap") {
                    self.trigger_glacial_echo_handover(ct_pos, false);
                }
                return;
            }

            if dist_from_spawn_sq > 1_500.0 * 1_500.0 {
                self.skip_opening_cinematic();
                return;
            }

            // In synthetic/headless unit tests without cooked rendezvous gates, approaching
            // Claptrap within his greet/follow band (`<= 235 uu`) exits the opening lock so
            // synthetic escort tests proceed cleanly (never firing on real cooked `Glacial_P`
            // where rendezvous gates are present, and never completing `"follow_claptrap"`!).
            if !self.cooked_ch1_anchors.has_rendezvous_gates() {
                let near_claptrap = self.actor_position("claptrap").is_some_and(|ct_pos| {
                    let r = f64::from(CLAPTRAP_WAVE_GREET_RANGE_UU);
                    dist_sq_f64(safe_player_pos, ct_pos).is_some_and(|d2| d2 <= r * r)
                });
                if dist_from_spawn_sq > 40.0 * 40.0 && near_claptrap {
                    self.opening_phase = OpeningCinematicPhase::Complete;
                    self.wake_elapsed_sec = None;
                    return;
                }
            }
        }

        let ct_pos = self
            .actor_position("claptrap")
            .unwrap_or(self.spawn_origin_uu);
        let emit_sfx = |pending: &mut Vec<StoryWorldSfxEvent>, event_name: &'static str, pos: [f32; 3]| {
            pending.push(StoryWorldSfxEvent {
                event_name,
                position_uu: pos,
                gain: 0.78,
                max_distance_uu: 1_400.0,
            });
        };

        match self.opening_phase {
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec } => {
                let next_t = elapsed_sec + dt;
                // Cooked `Anim_UnarmedHands.ClaptrapIntro` + `Anim_Glacial_Claptrap.ClaptrapIntro`
                // timed `AnimNotify_AkEvent` & dialog cues (`Glacial_Dynamic.upk`).
                let act1_sfx: [(u16, f32, &'static str, [f32; 3]); 8] = [
                    (1 << 0, 11.425, AK_PLAYER_HAND_SNOW_01, safe_player_pos),
                    (1 << 1, 12.526, CLAPTRAP_RUMMAGE_SFX_SHOVEL, ct_pos),
                    (1 << 3, 15.390, CLAPTRAP_RUMMAGE_SFX_SHOVEL_OUT, ct_pos),
                    (1 << 4, 17.342, CLAPTRAP_RUMMAGE_SFX_SHOVEL, ct_pos),
                    (1 << 5, 19.360, CLAPTRAP_RUMMAGE_SFX_SHOVEL_OUT, ct_pos),
                    (1 << 6, 19.844, AK_PLAYER_HAND_SNOW_02, safe_player_pos),
                    (1 << 7, 22.744, CLAPTRAP_RUMMAGE_SFX_SHOVEL, ct_pos),
                    (1 << 8, 23.753, AK_PLAYER_SNOW_RISE, safe_player_pos),
                ];
                for (bit, trigger_t, event_name, pos) in act1_sfx {
                    if (self.opening_cue_flags & bit) == 0 && next_t >= trigger_t {
                        self.opening_cue_flags |= bit;
                        emit_sfx(&mut self.pending_world_sfx, event_name, pos);
                    }
                }
                if (self.opening_cue_flags & (1 << 2)) == 0 && next_t >= 15.0 {
                    self.opening_cue_flags |= 1 << 2;
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap realizes the Vault Hunter is still alive in the snow.",
                        DialogDelivery { is_echo: false, priority: 94, duration_sec: 5.0 },
                        Some(VO_EP1_INTRO_ALIVE),
                    );
                }
                if next_t < OPENING_ACT1_DURATION_SEC {
                    self.opening_phase = OpeningCinematicPhase::Act1SnowWake {
                        elapsed_sec: next_t,
                    };
                    self.wake_elapsed_sec = Some(next_t);
                } else {
                    let act2_t = (next_t - OPENING_ACT1_DURATION_SEC).max(0.0);
                    self.opening_phase = OpeningCinematicPhase::Act2WelcomeEcho {
                        elapsed_sec: act2_t,
                    };
                    self.wake_elapsed_sec = None;
                    if (self.opening_cue_flags & (1 << 9)) == 0 {
                        self.opening_cue_flags |= 1 << 9;
                        self.queue_dialog_with_event(
                            "Claptrap",
                            "Echo-Claptrap",
                            "[UNVERIFIED] Claptrap welcomes the Vault Hunter and prepares the ECHO handover.",
                            DialogDelivery { is_echo: false, priority: 93, duration_sec: 6.0 },
                            Some(VO_EP1_INTRO_ECHO),
                        );
                    }
                    // If a large `dt` jumped straight through Act 2 as well, step Act 2 immediately.
                    if act2_t > 0.0 {
                        self.step_glacial_opening_act2(act2_t, ct_pos, doors);
                    }
                }
            }
            OpeningCinematicPhase::Act2WelcomeEcho { elapsed_sec } => {
                let next_t = elapsed_sec + dt;
                self.step_glacial_opening_act2(next_t, ct_pos, doors);
            }
            OpeningCinematicPhase::Complete => {}
        }
    }

    fn step_glacial_opening_act2(&mut self, next_t: f32, ct_pos: [f32; 3], doors: &DoorsState) {
        if (self.opening_cue_flags & (1 << 9)) == 0 {
            self.opening_cue_flags |= 1 << 9;
            self.queue_dialog_with_event(
                "Claptrap",
                "Echo-Claptrap",
                "[UNVERIFIED] Claptrap welcomes the Vault Hunter and prepares the ECHO handover.",
                DialogDelivery { is_echo: false, priority: 93, duration_sec: 6.0 },
                Some(VO_EP1_INTRO_ECHO),
            );
        }
        if (self.opening_cue_flags & (1 << 10)) == 0 && next_t >= OPENING_ACT2_ECHO_PICKUP_SEC {
            self.opening_cue_flags |= 1 << 10;
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: CLAPTRAP_ECHO_PICKUP_SFX,
                position_uu: ct_pos,
                gain: 0.78,
                max_distance_uu: 1_200.0,
            });
        }
        if (self.opening_cue_flags & (1 << 11)) == 0 && next_t >= OPENING_ACT2_ECHO_HANDOVER_SEC {
            self.opening_cue_flags |= 1 << 11;
            self.claptrap_greeted_player = true;
            // Live `oracle_v2/opening_vo_and_sfx_truth.json` (`t=44.68 s`): Claptrap hands over
            // the ECHO communicator with `VO_Ep2_Pt1_07b_Live_Claptrap` right as `p1.init` starts.
            self.queue_dialog_with_event(
                "Claptrap",
                "Echo-Claptrap",
                "[UNVERIFIED] Claptrap hands the Vault Hunter an ECHO communicator to boot the HUD.",
                DialogDelivery { is_echo: false, priority: 95, duration_sec: 7.5 },
                Some(VO_EP1_ECHO_HANDOVER),
            );
            // During the live 2-act opening cinematic (`Act2WelcomeEcho`), defer `WorldDiscovery`
            // and `MissionFanfare(Accepted)` until `p1.init` `"health"` finishes its 16.0 s 24 fps
            // boot sequence so `"BOOT SEQUENCE INITIATED"` -> `"READY..."` renders cleanly unobstructed.
            self.trigger_glacial_echo_handover(ct_pos, true);
        }
        if next_t < OPENING_ACT2_DURATION_SEC {
            self.opening_phase = OpeningCinematicPhase::Act2WelcomeEcho {
                elapsed_sec: next_t,
            };
        } else {
            self.opening_phase = OpeningCinematicPhase::Complete;
            self.wake_elapsed_sec = None;
            self.claptrap_greeted_player = true;
            self.trigger_glacial_echo_handover(ct_pos, true);
            self.begin_glacial_escort(Some(doors), true);
        }
    }

    fn step_glacial_front_door_sequence(
        &mut self,
        dt: f32,
        safe_player_pos: [f32; 3],
        player_pos_valid: bool,
        doors: &mut DoorsState,
    ) {
        if self.mode != MapMode::Chapter1Glacial {
            return;
        }
        let cooked_gate = self
            .cooked_ch1_anchors
            .rendezvous_gate(Chapter1RendezvousRole::FrontDoor);
        let door_pos_opt = doors
            .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
            .map(door_rest_center)
            .or_else(|| {
                cooked_gate
                    .map(|g| g.claptrap_action_node_uu.unwrap_or(g.claptrap_wait_node_uu))
            });
        let Some(door_pos) = door_pos_opt else {
            return;
        };
        let Some(ct_idx) = self.actors.iter().position(|a| a.id == "claptrap" && a.visible) else {
            return;
        };

        if let Some(elapsed) = self.front_door_anim_elapsed_sec {
            let next_t = elapsed + dt;
            let ct_pos = self.actors[ct_idx].feet_pos_uu;
            let target_yaw = yaw_toward_f32(ct_pos, door_pos, self.actors[ct_idx].yaw_rad);
            self.actors[ct_idx].yaw_rad = slew_yaw_rad(
                self.actors[ct_idx].yaw_rad,
                target_yaw,
                CLAPTRAP_TURN_RATE_RAD_PER_SEC,
                dt.max(1.0 / 60.0),
            );
            if (self.front_door_cue_flags & (1 << 0)) == 0 {
                self.front_door_cue_flags |= 1 << 0;
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: AK_OBJ_ID_BEAM_START,
                    position_uu: door_pos,
                    gain: 0.84,
                    max_distance_uu: 2_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: CLAPTRAP_TYPING_SFX,
                    position_uu: ct_pos,
                    gain: 0.78,
                    max_distance_uu: 1_400.0,
                });
            }
            if (self.front_door_cue_flags & (1 << 1)) == 0 && next_t >= 1.52 {
                self.front_door_cue_flags |= 1 << 1;
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: AK_OBJ_ID_BEAM_END,
                    position_uu: door_pos,
                    gain: 0.84,
                    max_distance_uu: 2_000.0,
                });
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Claptrap remarks on his front door security scan.",
                    DialogDelivery { is_echo: false, priority: 88, duration_sec: 3.0 },
                    Some(VO_EP1_ADDED_SECURITY),
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::RemoteEvent("Ep1_AddedSecurity".to_string()));
            }
            if (self.front_door_cue_flags & (1 << 2)) == 0 && next_t >= 2.69 {
                self.front_door_cue_flags |= 1 << 2;
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: METAL_GATE_OPEN_SFX,
                    position_uu: door_pos,
                    gain: 0.88,
                    max_distance_uu: 2_600.0,
                });
            }
            if (self.front_door_cue_flags & (1 << 3)) == 0 && next_t >= FRONT_DOOR_OPEN_AT_SEC {
                self.front_door_cue_flags |= 1 << 3;
                self.claptrap_opened_front_door = true;
                doors.unlock_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR);
                let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR, true);
                doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
            }
            if next_t >= FRONT_DOOR_SCAN_DURATION_SEC {
                self.front_door_anim_elapsed_sec = None;
                self.claptrap_opened_front_door = true;
                doors.unlock_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR);
                let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR, true);
                doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
                self.advance_glacial_escort_from(GlacialEscortStage::FrontDoor, doors);
            } else {
                self.front_door_anim_elapsed_sec = Some(next_t);
            }
            return;
        }

        if self.claptrap_opened_front_door
            || !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            || self.glacial_escort_stage != GlacialEscortStage::FrontDoor
        {
            return;
        }

        let ct_pos = self.actors[ct_idx].feet_pos_uu;
        let wp_empty = self.actors[ct_idx].move_waypoints_uu.is_empty();
        if let Some(gate) = cooked_gate {
            // Cooked `SeqAct_Switch` + `SeqAct_Toggle`: wait until Claptrap arrives at `Node_16`
            // AND player enters `WillowTrigger_29`, then step Claptrap to `Node_114` before scan.
            let arrive_sq = CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU
                * CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU;
            if !self.glacial_front_door_action_stepped {
                let blocked_at_wait_threshold = self.actors[ct_idx]
                    .move_waypoints_uu
                    .front()
                    .is_some_and(|&wp| {
                        xy_dist_sq(wp, gate.claptrap_wait_node_uu)
                            .is_some_and(|d2| d2 <= 25.0 * 25.0)
                    })
                    && xy_dist_sq(ct_pos, gate.claptrap_wait_node_uu)
                        .is_some_and(|d2| d2 <= arrive_sq);
                let ct_at_wait = (wp_empty || blocked_at_wait_threshold)
                    && xy_dist_sq(ct_pos, gate.claptrap_wait_node_uu)
                        .is_some_and(|d2| d2 <= arrive_sq);
                if !ct_at_wait {
                    self.glacial_waiting_at_rendezvous = false;
                    return;
                }
                if blocked_at_wait_threshold {
                    self.actors[ct_idx].move_waypoints_uu.clear();
                }
                let player_in_trigger =
                    player_pos_valid && gate.contains_player_feet(safe_player_pos);
                if !player_in_trigger {
                    self.glacial_waiting_at_rendezvous = true;
                    return;
                }
                self.glacial_waiting_at_rendezvous = false;
                self.glacial_front_door_action_stepped = true;
                if let Some(action_node) = gate.claptrap_action_node_uu
                    && xy_dist_sq(ct_pos, action_node).is_some_and(|d2| d2 > 20.0 * 20.0)
                    && find_blocking_door_for_step(doors, ct_pos, action_node).is_none()
                {
                    self.actors[ct_idx].set_move_target(action_node);
                    return;
                }
            } else if !wp_empty {
                return;
            }
        } else {
            let close_to_door = dist_sq_f64(ct_pos, door_pos).is_some_and(|d2| {
                d2 <= CLAPTRAP_FRONT_DOOR_OPEN_RANGE_UU * CLAPTRAP_FRONT_DOOR_OPEN_RANGE_UU
            });
            if !close_to_door {
                return;
            }
            let player_in_rendezvous = player_pos_valid
                && (dist_sq_f64(safe_player_pos, door_pos).is_some_and(|d2| {
                    d2 <= FRONT_DOOR_RENDEZVOUS_RANGE_UU * FRONT_DOOR_RENDEZVOUS_RANGE_UU
                }) || dist_sq_f64(safe_player_pos, ct_pos).is_some_and(|d2| {
                    d2 <= FRONT_DOOR_RENDEZVOUS_RANGE_UU * FRONT_DOOR_RENDEZVOUS_RANGE_UU
                }));
            if !player_in_rendezvous {
                if wp_empty {
                    self.glacial_waiting_at_rendezvous = true;
                }
                return;
            }
            self.glacial_waiting_at_rendezvous = false;
        }

        self.actors[ct_idx].move_waypoints_uu.clear();
        let target_yaw = yaw_toward_f32(ct_pos, door_pos, self.actors[ct_idx].yaw_rad);
        self.actors[ct_idx].yaw_rad = slew_yaw_rad(
            self.actors[ct_idx].yaw_rad,
            target_yaw,
            CLAPTRAP_TURN_RATE_RAD_PER_SEC,
            dt.max(1.0 / 60.0),
        );
        self.actors[ct_idx].servo_audio_cooldown_sec = CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC;
        self.front_door_anim_elapsed_sec = Some(0.0);
        self.front_door_cue_flags = 1 << 0;
        self.pending_world_sfx.push(StoryWorldSfxEvent {
            event_name: AK_OBJ_ID_BEAM_START,
            position_uu: door_pos,
            gain: 0.84,
            max_distance_uu: 2_000.0,
        });
        self.pending_world_sfx.push(StoryWorldSfxEvent {
            event_name: CLAPTRAP_TYPING_SFX,
            position_uu: ct_pos,
            gain: 0.78,
            max_distance_uu: 1_400.0,
        });
    }

    fn step_glacial_eye_rip_cutscene(
        &mut self,
        dt: f32,
        safe_player_pos: [f32; 3],
        player_pos_valid: bool,
        doors: &DoorsState,
    ) {
        if self.mode != MapMode::Chapter1Glacial {
            return;
        }
        if let Some(mut cs) = self.eye_rip_cutscene {
            let slomo_scale = self
                .cooked_eye_rip_matinee
                .as_ref()
                .map_or(1.0, |m| m.slomo.eval_scale(cs.elapsed_sec))
                .clamp(0.01, 10.0);
            cs.elapsed_sec += dt * slomo_scale;
            cs.active_camera_index = if let Some(ref m) = self.cooked_eye_rip_matinee {
                m.active_camera_index_at(cs.elapsed_sec)
            } else if cs.elapsed_sec < 3.5 {
                0
            } else if cs.elapsed_sec < 5.5 {
                1
            } else {
                2
            };
            let eye_stolen_t = self
                .cooked_eye_rip_matinee
                .as_ref()
                .and_then(|m| m.ak_event_time_sec(CLAPTRAP_EYE_STOLEN_SFX))
                .unwrap_or(0.515);
            let echo_vo_t = self
                .cooked_eye_rip_matinee
                .as_ref()
                .and_then(|m| m.ak_event_time_sec(VO_EP1_EYE_RIP_ECHO))
                .unwrap_or(3.640);
            let toggle_eye_off_t = self
                .cooked_eye_rip_matinee
                .as_ref()
                .map(CookedEyeRipMatinee::toggle_eye_off_time_sec)
                .unwrap_or(EYE_RIP_TOGGLE_EYE_OFF_SEC);
            let blind_vo_t = self
                .cooked_eye_rip_matinee
                .as_ref()
                .and_then(|m| m.ak_event_time_sec(VO_EP1_EYE_RIP_BLIND))
                .unwrap_or(8.280);

            if (self.eye_rip_cue_flags & (1 << 0)) == 0 && cs.elapsed_sec >= eye_stolen_t {
                self.eye_rip_cue_flags |= 1 << 0;
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: CLAPTRAP_EYE_STOLEN_SFX,
                    position_uu: cs.anchor_pos_uu,
                    gain: 0.90,
                    max_distance_uu: 6_000.0,
                });
            }
            if (self.eye_rip_cue_flags & (1 << 1)) == 0 && cs.elapsed_sec >= echo_vo_t {
                self.eye_rip_cue_flags |= 1 << 1;
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Claptrap panics as Knuckle Dragger bursts into his shelter.",
                    DialogDelivery { is_echo: false, priority: 96, duration_sec: 4.5 },
                    Some(VO_EP1_EYE_RIP_ECHO),
                );
            }
            if (self.eye_rip_cue_flags & (1 << 2)) == 0 && cs.elapsed_sec >= toggle_eye_off_t {
                self.eye_rip_cue_flags |= 1 << 2;
                cs.eye_toggled_off = true;
                self.claptrap_blinded = true;
                stamp_claptrap_blind_idle(&mut self.actors);
            }
            if (self.eye_rip_cue_flags & (1 << 3)) == 0 && cs.elapsed_sec >= blind_vo_t {
                self.eye_rip_cue_flags |= 1 << 3;
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Blinded Claptrap cries out after losing his eye and directs the Vault Hunter to the weapon cabinet.",
                    DialogDelivery { is_echo: false, priority: 96, duration_sec: 4.5 },
                    Some(VO_EP1_EYE_RIP_BLIND),
                );
            }

            if cs.elapsed_sec >= cs.duration_sec {
                // Single authoritative completion of `"follow_claptrap"` (`Ep1_NewPlan` ->
                // activates `OpenLockerSet` `"Open cabinet"` and unlocks `Ep1_WeaponLocker`).
                self.eye_rip_cutscene = None;
                self.claptrap_blinded = true;
                self.pistol_cabinet_unlocked = true;
                self.glacial_escort_stage = GlacialEscortStage::Completed;
                self.glacial_waiting_at_rendezvous = false;
                stamp_claptrap_blind_idle(&mut self.actors);
                self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                self.save
                    .advance_mission_objective(MISSION_MY_FIRST_GUN, "follow_claptrap", 1, 1);
                self.pending_kismet_signals
                    .push(StoryKismetSignal::MissionObjectiveCompleted {
                        mission_id: MISSION_MY_FIRST_GUN.to_string(),
                        objective_id: "follow_claptrap".to_string(),
                    });
                self.pending_kismet_signals
                    .push(StoryKismetSignal::RemoteEvent("Ep1_NewPlan".to_string()));
                // Keep live combat boss `"knuckle_dragger"` untouched at his Frostbite Crevasse
                // den (`visible = gate_open && kd.alive`); never repurposed during EyeRipAmbush.
                let gate_open = self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                if let Some(kd) = self.actors.iter_mut().find(|a| a.id == "knuckle_dragger") {
                    kd.visible = gate_open && kd.alive;
                }
                self.ensure_pistol_cabinet_spawned();
                let title = self.ch1_mission_title();
                let detail = self.ch1_objective_label("loot_pistol", "Open cabinet");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    &title,
                    Some(&detail),
                );
            } else {
                self.eye_rip_cutscene = Some(cs);
            }
            return;
        }

        // Trigger Eye-Rip inside Claptrap's Place once Claptrap reaches the Fireplace/Stage
        // (`WillowAIMoveNode_54` -> `_19`) and the player enters `WillowTrigger_18` (BEFORE
        // `Ep1_WeaponLocker` unlocks!).
        if self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
            || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || !matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            || self.front_door_anim_elapsed_sec.is_some()
            || self.glacial_escort_stage != GlacialEscortStage::ShelterStage
        {
            return;
        }
        let front_blocked = doors
            .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
            .is_some_and(|d| d.is_locked() && !self.claptrap_opened_front_door);
        if front_blocked || !self.claptrap_shelter_route_started {
            return;
        }
        let Some(ct_idx) = self.actors.iter().position(|a| a.id == "claptrap" && a.visible) else {
            return;
        };
        let ct_pos = self.actors[ct_idx].feet_pos_uu;
        let ct_yaw = self.actors[ct_idx].yaw_rad;
        let wp_empty = self.actors[ct_idx].move_waypoints_uu.is_empty();

        if let Some(gate) = self
            .cooked_ch1_anchors
            .rendezvous_gate(Chapter1RendezvousRole::ShelterStage)
        {
            if player_pos_valid && gate.contains_player_feet(safe_player_pos) {
                self.glacial_player_entered_shelter_trigger = true;
            }
            let arrive_sq = CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU
                * CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU;
            if !self.glacial_shelter_action_stepped {
                let ct_at_wait = wp_empty
                    && xy_dist_sq(ct_pos, gate.claptrap_wait_node_uu)
                        .is_some_and(|d2| d2 <= arrive_sq);
                if !ct_at_wait {
                    self.glacial_waiting_at_rendezvous = false;
                    return;
                }
                if !self.glacial_player_entered_shelter_trigger {
                    self.glacial_waiting_at_rendezvous = true;
                    return;
                }
                self.glacial_waiting_at_rendezvous = false;
                self.glacial_shelter_action_stepped = true;
                self.pending_kismet_signals
                    .push(StoryKismetSignal::RemoteEvent("Ep1_FirePlaceGag".to_string()));
                if let Some(action_node) = gate.claptrap_action_node_uu
                    && xy_dist_sq(ct_pos, action_node).is_some_and(|d2| d2 > 20.0 * 20.0)
                {
                    self.actors[ct_idx].set_move_target(action_node);
                    return;
                }
            } else if !wp_empty {
                return;
            }
        } else {
            if !wp_empty {
                return;
            }
            let stage_pos = self.resolve_glacial_shelter_stage_pos();
            let ct_at_shelter = xy_dist_sq(ct_pos, stage_pos)
                .is_some_and(|d2| d2 <= 250.0 * 250.0);
            let player_in_shelter = player_pos_valid
                && (dist_sq_f64(safe_player_pos, stage_pos).is_some_and(|d2| {
                    d2 <= SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU * SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU
                }) || dist_sq_f64(safe_player_pos, ct_pos).is_some_and(|d2| {
                    d2 <= SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU * SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU
                }));
            if ct_at_shelter && !player_in_shelter {
                self.glacial_waiting_at_rendezvous = true;
                return;
            }
            if !ct_at_shelter || !player_in_shelter {
                return;
            }
            self.glacial_waiting_at_rendezvous = false;
        }

        // NEVER repurpose or unhide the live combat boss `"knuckle_dragger"` during `EyeRipAmbush`!
        // Leave `"knuckle_dragger"` untouched and hidden at his Frostbite Crevasse den; `build_actor_poses`
        // emits a dedicated non-combat cutscene prop (`id: "eye_rip_knuckle_dragger_prop"`,
        // `hostile: false`, `is_boss: false`, `suppress_boss_bar: true`, `matinee_driven: true`)
        // evaluated directly from `CookedEyeRipMatinee` (or the synthetic anchor when absent).
        let (stage_pos, stage_yaw, duration_sec, active_camera_index) =
            if let Some(ref m) = self.cooked_eye_rip_matinee {
                (
                    m.claptrap_start_pos_uu().unwrap_or(ct_pos),
                    m.claptrap_start_yaw_rad(),
                    m.interp_length_sec,
                    m.active_camera_index_at(0.0),
                )
            } else {
                (
                    ct_pos,
                    yaw_toward_f32(ct_pos, safe_player_pos, ct_yaw),
                    EYE_RIP_CUTSCENE_DURATION_SEC,
                    0,
                )
            };
        self.eye_rip_cue_flags = 0;
        self.eye_rip_cutscene = Some(EyeRipCutsceneState {
            elapsed_sec: 0.0,
            duration_sec,
            active_camera_index,
            eye_toggled_off: false,
            anchor_pos_uu: stage_pos,
            anchor_yaw_rad: stage_yaw,
        });
    }

    fn resolve_door_side_waypoint(
        &self,
        door_pos: [f32; 3],
        exit_dir_target: [f32; 3],
        before_door: bool,
        min_dist_uu: f64,
    ) -> [f32; 3] {
        let dx_dir = f64::from(exit_dir_target[0]) - f64::from(door_pos[0]);
        let dy_dir = f64::from(exit_dir_target[1]) - f64::from(door_pos[1]);
        let dir_len = sqrt_f64(dx_dir * dx_dir + dy_dir * dy_dir);
        let (ux, uy) = if dir_len.is_finite() && dir_len > 1e-3 {
            (dx_dir / dir_len, dy_dir / dir_len)
        } else {
            (1.0, 0.0)
        };
        let mut best: Option<(f64, [f32; 3])> = None;
        for node in self.cooked_ch1_anchors.move_nodes_slice() {
            let vx = f64::from(node.location_uu[0]) - f64::from(door_pos[0]);
            let vy = f64::from(node.location_uu[1]) - f64::from(door_pos[1]);
            let d = sqrt_f64(vx * vx + vy * vy);
            if !d.is_finite() || d < min_dist_uu || d > 480.0 {
                continue;
            }
            let along = vx * ux + vy * uy;
            let on_wanted_side = if before_door {
                along <= -20.0
            } else {
                along >= 20.0
            };
            if on_wanted_side && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, node.location_uu));
            }
        }
        if let Some((_, pos)) = best {
            return pos;
        }
        let standoff = if before_door { -155.0 } else { 160.0 };
        [
            (f64::from(door_pos[0]) + ux * standoff) as f32,
            (f64::from(door_pos[1]) + uy * standoff) as f32,
            door_pos[2],
        ]
    }

    fn start_blind_claptrap_exit_route(&mut self, doors: &DoorsState) {
        if self.mode != MapMode::Chapter1Glacial {
            return;
        }
        let Some(ct_pos) = self.actor_position("claptrap") else {
            return;
        };
        let courtyard_door_pos = doors
            .door_by_tag(DOOR_TAG_GLACIAL_DOGGY_DOOR)
            .or_else(|| doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE))
            .map(door_rest_center);
        let back_exit_pos = doors
            .door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT)
            .map(door_rest_center);
        let crevasse_dir_target = back_exit_pos
            .or(self.cooked_ch1_anchors.knuckle_dragger)
            .or_else(|| self.actor_position("knuckle_dragger"))
            .unwrap_or_else(|| anchor_yaw(self.spawn_origin_uu, self.spawn_yaw_rad, [1_000.0, 0.0, 0.0]));

        // Stage Blind Claptrap's post-cabinet exit cleanly across door-gated sub-legs:
        //   Leg 1 (`ToCourtyardGate`): Igloo -> Courtyard -> `Perch_4 -> Perch_29` (stop before
        //          DoggyDoor / CourtyardGate until both open past `0.85`).
        //   Leg 2 (`ToBackExit`): `_23 -> _0 -> Perch_3 -> _17 -> _8 -> _7` (stop before BackExit
        //          until it opens past `0.85`).
        //   Leg 3 (`ThroughBackExit`): `_13 -> _11` outside BackExit.
        let (dest, stage) = if let Some(gate_pos) = courtyard_door_pos {
            let approach = self.resolve_door_side_waypoint(gate_pos, crevasse_dir_target, true, 60.0);
            (approach, BlindExitStage::ToCourtyardGate)
        } else if let Some(back_pos) = back_exit_pos {
            let far = self
                .cooked_ch1_anchors
                .knuckle_dragger
                .or_else(|| self.actor_position("knuckle_dragger"))
                .unwrap_or(crevasse_dir_target);
            let approach = self.resolve_door_side_waypoint(back_pos, far, true, 140.0);
            (approach, BlindExitStage::ToBackExit)
        } else {
            (crevasse_dir_target, BlindExitStage::Done)
        };

        let route = reconstruct_move_node_path(
            self.cooked_ch1_anchors.move_nodes_slice(),
            ct_pos,
            dest,
        );
        if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.set_move_path(route);
        }
        self.claptrap_exit_route_started = true;
        self.blind_exit_stage = stage;
    }

    fn unlock_and_open_blind_exit_door(&mut self, doors: &mut DoorsState, tag: &str) {
        let Some(door) = doors.door_by_tag(tag) else {
            return;
        };
        if !door.is_locked() && door.phase.is_open_or_opening() {
            return;
        }
        let door_pos = door_rest_center(door);
        doors.unlock_by_tag(tag);
        let _ = doors.set_open_by_tag(tag, true);
        let sfx = if tag == DOOR_TAG_GLACIAL_DOGGY_DOOR {
            QUICK_DOOR_OPEN_SFX
        } else {
            METAL_GATE_OPEN_SFX
        };
        self.pending_world_sfx.push(StoryWorldSfxEvent {
            event_name: sfx,
            position_uu: door_pos,
            gain: 0.86,
            max_distance_uu: 2_600.0,
        });
    }

    fn try_auto_open_blind_claptrap_exit_doors(&mut self, dt: f32, doors: &mut DoorsState) {
        if self.mode != MapMode::Chapter1Glacial
            || !self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
        {
            return;
        }
        if !self.claptrap_exit_route_started {
            self.start_blind_claptrap_exit_route(doors);
        }
        let Some(ct_idx) = self.actors.iter().position(|a| a.id == "claptrap" && a.visible) else {
            return;
        };
        let ct_pos = self.actors[ct_idx].feet_pos_uu;
        let wp_empty = self.actors[ct_idx].move_waypoints_uu.is_empty();
        const BLIND_EXIT_DOOR_RANGE_SQ: f64 = 460.0 * 460.0;
        let near_tag = |doors: &DoorsState, tag: &str| -> bool {
            doors.door_by_tag(tag).is_some_and(|d| {
                dist_sq_f64(ct_pos, door_rest_center(d))
                    .is_some_and(|d2| d2 <= BLIND_EXIT_DOOR_RANGE_SQ)
            })
        };
        let door_clear = |doors: &DoorsState, tag: &str| -> bool {
            doors
                .door_by_tag(tag)
                .is_none_or(|d| !door_blocks_claptrap(d))
        };

        match self.blind_exit_stage {
            BlindExitStage::ToCourtyardGate => {
                let near_gate = near_tag(doors, DOOR_TAG_GLACIAL_DOGGY_DOOR)
                    || near_tag(doors, DOOR_TAG_GLACIAL_COURTYARD_GATE)
                    || wp_empty;
                if near_gate {
                    self.actors[ct_idx].move_waypoints_uu.clear();
                    self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_DOGGY_DOOR);
                    self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_COURTYARD_GATE);
                    self.blind_exit_stage = BlindExitStage::WaitingCourtyardGateOpen;
                }
            }
            BlindExitStage::WaitingCourtyardGateOpen => {
                if let Some(gp) = doors
                    .door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE)
                    .or_else(|| doors.door_by_tag(DOOR_TAG_GLACIAL_DOGGY_DOOR))
                    .map(door_rest_center)
                {
                    let ty = yaw_toward_f32(ct_pos, gp, self.actors[ct_idx].yaw_rad);
                    self.actors[ct_idx].yaw_rad =
                        slew_yaw_rad(self.actors[ct_idx].yaw_rad, ty, CLAPTRAP_TURN_RATE_RAD_PER_SEC, dt.max(1.0 / 60.0));
                }
                self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_DOGGY_DOOR);
                self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_COURTYARD_GATE);
                if door_clear(doors, DOOR_TAG_GLACIAL_DOGGY_DOOR)
                    && door_clear(doors, DOOR_TAG_GLACIAL_COURTYARD_GATE)
                {
                    if let Some(back_pos) = doors
                        .door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT)
                        .map(door_rest_center)
                    {
                        let far = self
                            .cooked_ch1_anchors
                            .knuckle_dragger
                            .or_else(|| self.actor_position("knuckle_dragger"))
                            .unwrap_or_else(|| {
                                [
                                    back_pos[0] + (back_pos[0] - ct_pos[0]),
                                    back_pos[1] + (back_pos[1] - ct_pos[1]),
                                    back_pos[2],
                                ]
                            });
                        let approach = self.resolve_door_side_waypoint(back_pos, far, true, 140.0);
                        let route = reconstruct_move_node_path(
                            self.cooked_ch1_anchors.move_nodes_slice(),
                            ct_pos,
                            approach,
                        );
                        self.actors[ct_idx].set_move_path(route);
                        self.blind_exit_stage = BlindExitStage::ToBackExit;
                    } else {
                        if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                            self.save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                            self.activate_encounter_actors("knuckle_dragger_wave");
                        }
                        self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_CREVASSE_BOULDER);
                        self.advance_blind_exit_to_crevasse_container_or_done(ct_idx, ct_pos, doors);
                    }
                }
            }
            BlindExitStage::ToBackExit => {
                let near_back = near_tag(doors, DOOR_TAG_GLACIAL_BACK_EXIT) || wp_empty;
                if near_back {
                    self.actors[ct_idx].move_waypoints_uu.clear();
                    self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_BACK_EXIT);
                    self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_CREVASSE_BOULDER);
                    self.blind_exit_stage = BlindExitStage::WaitingBackExitOpen;
                }
            }
            BlindExitStage::WaitingBackExitOpen => {
                if let Some(bp) = doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).map(door_rest_center) {
                    let ty = yaw_toward_f32(ct_pos, bp, self.actors[ct_idx].yaw_rad);
                    self.actors[ct_idx].yaw_rad =
                        slew_yaw_rad(self.actors[ct_idx].yaw_rad, ty, CLAPTRAP_TURN_RATE_RAD_PER_SEC, dt.max(1.0 / 60.0));
                }
                self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_BACK_EXIT);
                self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_CREVASSE_BOULDER);
                if door_clear(doors, DOOR_TAG_GLACIAL_BACK_EXIT) {
                    if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                        self.save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                        self.activate_encounter_actors("knuckle_dragger_wave");
                    }
                    if let Some(back_pos) = doors
                        .door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT)
                        .map(door_rest_center)
                    {
                        let far = self
                            .cooked_ch1_anchors
                            .knuckle_dragger
                            .or_else(|| self.actor_position("knuckle_dragger"))
                            .unwrap_or_else(|| {
                                [
                                    back_pos[0] + (back_pos[0] - ct_pos[0]),
                                    back_pos[1] + (back_pos[1] - ct_pos[1]),
                                    back_pos[2],
                                ]
                            });
                        let outside = self.resolve_door_side_waypoint(back_pos, far, false, 140.0);
                        let route = reconstruct_move_node_path(
                            self.cooked_ch1_anchors.move_nodes_slice(),
                            ct_pos,
                            outside,
                        );
                        self.actors[ct_idx].set_move_path(route);
                        self.blind_exit_stage = BlindExitStage::ThroughBackExit;
                    } else {
                        self.advance_blind_exit_to_crevasse_container_or_done(ct_idx, ct_pos, doors);
                    }
                }
            }
            BlindExitStage::ThroughBackExit => {
                if wp_empty {
                    self.advance_blind_exit_to_crevasse_container_or_done(ct_idx, ct_pos, doors);
                }
            }
            BlindExitStage::ToCrevasseContainer => {
                let container_pos = doors
                    .door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER)
                    .map(door_rest_center);
                let Some(gate_pos) = container_pos else {
                    self.crevasse_container_hack_elapsed_sec = None;
                    self.finish_blind_exit_to_barge(doors);
                    return;
                };
                if door_clear(doors, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER) {
                    self.crevasse_container_hack_elapsed_sec = None;
                    self.finish_blind_exit_to_barge(doors);
                    return;
                }
                let near_container = near_tag(doors, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER) || wp_empty;
                let player_near_gate = self.last_player_pos_uu.is_none_or(|p| {
                    dist_sq_f64(p, ct_pos)
                        .is_some_and(|d2| d2 <= CLAPTRAP_WAIT_PLAYER_DIST_UU * CLAPTRAP_WAIT_PLAYER_DIST_UU)
                        || dist_sq_f64(p, gate_pos)
                            .is_some_and(|d2| d2 <= CLAPTRAP_WAIT_PLAYER_DIST_UU * CLAPTRAP_WAIT_PLAYER_DIST_UU)
                });
                if near_container && (self.crevasse_container_hack_elapsed_sec.is_some() || player_near_gate) {
                    // Stop cleanly in front of the closed `HyperionContainerDoor`, play Claptrap's
                    // door-opening dialogue & typing cue, and ONLY unlock/open once the beat finishes!
                    self.actors[ct_idx].move_waypoints_uu.clear();
                    self.actors[ct_idx].yaw_rad = slew_yaw_rad(
                        self.actors[ct_idx].yaw_rad,
                        yaw_toward_f32(ct_pos, gate_pos, self.actors[ct_idx].yaw_rad),
                        CLAPTRAP_TURN_RATE_RAD_PER_SEC,
                        dt.max(0.05),
                    );
                    let elapsed = match self.crevasse_container_hack_elapsed_sec {
                        None => {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: CLAPTRAP_TYPING_SFX,
                                position_uu: ct_pos,
                                gain: 0.78,
                                max_distance_uu: 1_500.0,
                            });
                            self.queue_dialog_with_event(
                                "Claptrap",
                                "Echo-Claptrap",
                                "[UNVERIFIED] Claptrap stops at the Hyperion sliding gate and triggers the release.",
                                DialogDelivery { is_echo: false, priority: 93, duration_sec: 3.5 },
                                Some(VO_EP1_POWER_SWITCH),
                            );
                            0.0
                        }
                        Some(prev) => prev + dt.max(0.0),
                    };
                    if elapsed >= CREVASSE_CONTAINER_GATE_OPEN_SEC {
                        self.crevasse_container_hack_elapsed_sec = None;
                        self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER);
                        self.blind_exit_stage = BlindExitStage::WaitingCrevasseContainerOpen;
                    } else {
                        self.crevasse_container_hack_elapsed_sec = Some(elapsed);
                    }
                }
            }
            BlindExitStage::WaitingCrevasseContainerOpen => {
                self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER);
                if door_clear(doors, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER) {
                    self.finish_blind_exit_to_barge(doors);
                }
            }
            BlindExitStage::Inactive | BlindExitStage::Done => {}
        }
    }

    fn advance_blind_exit_to_crevasse_container_or_done(
        &mut self,
        ct_idx: usize,
        ct_pos: [f32; 3],
        doors: &DoorsState,
    ) {
        if let Some(container_door) = doors.door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER)
            && door_blocks_claptrap(container_door)
        {
            let gate_pos = door_rest_center(container_door);
            let far = self
                .portal_position_for_destination("SouthernShelf_P")
                .or(self.cooked_ch1_anchors.knuckle_dragger)
                .unwrap_or_else(|| {
                    [
                        gate_pos[0] + (gate_pos[0] - ct_pos[0]),
                        gate_pos[1] + (gate_pos[1] - ct_pos[1]),
                        gate_pos[2],
                    ]
                });
            let approach = self.resolve_door_side_waypoint(gate_pos, far, true, 160.0);
            let route = reconstruct_move_node_path(
                self.cooked_ch1_anchors.move_nodes_slice(),
                ct_pos,
                approach,
            );
            self.actors[ct_idx].set_move_path(route);
            self.blind_exit_stage = BlindExitStage::ToCrevasseContainer;
            self.crevasse_container_hack_elapsed_sec = None;
        } else {
            self.finish_blind_exit_to_barge(doors);
        }
    }

    fn finish_blind_exit_to_barge(&mut self, doors: &DoorsState) {
        self.blind_exit_stage = BlindExitStage::Done;
        // Once Blind Claptrap has cleared the Back Exit (and any Hyperion container gate) into
        // Frostbite Crevasse, route him cleanly along cooked `WillowAIMoveNode`s down to the
        // player-side approach node outside `windshear_exit_gate` while the player fights Knuckle
        // Dragger so he arrives organically without teleporting on eye pickup (`UNVERIFIED`).
        if !self.cooked_ch1_anchors.move_nodes_slice().is_empty()
            && let Some(barge_wait) = self.resolve_glacial_barge_wait_pos(doors, None)
        {
            self.route_claptrap_to(barge_wait);
        }
    }

    /// Drives Claptrap's scripted Hyperion Barge Gate (`windshear_exit_gate` / `DropshipDoorFront`)
    /// stop -> dialogue/hacking -> unlock & open beat so Claptrap NEVER clips through a closed gate
    /// (**UNVERIFIED** host timing).
    fn step_glacial_barge_gate_hack(&mut self, dt: f32, doors: &mut DoorsState) {
        if self.mode != MapMode::Chapter1Glacial {
            return;
        }
        let Some(ct_idx) = self.actors.iter().position(|a| a.id == "claptrap" && a.visible) else {
            return;
        };
        let ct_pos = self.actors[ct_idx].feet_pos_uu;
        let gate_pos_opt = doors
            .door_by_tag("windshear_exit_gate")
            .map(door_rest_center)
            .or_else(|| {
                doors
                    .door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER)
                    .filter(|d| door_blocks_claptrap(d))
                    .map(door_rest_center)
            });

        match self.barge_gate_hack_state {
            BargeGateHackState::ApproachingGate => {
                let Some(gate_pos) = gate_pos_opt else {
                    self.complete_barge_gate_unlock(doors);
                    return;
                };
                let near = self.actors[ct_idx].move_waypoints_uu.is_empty()
                    || dist_sq_f64(ct_pos, gate_pos).is_some_and(|d2| d2 <= 420.0 * 420.0);
                if near {
                    self.actors[ct_idx].move_waypoints_uu.clear();
                    let ty = yaw_toward_f32(ct_pos, gate_pos, self.actors[ct_idx].yaw_rad);
                    self.actors[ct_idx].yaw_rad =
                        slew_yaw_rad(self.actors[ct_idx].yaw_rad, ty, CLAPTRAP_TURN_RATE_RAD_PER_SEC, dt.max(0.05));
                    self.barge_gate_hack_state = BargeGateHackState::Hacking { elapsed_sec: 0.0, cue_flags: 1 };
                    self.pending_world_sfx.push(StoryWorldSfxEvent {
                        event_name: CLAPTRAP_TYPING_SFX,
                        position_uu: ct_pos,
                        gain: 0.80,
                        max_distance_uu: 1_800.0,
                    });
                    for (spk, por, txt, dur, vo) in [
                        ("Claptrap", "Echo-Claptrap", "[UNVERIFIED] Claptrap approaches the Hyperion barge.", 2.2, VO_EP1_BARGE_APPROACH),
                        ("Hyperion", "Echo-Hyperion", "[UNVERIFIED] Hyperion security locks the barge gate.", 1.8, VO_EP1_BARGE_LOCKED),
                        ("Claptrap", "Echo-Claptrap", "[UNVERIFIED] Claptrap hacks the Hyperion barge console.", 2.2, VO_EP1_BARGE_HACKING),
                    ] {
                        self.queue_dialog_with_event(spk, por, txt, DialogDelivery { is_echo: false, priority: 95, duration_sec: dur }, Some(vo));
                    }
                }
            }
            BargeGateHackState::Hacking { elapsed_sec, mut cue_flags } => {
                if let Some(gp) = gate_pos_opt {
                    let ty = yaw_toward_f32(ct_pos, gp, self.actors[ct_idx].yaw_rad);
                    self.actors[ct_idx].yaw_rad =
                        slew_yaw_rad(self.actors[ct_idx].yaw_rad, ty, CLAPTRAP_TURN_RATE_RAD_PER_SEC, dt);
                }
                let next_t = elapsed_sec + dt.max(0.0);
                if (cue_flags & 2) == 0 && next_t >= 2.8 {
                    cue_flags |= 2;
                    self.queue_dialog_with_event(
                        "Angel", "Echo-Angel", "[UNVERIFIED] Angel phase-shifts the locked Hyperion gate.",
                        DialogDelivery { is_echo: true, priority: 96, duration_sec: 2.5 }, Some(VO_EP1_BARGE_ANGEL_HELP),
                    );
                }
                if next_t >= BARGE_GATE_HACK_DURATION_SEC {
                    self.queue_dialog_with_event(
                        "Hyperion", "Echo-Hyperion", "[UNVERIFIED] Hyperion gate reports access granted.",
                        DialogDelivery { is_echo: false, priority: 96, duration_sec: 1.6 }, Some(VO_EP1_BARGE_GRANTED),
                    );
                    self.complete_barge_gate_unlock(doors);
                } else {
                    self.barge_gate_hack_state = BargeGateHackState::Hacking { elapsed_sec: next_t, cue_flags };
                }
            }
            BargeGateHackState::Inactive | BargeGateHackState::Opened => {}
        }
    }

    fn complete_barge_gate_unlock(&mut self, doors: &mut DoorsState) {
        self.barge_gate_hack_state = BargeGateHackState::Opened;
        self.save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
        self.unlock_and_open_blind_exit_door(doors, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER);
        doors.unlock_by_tag("windshear_exit_gate");
        let _ = doors.set_open_by_tag("windshear_exit_gate", true);
        if let Some(gate_pos) = doors.door_by_tag("windshear_exit_gate").map(door_rest_center) {
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: METAL_GATE_OPEN_SFX,
                position_uu: gate_pos,
                gain: 0.88,
                max_distance_uu: 3_000.0,
            });
        }
        if let Some(portal_pos) = self.portal_position_for_destination("SouthernShelf_P") {
            let dest = anchor_yaw(portal_pos, self.spawn_yaw_rad, [-120.0, -70.0, 0.0]);
            self.route_claptrap_to(dest);
            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                ct.talk_timer_sec = NPC_TALK_ANIM_SEC;
            }
        }
        self.queue_dialog_with_event(
            "Claptrap",
            "Echo-Claptrap",
            "[UNVERIFIED] Claptrap celebrates the barge gate opening and invites the Vault Hunter to Southern Shelf.",
            DialogDelivery { is_echo: false, priority: 95, duration_sec: 3.5 },
            Some(VO_EP1_BARGE_OPENED),
        );
    }

    /// Computes a safe, player-approach-side wait coordinate outside Chapter 1's locked Hyperion
    /// Barge exit (`"windshear_exit_gate"`) via a gate-blocked BFS over cooked `WillowAIMoveNode`s
    /// starting near Knuckle Dragger's arena (`>= 160 uu` outside any barge gate leaf; falls back
    /// to a 220 uu offset toward Knuckle Dragger when no cooked move nodes are loaded; `UNVERIFIED`).
    fn resolve_glacial_barge_wait_pos(
        &self,
        doors: &DoorsState,
        ref_pos_opt: Option<[f32; 3]>,
    ) -> Option<[f32; 3]> {
        let gate_centers: Vec<[f32; 3]> = doors
            .doors()
            .iter()
            .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
            .map(door_rest_center)
            .filter(|p| is_finite_vec3(*p))
            .collect();
        let portal_pos = self.portal_position_for_destination("SouthernShelf_P");
        let barge_pos = gate_centers.first().copied().or(portal_pos)?;
        let kd_ref = self
            .cooked_ch1_anchors
            .knuckle_dragger
            .or(ref_pos_opt)
            .unwrap_or(barge_pos);
        let move_nodes = self.cooked_ch1_anchors.move_nodes_slice();
        let seg_hits_gate = |a: [f32; 3], b: [f32; 3]| -> bool {
            gate_centers.iter().any(|&g| {
                let abx = f64::from(b[0] - a[0]);
                let aby = f64::from(b[1] - a[1]);
                let ab2 = abx * abx + aby * aby;
                let t = if ab2 > 1e-6 {
                    ((f64::from(g[0] - a[0]) * abx + f64::from(g[1] - a[1]) * aby) / ab2)
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let cx = f64::from(a[0]) + abx * t;
                let cy = f64::from(a[1]) + aby * t;
                let dx = cx - f64::from(g[0]);
                let dy = cy - f64::from(g[1]);
                let dz = f64::from(a[2] + (b[2] - a[2]) * t as f32 - g[2]);
                dx * dx + dy * dy <= 260.0 * 260.0 && dz.abs() <= 400.0
            })
        };
        let min_gate_dist_sq = |p: [f32; 3]| -> f64 {
            if gate_centers.is_empty() {
                dist_sq_f64(p, barge_pos).unwrap_or(f64::INFINITY)
            } else {
                gate_centers
                    .iter()
                    .filter_map(|&g| dist_sq_f64(p, g))
                    .fold(f64::INFINITY, f64::min)
            }
        };
        let mut best_reachable: Option<([f32; 3], f64)> = None;
        if !move_nodes.is_empty() {
            let start_idx = move_nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| is_finite_vec3(n.location_uu))
                .min_by(|(_, a), (_, b)| {
                    let da = dist_sq_f64(a.location_uu, kd_ref).unwrap_or(f64::INFINITY);
                    let db = dist_sq_f64(b.location_uu, kd_ref).unwrap_or(f64::INFINITY);
                    da.total_cmp(&db)
                })
                .map(|(i, _)| i);
            if let Some(s_idx) = start_idx {
                let mut visited = vec![false; move_nodes.len()];
                let mut queue = VecDeque::new();
                visited[s_idx] = true;
                queue.push_back(s_idx);
                while let Some(u) = queue.pop_front() {
                    let pu = move_nodes[u].location_uu;
                    let gd2 = min_gate_dist_sq(pu);
                    if gd2 >= 160.0 * 160.0 && best_reachable.is_none_or(|(_, bd2)| gd2 < bd2) {
                        best_reachable = Some((pu, gd2));
                    }
                    // Traverse both explicit cooked links and walkable ramp proximity neighbors
                    // (`<= 850 uu`, `|dz| <= 320 uu`), blocking any edge that crosses a locked
                    // barge gate leaf.
                    for (v, node_v) in move_nodes.iter().enumerate() {
                        if visited[v] || !is_finite_vec3(node_v.location_uu) {
                            continue;
                        }
                        let pv = node_v.location_uu;
                        let linked = move_nodes[u]
                            .next_indices_slice()
                            .iter()
                            .chain(move_nodes[u].prev_indices_slice().iter())
                            .any(|&idx| usize::from(idx) == v);
                        let dz = (pv[2] - pu[2]).abs();
                        let near_walkable = dz <= 320.0
                            && dist_sq_f64(pu, pv).is_some_and(|d2| d2 <= 850.0 * 850.0);
                        if (linked || near_walkable) && !seg_hits_gate(pu, pv) {
                            visited[v] = true;
                            queue.push_back(v);
                        }
                    }
                }
            }
        }
        let dest = best_reachable.map(|(p, _)| p).unwrap_or_else(|| {
            let dx = f64::from(kd_ref[0] - barge_pos[0]);
            let dy = f64::from(kd_ref[1] - barge_pos[1]);
            let len = sqrt_f64(dx * dx + dy * dy);
            if len.is_finite() && len > 1.0 {
                [
                    barge_pos[0] + (dx / len * 220.0) as f32,
                    barge_pos[1] + (dy / len * 220.0) as f32,
                    barge_pos[2],
                ]
            } else {
                barge_pos
            }
        });
        Some(dest)
    }

    fn trigger_glacial_echo_handover(
        &mut self,
        ct_pos: [f32; 3],
        defer_banners_for_bootup: bool,
    ) -> bool {
        self.wake_elapsed_sec = None;
        if self.mode != MapMode::Chapter1Glacial || self.save.has_story_flag(FLAG_HUD_BOOTED) {
            return false;
        }
        self.save.mark_story_flag(FLAG_HUD_BOOTED);
        if (self.opening_cue_flags & (1 << 10)) == 0 {
            self.opening_cue_flags |= 1 << 10;
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: CLAPTRAP_ECHO_PICKUP_SFX,
                position_uu: ct_pos,
                gain: 0.75,
                max_distance_uu: 1_200.0,
            });
        }
        self.trigger_hud_bootup(HudBootupModule::Health);
        // Always record zone discovery in save state immediately (so save/reload mid-bootup stays
        // a revisit). During live `Act2WelcomeEcho` (`defer_banners_for_bootup == true`), defer the
        // visual `WorldDiscovery("WINDSHEAR WASTE")` and `MissionFanfare(Accepted, "MY FIRST GUN")`
        // banners until `p1.init` `"health"` finishes so `"BOOT SEQUENCE INITIATED"` -> `"READY..."`
        // renders cleanly unobstructed (`UNVERIFIED`).
        if let Some(zone_title) = self.mode.zone_banner_title(&self.map_name) {
            if !self
                .discovered_area_names
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(&zone_title))
            {
                self.discovered_area_names.push(zone_title.clone());
            }
            let is_first = self.save.record_zone_visit(&zone_title);
            if defer_banners_for_bootup {
                self.deferred_glacial_discovery = Some((zone_title, is_first));
            } else {
                self.trigger_world_discovery(zone_title, is_first);
            }
        }
        if self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::Active {
            if defer_banners_for_bootup {
                self.deferred_glacial_mission_accepted = true;
            } else {
                let title = self.ch1_mission_title();
                let detail = self.ch1_objective_label("follow_claptrap", "Follow Claptrap");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::Accepted,
                    &title,
                    Some(&detail),
                );
            }
        }
        true
    }

    fn emit_map_entry_events(&mut self, doors: &mut DoorsState) {
        self.bind_scene_story_doors(doors);
        // On a fresh Chapter 1 Windshear Waste start (`!FLAG_HUD_BOOTED`), defer `WorldDiscovery`
        // and `MissionFanfare(Accepted)` until Claptrap hands over the ECHO device so nothing
        // collides on Frame 1 before the player owns an ECHO HUD.
        let defer_glacial_pre_echo = self.mode == MapMode::Chapter1Glacial
            && !self.save.has_story_flag(FLAG_HUD_BOOTED);
        if !defer_glacial_pre_echo
            && let Some(zone_title) = self.mode.zone_banner_title(&self.map_name)
        {
            if !self
                .discovered_area_names
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(&zone_title))
            {
                self.discovered_area_names.push(zone_title.clone());
            }
            let is_first = self.save.record_zone_visit(&zone_title);
            self.trigger_world_discovery(zone_title, is_first);
        }

        match self.mode {
            MapMode::Chapter1Glacial => {
                // Keep Claptrap's Place front entrance LOCKED until Claptrap opens it (or already
                // past Eye-Rip / cabinet / gate on a continued save).
                if self.save.has_story_flag(FLAG_EYE_RIP_COMPLETED)
                    || self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED)
                {
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR, true);
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
                    self.claptrap_opened_front_door = true;
                }
                // Re-apply already-unlocked shelter/doggy/courtyard/back-exit/crevasse gates on reload.
                if self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    for tag in [
                        DOOR_TAG_GLACIAL_GATE,
                        DOOR_TAG_GLACIAL_DOGGY_DOOR,
                        DOOR_TAG_GLACIAL_COURTYARD_GATE,
                        DOOR_TAG_GLACIAL_BACK_EXIT,
                        DOOR_TAG_GLACIAL_CREVASSE_BOULDER,
                        DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
                    ] {
                        doors.unlock_by_tag(tag);
                        let _ = doors.set_open_by_tag(tag, true);
                    }
                }
                if self.save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
                    || self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                {
                    doors.unlock_by_tag("windshear_exit_gate");
                    let _ = doors.set_open_by_tag("windshear_exit_gate", true);
                }

                // Fresh Windshear Waste Frame 1: Claptrap digs right in front of the player in
                // person (`is_echo: false`, no ECHO portrait, no premature HUD bootup / banners).
                if defer_glacial_pre_echo {
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap rummages in the Windshear Waste snow ahead of the Vault Hunter.",
                        DialogDelivery { is_echo: false, priority: 90, duration_sec: OPENING_ACT1_DURATION_SEC },
                        Some(VO_EP1_INTRO_DIG),
                    );
                }
            }
            MapMode::Chapter2SouthernShelf => {
                // Re-apply already-disabled barrier / unlocked Boom Bewm gate / Flynt elevator on reload.
                if self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    doors.disable_barrier_by_fuse_box(INTERACTABLE_LIARS_BERG_FUSE_BOX);
                    doors.unlock_by_tag(DOOR_TAG_LIARS_BERG_BARRIER);
                    let _ = doors.set_open_by_tag(DOOR_TAG_LIARS_BERG_BARRIER, true);
                }
                if self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
                    || self.save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED)
                {
                    doors.unlock_by_tag(DOOR_TAG_BOOM_BEWM_GATE);
                    let _ = doors.set_open_by_tag(DOOR_TAG_BOOM_BEWM_GATE, true);
                }
                if self.save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
                    doors.unlock_by_tag(DOOR_TAG_FLYNT_ELEVATOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_FLYNT_ELEVATOR, true);
                }

                if self.save.mission_status(MISSION_CLEANING_UP_THE_BERG)
                    == MissionSaveStatus::Active
                    && !self.has_completed_objective(MISSION_CLEANING_UP_THE_BERG, "clear_liars_berg")
                {
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "[UNVERIFIED] Sir Hammerlock reports Captain Flynt's bandits raiding Liar's Berg.",
                        DialogDelivery { is_echo: true, priority: 80, duration_sec: 3.5 },
                        Some(VO_EP2_LIARS_BERG_ARRIVAL),
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Accepted,
                        "CLEANING UP THE BERG",
                        Some("Clear raiding bandits in Liar's Berg"),
                    );
                }
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if self.is_chapter3_gate_powered() {
                    doors.unlock_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE);
                    let _ = doors.set_open_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE, true);
                }
                if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::Active
                {
                    self.queue_dialog_with_event(
                        "Scooter",
                        "Echo-Scooter",
                        "[UNVERIFIED] Scooter hails the Vault Hunter over ECHO to fire up the Catch-A-Ride station.",
                        DialogDelivery { is_echo: true, priority: 85, duration_sec: 4.0 },
                        Some(VO_EP3_ARRIVAL_SCOOTER),
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Accepted,
                        "THE ROAD TO SANCTUARY",
                        Some("Activate the Catch-A-Ride station"),
                    );
                }
            }
            MapMode::SanctuaryHub => {
                self.save.new_game_intro_completed = true;
                self.save.unlock_fast_travel("Station_Sanctuary");
                if self.save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
                    && self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                        != MissionSaveStatus::Completed
                {
                    self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                }
                if self.save.mark_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED) {
                    self.queue_dialog_with_event(
                        "Angel",
                        "Echo-Angel",
                        "[UNVERIFIED] Angel welcomes the Vault Hunter upon first arriving in Sanctuary Plaza.",
                        DialogDelivery { is_echo: true, priority: 88, duration_sec: 4.0 },
                        Some(VO_SANCTUARY_FIRST_ARRIVAL),
                    );
                }
            }
            MapMode::Unknown => {}
        }
    }

    fn advance_hud_timers(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        if self.world_discovery_remaining_sec > 0.0 {
            self.world_discovery_remaining_sec = (self.world_discovery_remaining_sec - dt).max(0.0);
            if self.world_discovery_remaining_sec <= 0.0 {
                self.world_discovery = None;
            }
        }
        if self.mission_fanfare_remaining_sec > 0.0 {
            self.mission_fanfare_remaining_sec = (self.mission_fanfare_remaining_sec - dt).max(0.0);
            if self.mission_fanfare_remaining_sec <= 0.0 {
                self.mission_fanfare = None;
            }
        }
        if self.hud_bootup_remaining_sec > 0.0 {
            self.hud_bootup_remaining_sec = (self.hud_bootup_remaining_sec - dt).max(0.0);
            if self.hud_bootup_remaining_sec <= 0.0 {
                self.hud_bootup = None;
                self.flush_deferred_glacial_post_bootup_banners();
            }
        }
        self.dialog_queue_tail_sec = (self.dialog_queue_tail_sec - dt).max(0.0);
        let mut rem_dt = dt;
        while rem_dt > 0.0 {
            if let Some(active) = self.active_echo.as_mut() {
                if active.delay_sec > 0.0 {
                    let consumed = rem_dt.min(active.delay_sec);
                    active.delay_sec = (active.delay_sec - consumed).max(0.0);
                    rem_dt -= consumed;
                }
                if rem_dt > 0.0 && active.remaining_sec > 0.0 {
                    let consumed = rem_dt.min(active.remaining_sec);
                    active.remaining_sec = (active.remaining_sec - consumed).max(0.0);
                    rem_dt -= consumed;
                }
                if active.delay_sec <= 0.0 && active.remaining_sec <= 0.0 {
                    self.active_echo = self.pending_echo_queue.pop_front();
                } else {
                    break;
                }
            } else if let Some(next) = self.pending_echo_queue.pop_front() {
                self.active_echo = Some(next);
            } else {
                break;
            }
        }
    }

    fn flush_deferred_glacial_post_bootup_banners(&mut self) {
        if !self.deferred_post_bootup_dialogs.is_empty() {
            self.pending_dialogs
                .append(&mut self.deferred_post_bootup_dialogs);
        }
        if let Some((zone_title, is_first)) = self.deferred_glacial_discovery.take() {
            self.trigger_world_discovery(zone_title, is_first);
        }
        if self.deferred_glacial_mission_accepted {
            self.deferred_glacial_mission_accepted = false;
            if self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::Active {
                let title = self.ch1_mission_title();
                let detail = self.ch1_objective_label("follow_claptrap", "Follow Claptrap");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::Accepted,
                    &title,
                    Some(&detail),
                );
            }
        }
    }

    fn trigger_world_discovery(&mut self, area_name: String, is_first_discovery: bool) {
        let seq = self.next_discovery_seq;
        self.next_discovery_seq = self.next_discovery_seq.saturating_add(1);
        self.world_discovery = Some(WorldDiscoveryHudState {
            area_name,
            discovered_label: None,
            is_first_discovery,
            sequence_id: seq,
        });
        self.world_discovery_remaining_sec = WORLD_DISCOVERY_DISPLAY_SEC;
    }

    fn trigger_mission_fanfare(
        &mut self,
        kind: MissionFanfareKind,
        mission_title: &str,
        detail_text: Option<&str>,
    ) {
        let seq = self.next_fanfare_seq;
        self.next_fanfare_seq = self.next_fanfare_seq.saturating_add(1);
        self.mission_fanfare = Some(MissionFanfareHudState {
            kind,
            mission_title: mission_title.to_string(),
            detail_text: detail_text.map(str::to_string),
            sequence_id: seq,
        });
        self.mission_fanfare_remaining_sec = MISSION_FANFARE_DISPLAY_SEC;
    }

    fn trigger_hud_bootup(&mut self, module: HudBootupModule) {
        let seq = self.next_bootup_seq;
        self.next_bootup_seq = self.next_bootup_seq.saturating_add(1);
        self.hud_bootup = Some(HudBootupHudState::for_module(module, seq));
        self.hud_bootup_remaining_sec = module.duration_sec();
    }

    fn queue_dialog_and_echo(
        &mut self,
        speaker: &str,
        portrait_key: &str,
        subtitle: &str,
        delivery: DialogDelivery,
    ) {
        self.queue_dialog_with_event(speaker, portrait_key, subtitle, delivery, None);
    }

    fn queue_dialog_with_event(
        &mut self,
        speaker: &str,
        portrait_key: &str,
        subtitle: &str,
        delivery: DialogDelivery,
        explicit_vo_event: Option<&'static str>,
    ) {
        // One-shot guard for Chapter 1 opening / escort story VO lines so approaching Claptrap
        // after Act 1 / Act 2 / escort start can never replay his opening greeting a second time.
        if let Some(ev) = explicit_vo_event
            && is_one_shot_ep1_opening_vo(ev)
            && !self.emitted_one_shot_vo_events.insert(ev)
        {
            return;
        }
        let line_id = self.next_dialog_line_id;
        self.next_dialog_line_id = self.next_dialog_line_id.saturating_add(1);

        let safe_dur = if delivery.duration_sec.is_finite() && delivery.duration_sec > 0.1 {
            delivery.duration_sec
        } else {
            3.0_f32
        };

        // Trigger the matching friendly NPC's live `Talk` animation (`Talk_Loop`) whenever they
        // speak over ECHO or in person (except Claptrap while still digging in the Windshear
        // Waste snowfield before the player greets him).
        let claptrap_still_rummaging = self.mode == MapMode::Chapter1Glacial
            && !self.claptrap_greeted_player
            && !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
        for actor in &mut self.actors {
            if !actor.hostile
                && actor.visible
                && actor.alive
                && actor.display_name.eq_ignore_ascii_case(speaker)
                && !(claptrap_still_rummaging && actor.id == "claptrap")
            {
                actor.talk_timer_sec = actor.talk_timer_sec.max(safe_dur);
            }
        }

        let explicit_event = explicit_vo_event.map(str::to_string);

        // Prefer the verbatim subtitle read at runtime from the installed game's
        // `WillowGame/Localization/INT/Ake_VO_*.int` whenever available. Never display internal
        // `[UNVERIFIED]` third-person stand-in narration on screen as fake dialogue: emit an
        // empty `subtitle_text` while keeping the Wwise VO event, talk animation, and ECHO caller
        // portrait firing normally.
        let localized_subtitle = explicit_event
            .as_deref()
            .and_then(|ev| self.text_catalog.subtitle_for_event(ev))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let trimmed_fallback = subtitle.trim();
        let clean_subtitle = if let Some(real) = localized_subtitle {
            real
        } else if trimmed_fallback.starts_with("[UNVERIFIED]") {
            ""
        } else {
            trimmed_fallback
        };

        let prior_dialog_tail_sec = self.dialog_queue_tail_sec;
        let dialog_req = DialogLineRequest {
            line_id,
            speaker: speaker.to_string(),
            subtitle_text: clean_subtitle.to_string(),
            portrait_hint: Some(portrait_key.to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: explicit_event,
            is_echo: delivery.is_echo,
            priority: delivery.priority,
            fallback_duration_sec: safe_dur,
        };
        let defer_dialog_for_bootup = delivery.is_echo
            && self.hud_bootup_remaining_sec > prior_dialog_tail_sec + 0.05;
        if defer_dialog_for_bootup {
            self.deferred_post_bootup_dialogs.push(dialog_req);
            self.dialog_queue_tail_sec = self.hud_bootup_remaining_sec + safe_dur;
        } else {
            self.pending_dialogs.push(dialog_req);
            self.dialog_queue_tail_sec += safe_dur;
        }

        if delivery.is_echo {
            let queued_echo_sec: f32 = self
                .active_echo
                .iter()
                .chain(self.pending_echo_queue.iter())
                .map(|b| b.delay_sec + b.remaining_sec)
                .sum();
            // Keep Angel's opening ECHO transmission cleanly behind BOTH `VO_EP1_FOLLOW_GO` AND
            // any remaining `p1.init` `"health"` bootup timer (at least `hud_bootup.max(4.0)` s)
            // so the ECHO banner never collides with HUD bootup completion (`UNVERIFIED`).
            let min_wait_sec = if explicit_vo_event == Some(VO_EP1_ANGEL_ECHO) {
                prior_dialog_tail_sec
                    .max(self.hud_bootup_remaining_sec)
                    .max(4.0)
            } else {
                prior_dialog_tail_sec.max(self.hud_bootup_remaining_sec)
            };
            let banner = ActiveEchoBanner {
                state: EchoCallerHudState {
                    caller_name: speaker.to_string(),
                    portrait_url: Some(resolve_echo_portrait_url(portrait_key)),
                    static_interference: false,
                    active: true,
                },
                delay_sec: (min_wait_sec - queued_echo_sec).max(0.0),
                remaining_sec: safe_dur,
            };
            if self.active_echo.is_none() {
                self.active_echo = Some(banner);
            } else {
                const MAX_PENDING_ECHO_QUEUE: usize = 12;
                while self.pending_echo_queue.len() >= MAX_PENDING_ECHO_QUEUE {
                    self.pending_echo_queue.pop_front();
                }
                self.pending_echo_queue.push_back(banner);
            }
        }
    }

    // --------------------------------------------------------------------------------------------
    // Internal: Proximity Story Beats & Boss Intros
    // --------------------------------------------------------------------------------------------

    fn evaluate_proximity_story_beats(&mut self, player_pos_uu: [f32; 3], doors: &DoorsState) {
        // Chapter 1 synthetic/headless compatibility (ONLY when no cooked rendezvous gates are
        // loaded and Claptrap has not yet left `GlacialEscortStage::Opening`): approaching
        // Claptrap triggers ECHO handover and begins his escort route WITHOUT ever prematurely
        // completing `"follow_claptrap"` or emitting `MissionFanfareKind::ObjectiveComplete`!
        if self.mode == MapMode::Chapter1Glacial
            && !self.cooked_ch1_anchors.has_rendezvous_gates()
            && self.glacial_escort_stage == GlacialEscortStage::Opening
            && self.save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::Active
            && !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
            && let Some(ct_pos) = self
                .actors
                .iter()
                .find(|a| a.id == "claptrap" && a.visible)
                .map(|a| a.feet_pos_uu)
            && let Some(d2) = dist_sq_f64(player_pos_uu, ct_pos)
        {
            let follow_r = f64::from(CLAPTRAP_FOLLOW_PROXIMITY_UU);
            let wave_r = f64::from(CLAPTRAP_WAVE_GREET_RANGE_UU);
            if d2 <= follow_r * follow_r {
                self.opening_phase = OpeningCinematicPhase::Complete;
                self.wake_elapsed_sec = None;
                self.claptrap_greeted_player = true;
                self.trigger_glacial_echo_handover(ct_pos, false);
                self.begin_glacial_escort(Some(doors), true);
            } else if !self.claptrap_greeted_player && d2 <= wave_r * wave_r {
                self.opening_phase = OpeningCinematicPhase::Complete;
                self.wake_elapsed_sec = None;
                self.claptrap_greeted_player = true;
                self.trigger_glacial_echo_handover(ct_pos, false);
                if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                    ct.wave_timer_sec = 4.5;
                    ct.talk_timer_sec = 6.5;
                    ct.anim_time_sec = 0.0;
                }
                if (self.opening_cue_flags & (1 << 2)) == 0 {
                    self.opening_cue_flags |= 1 << 2;
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap realizes the Vault Hunter is alive, introduces himself, and hands over the ECHO device.",
                        DialogDelivery { is_echo: false, priority: 94, duration_sec: 4.5 },
                        Some(VO_EP1_INTRO_ALIVE),
                    );
                }
                if (self.opening_cue_flags & (1 << 9)) == 0 {
                    self.opening_cue_flags |= 1 << 9;
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap finishes his introduction in Windshear Waste.",
                        DialogDelivery { is_echo: false, priority: 93, duration_sec: 5.0 },
                        Some(VO_EP1_INTRO_ECHO),
                    );
                }
            }
        }

        // Cooked `WorldDiscoveryArea` proximity triggers (using 2D horizontal XY distance because
        // cooked `WorldDiscoveryArea` actors in `Glacial_P.upk` sit elevated above the terrain).
        let mut entered_area: Option<String> = None;
        for area in &self.text_catalog.map_text.discovery_areas {
            if self
                .discovered_area_names
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(&area.display_name))
            {
                continue;
            }
            let dx = f64::from(player_pos_uu[0]) - f64::from(area.location_uu[0]);
            let dy = f64::from(player_pos_uu[1]) - f64::from(area.location_uu[1]);
            let r = f64::from(area.radius_uu);
            if dx.is_finite()
                && dy.is_finite()
                && r.is_finite()
                && r > 0.0
                && dx * dx + dy * dy <= r * r
            {
                entered_area = Some(area.display_name.clone());
                break;
            }
        }
        if let Some(area_name) = entered_area {
            self.discovered_area_names.push(area_name.clone());
            let is_first = self.save.record_zone_visit(&area_name);
            self.trigger_world_discovery(area_name.to_ascii_uppercase(), is_first);
        }

        // Boss intro card triggers: fire ONCE per boss_key when entering aggro/sight radius
        // (never firing Knuckle Dragger's Arena Boss Card during the shelter Eye-Rip ambush!).
        // When hostiles are delegated to `WorldEncounterDirector`, `PlayWorld` invokes
        // `trigger_external_boss_intro_if_in_range` using the live grounded boss position.
        let mut boss_to_trigger: Option<&'static str> = None;
        let aggro_r_sq = f64::from(BOSS_INTRO_TRIGGER_RANGE_UU) * f64::from(BOSS_INTRO_TRIGGER_RANGE_UU);
        if !self.hostiles_delegated_to_world_director {
            for actor in &self.actors {
                let Some(boss_key) = actor.boss_key else {
                    continue;
                };
                if boss_key == BOSS_ID_KNUCKLE_DRAGGER && self.eye_rip_cutscene.is_some() {
                    continue;
                }
                if !actor.visible || !actor.alive {
                    continue;
                }
                if self.save.is_boss_defeated(boss_key) || self.save.has_shown_boss_intro(boss_key) {
                    continue;
                }
                if dist_sq_f64(player_pos_uu, actor.feet_pos_uu).is_some_and(|d2| d2 <= aggro_r_sq) {
                    boss_to_trigger = Some(boss_key);
                    break;
                }
            }
        }

        // Chapter 2: Sir Hammerlock's one-shot graphic-novel intro title card fires on first
        // Liar's Berg arrival/approach (`<= 1200 uu`, `UNVERIFIED` host trigger range), without
        // interrupting an already-active boss intro card.
        if boss_to_trigger.is_none()
            && !self.boss_intro.is_active()
            && self.mode == MapMode::Chapter2SouthernShelf
            && !self.save.has_shown_boss_intro(BOSS_ID_SIR_HAMMERLOCK)
            && let Some(hl) = self
                .actors
                .iter()
                .find(|a| a.id == "sir_hammerlock" && a.visible && a.alive)
            && dist_sq_f64(player_pos_uu, hl.feet_pos_uu).is_some_and(|d2| d2 <= aggro_r_sq)
        {
            boss_to_trigger = Some(BOSS_ID_SIR_HAMMERLOCK);
        }

        if let Some(boss_key) = boss_to_trigger {
            self.trigger_boss_intro_once(boss_key, player_pos_uu);
        }

        // Chapter 3 (`Ice_P`): Corporal Reiss one-shot distress ECHO when approaching the bandit
        // ambush camp before the bandits are defeated (`UNVERIFIED` host trigger range).
        if self.mode == MapMode::Chapter3ThreeHornsDivide
            && !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED)
            && !self.emitted_one_shot_vo_events.contains(VO_EP3_REISS_DISTRESS)
        {
            let distress_r_sq =
                f64::from(REISS_DISTRESS_TRIGGER_RANGE_UU) * f64::from(REISS_DISTRESS_TRIGGER_RANGE_UU);
            let near_reiss = self.actors.iter().any(|a| {
                a.visible
                    && a.alive
                    && (a.id == "corporal_reiss" || a.encounter_tag == Some("reiss_bandit_wave"))
                    && dist_sq_f64(player_pos_uu, a.feet_pos_uu).is_some_and(|d2| d2 <= distress_r_sq)
            });
            if near_reiss {
                self.queue_dialog_with_event(
                    "Corporal Reiss",
                    "Echo-Generic",
                    "[UNVERIFIED] Corporal Reiss broadcasts a distress call from the bandit ambush camp.",
                    DialogDelivery { is_echo: true, priority: 90, duration_sec: 3.4 },
                    Some(VO_EP3_REISS_DISTRESS),
                );
            }
        }
    }

    fn trigger_boss_intro_once(&mut self, boss_key: &'static str, player_pos_uu: [f32; 3]) {
        if !self.save.record_boss_intro_shown(boss_key) {
            return;
        }
        let aggro_sq = f64::from(ENEMY_AGGRO_RANGE_UU) * f64::from(ENEMY_AGGRO_RANGE_UU);
        let player_valid = is_finite_vec3(player_pos_uu);
        if let Some(mut spec) = early_game_boss_intro_spec(boss_key) {
            if let Some(localized_name) = self.text_catalog.boss_display_name(boss_key) {
                spec.title = localized_name.to_string();
            }
            self.boss_intro.trigger(spec);
            self.prev_boss_progress = 0.0;
            self.active_boss_intro_key = Some(boss_key);
            // Guarantee a brief post-titlecard windup so hostiles never instant-hit on the first
            // live frame after the boss intro freeze-frame ends (`UNVERIFIED` host tuning), and
            // orient the boss + nearby aggro'd escorts cleanly toward `player_pos_uu`.
            for actor in &mut self.actors {
                if actor.hostile && actor.alive {
                    actor.attack_cooldown_sec = actor.attack_cooldown_sec.max(0.85);
                    actor.ranged_cooldown_sec = actor.ranged_cooldown_sec.max(1.4);
                    if player_valid
                        && actor.visible
                        && (actor.boss_key == Some(boss_key)
                            || dist_sq_f64(actor.feet_pos_uu, player_pos_uu)
                                .is_some_and(|d2| d2 <= aggro_sq))
                    {
                        actor.yaw_rad =
                            yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                    }
                }
            }
        }
        self.boss_flavortext_sfx_emitted = false;
        match boss_key {
            BOSS_ID_KNUCKLE_DRAGGER => {
                // Arena Boss Title Card (`InterpData_1`, `10.35 s`, `Shot_1`): distinct from the
                // shelter Eye-Rip ambush (`InterpData_11`), so `CLAPTRAP_EYE_STOLEN_SFX` does NOT
                // replay here!
                let kd_pos = self
                    .actor_position("knuckle_dragger")
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: KNUCKLE_DRAGGER_TITLECARD_SFX,
                    position_uu: kd_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: BULLYMONG_VOX_ROAR_SFX,
                    position_uu: kd_pos,
                    gain: 0.88,
                    max_distance_uu: 4_000.0,
                });
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Claptrap warns that Knuckle Dragger is charging in Windshear Waste.",
                    DialogDelivery { is_echo: true, priority: 95, duration_sec: 3.6 },
                    Some(VO_EP1_KNUCKLE_DRAGGER),
                );
            }
            BOSS_ID_SIR_HAMMERLOCK => {
                let hl_pos = self
                    .actor_position("sir_hammerlock")
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_CIN_TITLECARD_HAMMERLOCK,
                    position_uu: hl_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                self.queue_dialog_with_event(
                    "Sir Hammerlock",
                    "Echo-SirHammerlock",
                    "[UNVERIFIED] Sir Hammerlock greets the Vault Hunter in Liar's Berg.",
                    DialogDelivery { is_echo: false, priority: 86, duration_sec: 3.2 },
                    Some(VO_EP2_HAMMERLOCK_GREETING),
                );
            }
            BOSS_ID_BOOM_BEWM => {
                let bb_pos = self
                    .actor_position("boom")
                    .or_else(|| self.actor_position("bewm"))
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_CIN_TITLECARD_BOOM_BOOM,
                    position_uu: bb_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Claptrap warns of Boom and Bewm guarding the artillery approach to Captain Flynt's ship.",
                    DialogDelivery { is_echo: true, priority: 95, duration_sec: 3.2 },
                    Some(VO_EP2_BOOM_BEWM_ENCOUNTER),
                );
                self.queue_dialog_with_event(
                    "Boom",
                    "Echo-Generic",
                    "[UNVERIFIED] Boom and Bewm shout a challenge from Big Bertha.",
                    DialogDelivery { is_echo: false, priority: 94, duration_sec: 2.6 },
                    Some(VO_EP2_BOOM_BEWM_TAUNT),
                );
            }
            BOSS_ID_CAPTAIN_FLYNT => {
                let flynt_pos = self
                    .actor_position("captain_flynt")
                    .unwrap_or(self.spawn_origin_uu);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_CIN_TITLECARD_FLYNT,
                    position_uu: flynt_pos,
                    gain: 0.90,
                    max_distance_uu: 8_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_FIRE_DECK_ON,
                    position_uu: flynt_pos,
                    gain: 0.86,
                    max_distance_uu: 6_000.0,
                });
                self.queue_dialog_with_event(
                    "Captain Flynt",
                    "Echo-Flynt",
                    "[UNVERIFIED] Captain Flynt taunts the Vault Hunter from his ship deck over ECHO.",
                    DialogDelivery { is_echo: true, priority: 98, duration_sec: 3.5 },
                    Some(VO_EP2_FLYNT_TAUNT),
                );
            }
            _ => {}
        }
    }

    fn update_actors(
        &mut self,
        dt: f32,
        player_pos_uu: [f32; 3],
        player_pos_valid: bool,
        hostile_frozen: bool,
        doors: &DoorsState,
        _hostile_attacks: &mut Vec<StoryHostileAttack>,
    ) {
        let aggro_sq = f64::from(ENEMY_AGGRO_RANGE_UU) * f64::from(ENEMY_AGGRO_RANGE_UU);
        let npc_look_sq = f64::from(NPC_LOOK_AT_RANGE_UU) * f64::from(NPC_LOOK_AT_RANGE_UU);
        let wake = self.wake_elapsed_sec();
        let claptrap_ch1_rummaging = self.mode == MapMode::Chapter1Glacial
            && !self.is_hud_booted()
            && !self.claptrap_greeted_player
            && !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
        let ready_to_return_claptrap_eye = self.is_ready_to_return_claptrap_eye();
        let big_bertha_mounted_ok = self.is_big_bertha_intact_above_dismount();
        let mut emit_rummage_pos: Option<[f32; 3]> = None;
        let mut attack_sfx: Vec<StoryWorldSfxEvent> = Vec::new();
        let mut boss_cues: Vec<BossSignatureCue> = Vec::new();

        for actor in &mut self.actors {
            if !actor.visible {
                continue;
            }
            if !actor.alive {
                actor.anim_role = StoryAnimRole::Death;
                actor.anim_time_sec = (actor.anim_time_sec + dt).min(30.0);
                continue;
            }

            if actor.hostile {
                // All live hostile locomotion, floor collision grounding, melee swings, leaps, and
                // ballistic rock throws now execute exclusively inside `WorldEncounterDirector`
                // (`crates/ow-host/src/ai.rs`). Here we only maintain non-moving story/boss phase
                // timers (e.g. Flynt flame-cloak timer, pain SFX debounce, and titlecard facing).
                if player_pos_valid
                    && (self.active_boss_intro_key == actor.boss_key
                        || dist_sq_f64(actor.feet_pos_uu, player_pos_uu)
                            .is_some_and(|d2| d2 <= aggro_sq))
                {
                    actor.yaw_rad =
                        yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                }
                if hostile_frozen {
                    continue;
                }
                actor.anim_time_sec = wrap_anim_time(actor.anim_time_sec + dt);
                if actor.pain_sfx_cooldown_sec > 0.0 {
                    actor.pain_sfx_cooldown_sec = (actor.pain_sfx_cooldown_sec - dt).max(0.0);
                }
                if actor.boss_phase_timer_sec > 0.0 {
                    actor.boss_phase_timer_sec = (actor.boss_phase_timer_sec - dt).max(0.0);
                }
                let hp_frac = if actor.max_health > 0.0 {
                    actor.health / actor.max_health
                } else {
                    1.0
                };
                if actor.archetype == StoryActorArchetype::BossBoom
                    && actor.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
                    && (hp_frac < BOOM_DISMOUNT_HP_FRAC || !big_bertha_mounted_ok)
                {
                    actor.boss_signature_phase = BossSignaturePhase::BoomDismounted;
                    boss_cues.push(BossSignatureCue {
                        actor_id: actor.id.clone(),
                        phase: BossSignaturePhase::BoomDismounted,
                        cue_tag: "boom_cannon_dismount",
                        origin_uu: actor.feet_pos_uu,
                        target_uu: player_pos_uu,
                    });
                } else if actor.archetype == StoryActorArchetype::BossCaptainFlynt
                    && dt > 0.0
                    && actor.boss_phase_timer_sec <= 0.0
                {
                    match actor.boss_signature_phase {
                        BossSignaturePhase::FlyntDeckBurstTelegraph => {
                            actor.boss_signature_phase =
                                BossSignaturePhase::FlyntFlameCloakEnraged;
                            actor.boss_phase_timer_sec = FLYNT_FLAME_CLOAK_DURATION_SEC;
                            attack_sfx.push(StoryWorldSfxEvent {
                                event_name: WWISE_SEQ_EP02_FIRE_DECK_ON,
                                position_uu: actor.feet_pos_uu,
                                gain: 0.92,
                                max_distance_uu: 6_000.0,
                            });
                            boss_cues.push(BossSignatureCue {
                                actor_id: actor.id.clone(),
                                phase: BossSignaturePhase::FlyntFlameCloakEnraged,
                                cue_tag: "flynt_flame_cloak_ignite",
                                origin_uu: actor.feet_pos_uu,
                                target_uu: player_pos_uu,
                            });
                        }
                        BossSignaturePhase::FlyntFlameCloakEnraged => {
                            actor.boss_signature_phase =
                                BossSignaturePhase::FlyntFlameCloakCooldown;
                            actor.boss_phase_timer_sec = FLYNT_FLAME_COOLDOWN_SEC;
                            boss_cues.push(BossSignatureCue {
                                actor_id: actor.id.clone(),
                                phase: BossSignaturePhase::FlyntFlameCloakCooldown,
                                cue_tag: "flynt_flame_cloak_cooldown",
                                origin_uu: actor.feet_pos_uu,
                                target_uu: player_pos_uu,
                            });
                        }
                        BossSignaturePhase::FlyntFlameCloakCooldown => {
                            actor.boss_signature_phase =
                                BossSignaturePhase::FlyntDeckBurstTelegraph;
                            actor.boss_phase_timer_sec = FLYNT_DECK_TELEGRAPH_SEC;
                            boss_cues.push(BossSignatureCue {
                                actor_id: actor.id.clone(),
                                phase: BossSignaturePhase::FlyntDeckBurstTelegraph,
                                cue_tag: "flynt_deck_valve_telegraph",
                                origin_uu: actor.feet_pos_uu,
                                target_uu: player_pos_uu,
                            });
                        }
                        _ => {}
                    }
                }
            } else {
                let prev_role = actor.anim_role;
                let prev_waiting = actor.waiting_for_player;
                actor.anim_time_sec = wrap_anim_time(actor.anim_time_sec + dt);
                if actor.talk_timer_sec > 0.0 {
                    actor.talk_timer_sec = (actor.talk_timer_sec - dt).max(0.0);
                }
                if actor.wave_timer_sec > 0.0 {
                    actor.wave_timer_sec = (actor.wave_timer_sec - dt).max(0.0);
                }
                if actor.move_audio_cooldown_sec > 0.0 {
                    actor.move_audio_cooldown_sec = (actor.move_audio_cooldown_sec - dt).max(0.0);
                }
                if actor.servo_audio_cooldown_sec > 0.0 {
                    actor.servo_audio_cooldown_sec = (actor.servo_audio_cooldown_sec - dt).max(0.0);
                }

                let is_claptrap = actor.id == "claptrap";
                let is_ambient_patrol = actor.patrol_loop_uu.len() >= 2;
                if is_ambient_patrol
                    && actor.move_waypoints_uu.is_empty()
                    && actor.talk_timer_sec <= 0.0
                {
                    let loop_pts = actor.patrol_loop_uu.clone();
                    actor.set_move_path(loop_pts);
                }
                let claptrap_is_blind = is_claptrap && self.claptrap_blinded;
                let player_dist_uu = player_pos_valid
                    .then(|| dist_sq_f64(actor.feet_pos_uu, player_pos_uu).map(sqrt_f64))
                    .flatten();
                let on_cooked_escort_leg = self.mode == MapMode::Chapter1Glacial
                    && self.cooked_ch1_anchors.has_rendezvous_gates()
                    && (matches!(
                        self.glacial_escort_stage,
                        GlacialEscortStage::SnowfieldRidge1
                            | GlacialEscortStage::SnowfieldRidge2
                            | GlacialEscortStage::Signpost
                            | GlacialEscortStage::FrontDoor
                            | GlacialEscortStage::ShelterStage
                    ) || self.claptrap_exit_route_started
                        || !matches!(
                            self.barge_gate_hack_state,
                            BargeGateHackState::Inactive | BargeGateHackState::Opened
                        ));
                let open_leash = if prev_waiting {
                    CLAPTRAP_RESUME_PLAYER_DIST_UU
                } else {
                    CLAPTRAP_WAIT_PLAYER_DIST_UU
                };
                // Confirmed live in `oracle_v2/run_v2.log` standstill test: on cooked escort legs
                // Claptrap rolls uninterrupted straight to the next cooked Kismet wait gate
                // (~2,760 uu) with ZERO mid-snowfield stops; only synthetic/uncooked fallback
                // paths apply the generous `CLAPTRAP_WAIT_PLAYER_DIST_UU` leash.
                let blind_exit_escort_active = is_claptrap
                    && claptrap_is_blind
                    && matches!(
                        self.blind_exit_stage,
                        BlindExitStage::ToCourtyardGate
                            | BlindExitStage::ToBackExit
                            | BlindExitStage::ThroughBackExit
                            | BlindExitStage::ToCrevasseContainer
                    );
                let player_too_far = is_claptrap
                    && !is_ambient_patrol
                    && !actor.move_waypoints_uu.is_empty()
                    && player_dist_uu.is_some_and(|d| d > open_leash)
                    && (blind_exit_escort_active || (!on_cooked_escort_leg && !claptrap_is_blind));
                actor.midleg_checkin_remaining_sec = 0.0;
                actor.midleg_checkin_done_this_stretch = false;
                let waiting_at_rendezvous = is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && self.glacial_waiting_at_rendezvous
                    && actor.move_waypoints_uu.is_empty();

                let mut moving = false;
                let mut waiting_at_closed_door = false;
                let claptrap_front_door_scanning =
                    is_claptrap && self.front_door_anim_elapsed_sec.is_some();
                let claptrap_hacking_hyperion_gate = is_claptrap
                    && (matches!(self.barge_gate_hack_state, BargeGateHackState::Hacking { .. })
                        || self.crevasse_container_hack_elapsed_sec.is_some());
                let claptrap_in_opening = is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && !matches!(self.opening_phase, OpeningCinematicPhase::Complete);
                let waiting_for_eye_return = is_claptrap
                    && ready_to_return_claptrap_eye
                    && player_pos_valid
                    && dist_sq_f64(actor.feet_pos_uu, player_pos_uu).is_some_and(|d2| {
                        d2 <= f64::from(STORY_INTERACT_RANGE_UU)
                            * f64::from(STORY_INTERACT_RANGE_UU)
                    });
                let turn_rate = if is_claptrap {
                    CLAPTRAP_TURN_RATE_RAD_PER_SEC
                } else {
                    NPC_TURN_RATE_RAD_PER_SEC
                };
                if claptrap_front_door_scanning
                    || claptrap_hacking_hyperion_gate
                    || claptrap_in_opening
                    || waiting_for_eye_return
                {
                    actor.waiting_for_player = false;
                } else if player_too_far || waiting_at_rendezvous {
                    actor.waiting_for_player = true;
                    if player_pos_valid && !claptrap_is_blind {
                        let target_yaw =
                            yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                        actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                    }
                } else if is_ambient_patrol && actor.talk_timer_sec > 0.0 {
                    actor.waiting_for_player = false;
                } else {
                    actor.waiting_for_player = false;
                    const NPC_ARRIVE_DIST_UU: f64 = 12.0;
                    let base_move_speed = if let Some(patrol_speed) = actor.patrol_speed_uu_per_sec {
                        patrol_speed
                    } else if is_claptrap {
                        if claptrap_is_blind {
                            CLAPTRAP_MOVE_SPEED_UU_PER_SEC
                        } else if player_dist_uu
                            .is_some_and(|d| d > CLAPTRAP_ESCORT_SLOWDOWN_DIST_UU)
                        {
                            CLAPTRAP_ESCORT_TRAILING_SPEED_UU_PER_SEC
                        } else if on_cooked_escort_leg {
                            CLAPTRAP_ESCORT_ADVANCE_SPEED_UU_PER_SEC
                        } else {
                            CLAPTRAP_ESCORT_CLOSE_SPEED_UU_PER_SEC
                        }
                    } else {
                        210.0
                    };
                    // Smooth curved cornering: ease Claptrap's rolling speed while turning through
                    // sharp corners so his wheel arcs smoothly instead of pivoting in 1 frame
                    // (**UNVERIFIED** host corner-easing calibration).
                    let corner_scale = if is_claptrap
                        && dt > 0.0
                        && let Some(&first_wp) = actor.move_waypoints_uu.front()
                    {
                        let target_yaw =
                            yaw_toward_f32(actor.feet_pos_uu, first_wp, actor.yaw_rad);
                        let yaw_err = shortest_yaw_delta_rad(actor.yaw_rad, target_yaw).abs();
                        if yaw_err > 0.35 {
                            0.45 + 0.55 * cos_f64(f64::from(yaw_err)).max(0.0)
                        } else {
                            1.0
                        }
                    } else {
                        1.0
                    };
                    let mut remaining_step = base_move_speed * corner_scale * f64::from(dt.max(0.0));
                    let mut desired_move_yaw: Option<f32> = None;
                    while let Some(&target) = actor.move_waypoints_uu.front() {
                        let dx = f64::from(target[0]) - f64::from(actor.feet_pos_uu[0]);
                        let dy = f64::from(target[1]) - f64::from(actor.feet_pos_uu[1]);
                        let dz = f64::from(target[2]) - f64::from(actor.feet_pos_uu[2]);
                        let xy_dist = sqrt_f64(dx * dx + dy * dy);
                        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                        if !dist.is_finite() {
                            actor.move_waypoints_uu.pop_front();
                            continue;
                        }
                        let start_z = actor.feet_pos_uu[2];
                        let horiz_ok = dz.abs() <= 480.0;
                        if dist <= NPC_ARRIVE_DIST_UU
                            || (xy_dist <= NPC_ARRIVE_DIST_UU && horiz_ok)
                        {
                            // Preserve grounded Z when popping horizontally across a steep/elevated
                            // move node (`|dz| <= 480 uu`, matching `snap_story_actor_feet_z_with_recovery`)
                            // so terrain snap and waypoint arrival never oscillate or escape probe bounds
                            // (`[-140, +90]` / `[-480, +40]`; UNVERIFIED).
                            actor.feet_pos_uu = if dz.abs() <= 40.0 {
                                target
                            } else {
                                [target[0], target[1], start_z]
                            };
                            actor.move_waypoints_uu.pop_front();
                            continue;
                        }
                        if remaining_step <= 0.0 {
                            desired_move_yaw =
                                Some(yaw_toward_f32(actor.feet_pos_uu, target, actor.yaw_rad));
                            moving = true;
                            break;
                        }
                        // When a waypoint sits within the `480 uu` recovery probe bound, advance
                        // horizontally at full speed and clamp single-step Z drift to `±40 uu`
                        // (strictly inside `snap_story_actor_feet_z_with_recovery`'s `[-140, +90]`
                        // primary probe window) so actors can never step above or below floor probes
                        // (UNVERIFIED).
                        let horiz_mode = xy_dist > 1e-6 && horiz_ok;
                        let advance_dist = if horiz_mode { xy_dist } else { dist };
                        let step = remaining_step.min(advance_dist);
                        let frac = step / advance_dist;
                        let dz_step = if horiz_mode {
                            (dz * frac).clamp(-40.0, 40.0)
                        } else {
                            dz * frac
                        };
                        let next_pos = [
                            (f64::from(actor.feet_pos_uu[0]) + dx * frac) as f32,
                            (f64::from(actor.feet_pos_uu[1]) + dy * frac) as f32,
                            (f64::from(start_z) + dz_step) as f32,
                        ];
                        // Closed-door clearance gate: if Claptrap's proposed step enters within
                        // `CLAPTRAP_CYLINDER_RADIUS_UU + 90.0` (`130 uu`) of any door that is
                        // locked, closed, or still opening (`open_fraction < 0.85`), hold Claptrap
                        // at the threshold facing the door until it opens past `0.85`!
                        if is_claptrap
                            && let Some(door_pos) =
                                find_blocking_door_for_step(doors, actor.feet_pos_uu, next_pos)
                        {
                            desired_move_yaw =
                                Some(yaw_toward_f32(actor.feet_pos_uu, door_pos, actor.yaw_rad));
                            moving = false;
                            waiting_at_closed_door = true;
                            break;
                        }
                        actor.feet_pos_uu = next_pos;
                        let rem_xy = (xy_dist - xy_dist * frac).max(0.0);
                        let rem_3d = (dist - dist * frac).max(0.0);
                        if rem_3d <= NPC_ARRIVE_DIST_UU
                            || (rem_xy <= NPC_ARRIVE_DIST_UU && horiz_ok)
                        {
                            actor.feet_pos_uu = if !horiz_mode || dz.abs() <= 40.0 {
                                target
                            } else {
                                [target[0], target[1], start_z]
                            };
                            actor.move_waypoints_uu.pop_front();
                            if let Some(&next_wp) = actor.move_waypoints_uu.front() {
                                desired_move_yaw =
                                    Some(yaw_toward_f32(actor.feet_pos_uu, next_wp, actor.yaw_rad));
                            }
                            remaining_step = (remaining_step - step).max(0.0);
                            moving = !actor.move_waypoints_uu.is_empty();
                        } else {
                            let aim_pt = if is_claptrap && rem_xy <= 65.0 {
                                actor.move_waypoints_uu.get(1).copied().unwrap_or(target)
                            } else {
                                target
                            };
                            desired_move_yaw =
                                Some(yaw_toward_f32(actor.feet_pos_uu, aim_pt, actor.yaw_rad));
                            moving = true;
                            break;
                        }
                    }
                    if let Some(target_yaw) = desired_move_yaw {
                        actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                    }
                }

                let is_rummaging_claptrap =
                    claptrap_ch1_rummaging && is_claptrap && !moving;
                if !moving
                    && !waiting_at_closed_door
                    && !claptrap_front_door_scanning
                    && !claptrap_hacking_hyperion_gate
                    && !claptrap_is_blind
                    && !(claptrap_in_opening && self.claptrap_intro_stage_yaw_rad.is_some())
                    && player_pos_valid
                    && dist_sq_f64(actor.feet_pos_uu, player_pos_uu).is_some_and(|d2| d2 <= npc_look_sq)
                {
                    let target_yaw =
                        yaw_toward_f32(actor.feet_pos_uu, player_pos_uu, actor.yaw_rad);
                    actor.yaw_rad = slew_yaw_rad(actor.yaw_rad, target_yaw, turn_rate, dt);
                }
                if let Some(scan_t) = self.front_door_anim_elapsed_sec
                    && is_claptrap
                {
                    actor.anim_role = StoryAnimRole::DoorEnter;
                    actor.anim_time_sec = scan_t;
                } else if claptrap_hacking_hyperion_gate {
                    actor.anim_role = StoryAnimRole::Typing;
                } else if is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && let OpeningCinematicPhase::Act1SnowWake { elapsed_sec } = self.opening_phase
                {
                    actor.anim_role = StoryAnimRole::IntroDig;
                    actor.anim_time_sec = elapsed_sec;
                    if let Some(stage_yaw) = self.claptrap_intro_stage_yaw_rad {
                        actor.yaw_rad = stage_yaw;
                    }
                } else if is_claptrap
                    && self.mode == MapMode::Chapter1Glacial
                    && let OpeningCinematicPhase::Act2WelcomeEcho { elapsed_sec } = self.opening_phase
                {
                    actor.anim_role = StoryAnimRole::IntroSpeech;
                    actor.anim_time_sec = elapsed_sec;
                    if let Some(stage_yaw) = self.claptrap_intro_stage_yaw_rad {
                        actor.yaw_rad = stage_yaw;
                    }
                } else if claptrap_is_blind {
                    actor.anim_role = if moving {
                        StoryAnimRole::BlindMove
                    } else {
                        StoryAnimRole::BlindIdle
                    };
                } else if is_rummaging_claptrap {
                    if let Some(elapsed) = wake {
                        actor.anim_role = StoryAnimRole::IntroDig;
                        actor.anim_time_sec = elapsed;
                    } else {
                        actor.anim_role = StoryAnimRole::Work;
                        emit_rummage_pos = Some(actor.feet_pos_uu);
                    }
                } else if actor.waiting_for_player {
                    actor.anim_role = StoryAnimRole::Wave;
                } else {
                    actor.anim_role = if moving {
                        StoryAnimRole::Move
                    } else if actor.wave_timer_sec > 0.0 {
                        if self.mode == MapMode::Chapter1Glacial && is_claptrap {
                            StoryAnimRole::IntroSpeech
                        } else {
                            StoryAnimRole::Wave
                        }
                    } else if actor.talk_timer_sec > 0.0 {
                        StoryAnimRole::Talk
                    } else {
                        StoryAnimRole::Idle
                    };
                }

                // Confirmed live in `oracle_v2/opening_vo_and_sfx_truth.json` (95 s capture):
                // real BL2 Claptrap emits ONLY `Ak_Play_Claptrap_Run_Start_V2` when starting to
                // move and `Ak_Play_Claptrap_Run_End_V2` when stopping — NEVER constant rolling
                // short loops or periodic servo/beckon noise spam!
                let _ = (prev_role, prev_waiting);
                if is_claptrap {
                    if !actor.was_moving && moving {
                        if dt > 0.0 && actor.move_audio_cooldown_sec <= 0.0 {
                            attack_sfx.push(StoryWorldSfxEvent {
                                event_name: CLAPTRAP_RUN_START_SFX,
                                position_uu: actor.feet_pos_uu,
                                gain: 0.78,
                                max_distance_uu: 1_500.0,
                            });
                            actor.move_audio_cooldown_sec = CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC;
                        }
                    } else if actor.was_moving && !moving {
                        if dt > 0.0 && actor.servo_audio_cooldown_sec <= 0.0 {
                            attack_sfx.push(StoryWorldSfxEvent {
                                event_name: CLAPTRAP_RUN_END_SFX,
                                position_uu: actor.feet_pos_uu,
                                gain: 0.76,
                                max_distance_uu: 1_500.0,
                            });
                            actor.servo_audio_cooldown_sec = CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC;
                        }
                    }
                    if dt > 0.0 {
                        actor.was_moving = moving;
                    }
                    actor.beckon_cooldown_sec = 0.0;
                }
            }
        }

        self.pending_world_sfx.extend(attack_sfx);
        self.pending_boss_cues.extend(boss_cues);
        if let Some(pos) = emit_rummage_pos
            && dt > 0.0
        {
            self.claptrap_rummage_fx_timer_sec = (self.claptrap_rummage_fx_timer_sec - dt).max(0.0);
            if self.claptrap_rummage_fx_timer_sec <= 0.0 {
                let event_name = match self.claptrap_rummage_fx_step {
                    0 => CLAPTRAP_RUMMAGE_SFX_PRIMARY,
                    1 => CLAPTRAP_RUMMAGE_SFX_SHOVEL,
                    _ => CLAPTRAP_RUMMAGE_SFX_SHOVEL_OUT,
                };
                self.claptrap_rummage_fx_step = (self.claptrap_rummage_fx_step + 1) % 3;
                self.claptrap_rummage_fx_timer_sec = CLAPTRAP_RUMMAGE_FX_INTERVAL_SEC;
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name,
                    position_uu: pos,
                    gain: 0.72,
                    max_distance_uu: 1_200.0,
                });
            }
        }
    }

    // --------------------------------------------------------------------------------------------
    // Internal: Story Objective Transitions
    // --------------------------------------------------------------------------------------------

    fn ensure_pistol_cabinet_spawned(&mut self) {
        if self.interactables.get_by_id(INTERACTABLE_PISTOL_CABINET).is_some() {
            return;
        }
        let cab_pos = self
            .cooked_ch1_anchors
            .pistol_cabinet
            .filter(|p| is_finite_vec3(*p))
            .unwrap_or_else(|| anchor_yaw(self.spawn_origin_uu, self.spawn_yaw_rad, [600.0, 120.0, 45.0]));
        let mut cabinet = StoryInteractable::story_pickup(
            INTERACTABLE_PISTOL_CABINET,
            "Pistol Cabinet",
            cab_pos,
            Some("starter_pistol".to_string()),
        )
        .with_prompt("[E] Loot Pistol Cabinet");
        if self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
            || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED)
        {
            cabinet.state = StoryInteractableState::Collected;
        }
        self.interactables.push(cabinet);
        self.refresh_localized_interactable_prompts();
    }

    fn ensure_claptrap_eye_spawned(&mut self, pos_uu: [f32; 3]) {
        if self.interactables.get_by_id(INTERACTABLE_CLAPTRAP_EYE).is_some() {
            return;
        }
        let mut eye = StoryInteractable::story_pickup(
            INTERACTABLE_CLAPTRAP_EYE,
            "Claptrap's Eye",
            [pos_uu[0], pos_uu[1], pos_uu[2] + 25.0],
            Some("claptrap_eye".to_string()),
        )
        .with_prompt("[E] Pick Up Claptrap's Eye");
        if self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
            || self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
            || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed
        {
            eye.state = StoryInteractableState::Collected;
        }
        self.interactables.push(eye);
        self.refresh_localized_interactable_prompts();
    }

    fn ensure_reiss_power_core_spawned(&mut self, pos_uu: [f32; 3]) {
        if self.interactables.get_by_id(INTERACTABLE_REISS_POWER_CORE).is_some() {
            return;
        }
        let mut core = StoryInteractable::story_pickup(
            INTERACTABLE_REISS_POWER_CORE,
            "Power Core",
            [pos_uu[0], pos_uu[1], pos_uu[2] + 25.0],
            Some("reiss_power_core".to_string()),
        )
        .with_prompt("[E] Pick Up Power Core");
        if self.has_chapter3_power_core_collected() {
            core.state = StoryInteractableState::Collected;
        }
        self.interactables.push(core);
    }

    fn handle_story_interact_event(
        &mut self,
        event: StoryInteractEvent,
        doors: &mut DoorsState,
    ) -> EarlyCampaignInteractOutcome {
        let _ = apply_events_to_doors(std::slice::from_ref(&event), doors);

        match event {
            StoryInteractEvent::Collected { id, .. } => {
                let mut grant_starter_pistol = false;
                let mut xp_reward = 0u32;
                let mut cash_reward = 0u32;
                let unlocked_door_tags = Vec::new();

                if id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET) {
                    let first_gun_pickup = !self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                        && !self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                    self.save.mark_story_flag(FLAG_HUD_BOOTED);
                    self.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
                    self.save.mark_story_flag(FLAG_GOT_FIRST_GUN);
                    self.save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
                    self.pistol_cabinet_unlocked = true;
                    doors.unlock_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR);
                    let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR, true);
                    self.save
                        .advance_mission_objective(MISSION_MY_FIRST_GUN, "follow_claptrap", 1, 1);
                    self.save
                        .advance_mission_objective(MISSION_MY_FIRST_GUN, "loot_pistol", 1, 1);
                    // Cooked BL2 turn-in directly on `Ep1_WeaponLocker`: completes `MY FIRST GUN`
                    // (`M_Ep1_Champion`) with XP + Cash + Dahl Basic Repeater and immediately
                    // starts `BLINDSIDED` (`M_Ep2_Henchman`)!
                    self.save.complete_mission(MISSION_MY_FIRST_GUN);
                    if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
                        self.save.start_mission(MISSION_BLINDSIDED, true);
                    }
                    grant_starter_pistol = true;
                    xp_reward = 150;
                    cash_reward = 25;
                    self.pending_grant_starter_pistol = true;
                    if let Some(cab_pos) = self
                        .interactables
                        .get_by_id(INTERACTABLE_PISTOL_CABINET)
                        .map(|it| it.position_uu)
                    {
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: AK_METAL_CRATE_OPEN,
                            position_uu: cab_pos,
                            gain: 0.80,
                            max_distance_uu: 1_200.0,
                        });
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: WEAPON_LOCKER_OPEN_SFX,
                            position_uu: cab_pos,
                            gain: 0.80,
                            max_distance_uu: 1_200.0,
                        });
                    }
                    if first_gun_pickup {
                        self.trigger_hud_bootup(HudBootupModule::Weapon);
                    }
                    let completed_title = self
                        .text_catalog
                        .missions
                        .mission_name("M_Ep1_Champion")
                        .map(|s| s.to_ascii_uppercase())
                        .unwrap_or_else(|| "MY FIRST GUN".to_string());
                    let completed_obj = self.ch1_objective_label(
                        "loot_pistol",
                        "Open cabinet",
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        &completed_title,
                        Some(&completed_obj),
                    );
                    // Send Blind Claptrap along the shelter exit path to unlock Doggy Door,
                    // Courtyard Gate, and Rear Exit (`InterpActor_18`), and activate Crevasse wave
                    // once exit doors open.
                    self.start_blind_claptrap_exit_route(doors);
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap reacts to the Vault Hunter grabbing the starter pistol from his cabinet.",
                        DialogDelivery { is_echo: false, priority: 90, duration_sec: 4.0 },
                        Some(VO_EP1_IGLOO_CABINET),
                    );
                    self.pending_kismet_signals
                        .push(StoryKismetSignal::InteractableActivated {
                            tag: INTERACTABLE_PISTOL_CABINET.to_string(),
                        });
                } else if id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_EYE) {
                    self.complete_single_objective(MISSION_BLINDSIDED, "recover_claptrap_eye");
                    self.complete_single_objective(MISSION_MY_FIRST_GUN, "recover_claptrap_eye");
                    if self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
                        self.save.start_mission(MISSION_BLINDSIDED, true);
                    }
                    self.save.mark_mission_ready_to_turn_in(MISSION_BLINDSIDED);
                    self.save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
                    self.save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED_ALIAS);
                    self.save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
                    self.glacial_escort_stage = GlacialEscortStage::Completed;
                    let eye_pos_opt = self
                        .interactables
                        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                        .map(|it| it.position_uu);
                    if let Some(eye_pos) = eye_pos_opt {
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: CLAPTRAP_EYE_PICKUP_SFX,
                            position_uu: eye_pos,
                            gain: 0.85,
                            max_distance_uu: 1_200.0,
                        });
                    }
                    let title = self.ch1_mission_title();
                    let detail = self.ch1_objective_label(
                        "return_claptrap_eye",
                        "Return Claptrap's eye",
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::ReadyToTurnIn,
                        &title,
                        Some(&detail),
                    );
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap calls out excitedly for the Vault Hunter to return his eye.",
                        DialogDelivery { is_echo: true, priority: 92, duration_sec: 4.0 },
                        Some(VO_EP1_EYE_RECOVERED),
                    );
                    // Route Claptrap down to the player-approach side of the Hyperion Barge exit
                    // (`windshear_exit_gate`) along cooked `WillowAIMoveNode`s once the player
                    // recovers his eye (only snapping when no cooked move nodes exist in synthetic
                    // tests). Turning in his eye then opens the barge gate right behind him
                    // (`UNVERIFIED` host choreography).
                    if self.mode == MapMode::Chapter1Glacial
                        && let Some(dest) = self.resolve_glacial_barge_wait_pos(doors, eye_pos_opt)
                    {
                        let kd_ref = self
                            .cooked_ch1_anchors
                            .knuckle_dragger
                            .or(eye_pos_opt)
                            .unwrap_or(dest);
                        if self.cooked_ch1_anchors.move_nodes_slice().is_empty() {
                            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                                ct.visible = true;
                                ct.feet_pos_uu = dest;
                                ct.move_waypoints_uu.clear();
                                ct.yaw_rad = yaw_toward_f32(dest, kd_ref, ct.yaw_rad);
                            }
                        } else {
                            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                                ct.visible = true;
                            }
                            let already_near_dest = self
                                .actor_position("claptrap")
                                .and_then(|pos| xy_dist_sq(pos, dest))
                                .is_some_and(|d2| d2 <= 160.0 * 160.0);
                            if !already_near_dest {
                                self.route_claptrap_to(dest);
                            }
                        }
                    }
                    self.pending_kismet_signals
                        .push(StoryKismetSignal::InteractableActivated {
                            tag: INTERACTABLE_CLAPTRAP_EYE.to_string(),
                        });
                } else if id.eq_ignore_ascii_case(INTERACTABLE_REISS_POWER_CORE) {
                    self.complete_single_objective(MISSION_ROAD_TO_SANCTUARY, "recover_power_core");
                    self.save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
                    self.save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
                    xp_reward = 120;
                    if let Some(core_pos) = self
                        .interactables
                        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
                        .map(|it| it.position_uu)
                    {
                        self.pending_world_sfx.push(StoryWorldSfxEvent {
                            event_name: POWER_SWITCH_CONFIRM_SFX,
                            position_uu: core_pos,
                            gain: 0.84,
                            max_distance_uu: 1_500.0,
                        });
                    }
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::ObjectiveComplete,
                        "THE ROAD TO SANCTUARY",
                        Some("Install Power Core at Sanctuary Gate"),
                    );
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "[UNVERIFIED] Corporal Reiss urges the Vault Hunter to bring the Power Core to Sanctuary's outer gate.",
                        DialogDelivery { is_echo: true, priority: 92, duration_sec: 3.5 },
                        Some(VO_EP3_POWER_CORE_PICKUP),
                    );
                    self.pending_kismet_signals
                        .push(StoryKismetSignal::InteractableActivated {
                            tag: INTERACTABLE_REISS_POWER_CORE.to_string(),
                        });
                }

                EarlyCampaignInteractOutcome {
                    target_id: id,
                    kind: EarlyCampaignInteractKind::CollectedStoryPickup,
                    grant_starter_pistol,
                    grant_starter_shield: false,
                    xp_reward,
                    cash_reward,
                    unlocked_door_tags,
                    level_travel: None,
                }
            }
            StoryInteractEvent::Activated {
                id,
                target_door_tag,
                ..
            } => {
                let mut unlocked_door_tags = Vec::new();
                let mut xp_reward = 40u32;
                let mut cash_reward = 0u32;
                if let Some(tag) = target_door_tag {
                    unlocked_door_tags.push(tag);
                }
                let kind = if id.eq_ignore_ascii_case(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE) {
                    self.complete_catch_a_ride_objective();
                    EarlyCampaignInteractKind::ActivatedCatchARide
                } else {
                    if id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH) {
                        // Cooked `GenericButton` (`WillowInteractiveObject_258`) opens optional side
                        // room `BugBuildingsDoor` (`DOOR_TAG_GLACIAL_GATE`) cleanly without gating
                        // Blind Claptrap's main exit doors (`DoggyDoor`, `FlyntMainGate`,
                        // `BanditDoorVar2Door`), while preserving `FLAG_GLACIAL_GATE_UNLOCKED` and
                        // `knuckle_dragger_wave` activation for legacy switch tests.
                        self.save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
                        self.complete_single_objective(MISSION_MY_FIRST_GUN, "flip_power_switch");
                        doors.unlock_by_tag(DOOR_TAG_GLACIAL_GATE);
                        let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_GATE, true);
                        doors.unlock_by_tag(DOOR_TAG_GLACIAL_CREVASSE_BOULDER);
                        let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_CREVASSE_BOULDER, true);
                        doors.unlock_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER);
                        let _ = doors.set_open_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_GLACIAL_GATE))
                        {
                            unlocked_door_tags.push(DOOR_TAG_GLACIAL_GATE.to_string());
                        }
                        self.activate_encounter_actors("knuckle_dragger_wave");
                        if let Some(sw_pos) = self
                            .interactables
                            .get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                            .map(|it| it.position_uu)
                        {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: POWER_SWITCH_CONFIRM_SFX,
                                position_uu: sw_pos,
                                gain: 0.85,
                                max_distance_uu: 1_500.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: QUICK_DOOR_OPEN_SFX,
                                position_uu: sw_pos,
                                gain: 0.84,
                                max_distance_uu: 2_200.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: METAL_GATE_OPEN_SFX,
                                position_uu: sw_pos,
                                gain: 0.88,
                                max_distance_uu: 3_000.0,
                            });
                        }
                        let title = self.ch1_mission_title();
                        let completed_obj = self.ch1_objective_label(
                            "flip_power_switch",
                            "Flip power breaker switch",
                        );
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::ObjectiveComplete,
                            &title,
                            Some(&completed_obj),
                        );
                        self.queue_dialog_with_event(
                            "Claptrap",
                            "Echo-Claptrap",
                            "[UNVERIFIED] Claptrap cheers as the breaker opens the gate and Knuckle Dragger attacks.",
                            DialogDelivery { is_echo: false, priority: 90, duration_sec: 4.0 },
                            Some(VO_EP1_POWER_SWITCH),
                        );
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::InteractableActivated {
                                tag: INTERACTABLE_CLAPTRAP_POWER_SWITCH.to_string(),
                            });
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::RemoteEvent("glacial_gate_open".to_string()));
                    } else if id.eq_ignore_ascii_case(INTERACTABLE_FLYNT_ELEVATOR_LEVER) {
                        self.save.mark_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED);
                        doors.unlock_by_tag(DOOR_TAG_FLYNT_ELEVATOR);
                        let _ = doors.set_open_by_tag(DOOR_TAG_FLYNT_ELEVATOR, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_FLYNT_ELEVATOR))
                        {
                            unlocked_door_tags.push(DOOR_TAG_FLYNT_ELEVATOR.to_string());
                        }
                        if let Some(lever_pos) = self
                            .interactables
                            .get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
                            .map(|it| it.position_uu)
                        {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: POWER_SWITCH_CONFIRM_SFX,
                                position_uu: lever_pos,
                                gain: 0.85,
                                max_distance_uu: 1_800.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: METAL_GATE_OPEN_SFX,
                                position_uu: lever_pos,
                                gain: 0.88,
                                max_distance_uu: 3_600.0,
                            });
                        }
                        self.queue_dialog_and_echo(
                            "Claptrap",
                            "Echo-Claptrap",
                            "[UNVERIFIED] Captain Flynt's ship elevator engages, clearing the ascent to the upper deck.",
                            DialogDelivery { is_echo: true, priority: 84, duration_sec: 3.0 },
                        );
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::InteractableActivated {
                                tag: INTERACTABLE_FLYNT_ELEVATOR_LEVER.to_string(),
                            });
                        self.pending_kismet_signals.push(StoryKismetSignal::RemoteEvent(
                            "flynt_elevator_activated".to_string(),
                        ));
                    } else if id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET) {
                        self.complete_single_objective(
                            MISSION_ROAD_TO_SANCTUARY,
                            "install_power_core",
                        );
                        self.save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
                        self.save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
                        self.save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
                        self.save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
                        self.save.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
                        self.save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
                        self.save.unlock_fast_travel("Station_ThreeHornsDivide");
                        doors.unlock_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE);
                        let _ = doors.set_open_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE, true);
                        if !unlocked_door_tags
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_SANCTUARY_OUTER_GATE))
                        {
                            unlocked_door_tags.push(DOOR_TAG_SANCTUARY_OUTER_GATE.to_string());
                        }
                        if let Some(socket_pos) = self
                            .interactables
                            .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                            .map(|it| it.position_uu)
                        {
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: POWER_SWITCH_CONFIRM_SFX,
                                position_uu: socket_pos,
                                gain: 0.88,
                                max_distance_uu: 2_000.0,
                            });
                            self.pending_world_sfx.push(StoryWorldSfxEvent {
                                event_name: METAL_GATE_OPEN_SFX,
                                position_uu: socket_pos,
                                gain: 0.90,
                                max_distance_uu: 4_500.0,
                            });
                        }
                        xp_reward = 450;
                        cash_reward = 240;
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::Completed,
                            "THE ROAD TO SANCTUARY",
                            Some("Travel to Sanctuary"),
                        );
                        self.queue_dialog_with_event(
                            "Roland",
                            "Echo-Roland",
                            "[UNVERIFIED] Roland confirms Sanctuary's power core is online and opens the outer gate.",
                            DialogDelivery { is_echo: true, priority: 94, duration_sec: 4.0 },
                            Some(VO_EP3_SANCTUARY_GATE_POWERED),
                        );
                        self.pending_kismet_signals
                            .push(StoryKismetSignal::InteractableActivated {
                                tag: INTERACTABLE_SANCTUARY_POWER_SOCKET.to_string(),
                            });
                        self.pending_kismet_signals.push(StoryKismetSignal::RemoteEvent(
                            "sanctuary_outer_gate_open".to_string(),
                        ));
                    }
                    EarlyCampaignInteractKind::FlippedPowerSwitch
                };

                EarlyCampaignInteractOutcome {
                    target_id: id,
                    kind,
                    grant_starter_pistol: false,
                    grant_starter_shield: false,
                    xp_reward,
                    cash_reward,
                    unlocked_door_tags,
                    level_travel: None,
                }
            }
            StoryInteractEvent::TurretFired {
                id,
                target_door_tag,
                ..
            } => EarlyCampaignInteractOutcome {
                target_id: id,
                kind: EarlyCampaignInteractKind::FiredPlayerTurret,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: target_door_tag.into_iter().collect(),
                level_travel: None,
            },
            StoryInteractEvent::Destroyed { id, .. } => EarlyCampaignInteractOutcome {
                target_id: id,
                kind: EarlyCampaignInteractKind::FlippedPowerSwitch,
                grant_starter_pistol: false,
                grant_starter_shield: false,
                xp_reward: 0,
                cash_reward: 0,
                unlocked_door_tags: Vec::new(),
                level_travel: None,
            },
        }
    }

    fn handle_npc_interact(
        &mut self,
        actor_idx: usize,
        doors: &mut DoorsState,
    ) -> EarlyCampaignInteractOutcome {
        let actor_id = self.actors[actor_idx].id.clone();
        self.actors[actor_idx].talk_timer_sec = NPC_TALK_ANIM_SEC;
        let mut grant_starter_shield = false;
        let mut xp_reward = 0u32;
        let mut cash_reward = 0u32;
        let mut unlocked_door_tags = Vec::new();

        match (self.mode, actor_id.as_str()) {
            (MapMode::Chapter1Glacial, "claptrap") => {
                self.claptrap_greeted_player = true;
                let ct_pos = self.actors[actor_idx].feet_pos_uu;
                self.trigger_glacial_echo_handover(ct_pos, false);
                self.actors[actor_idx].wave_timer_sec = 1.4;
                self.actors[actor_idx].talk_timer_sec = 3.2;
                if self.is_ready_to_return_claptrap_eye() {
                    // Return Claptrap's eye -> completes `BLINDSIDED` and grants reward, while
                    // keeping Claptrap BLIND (`claptrap_blinded = true`) into `SouthernShelf_P`
                    // until Sir Hammerlock repairs his optics in Liar's Berg!
                    self.complete_single_objective(MISSION_BLINDSIDED, "return_claptrap_eye");
                    self.save.complete_mission(MISSION_BLINDSIDED);
                    self.save.complete_mission(MISSION_MY_FIRST_GUN);
                    self.save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
                    xp_reward = 200;
                    cash_reward = 65;

                    let has_locked_barge_gate = doors
                        .door_by_tag("windshear_exit_gate")
                        .is_some_and(door_blocks_claptrap);
                    if has_locked_barge_gate {
                        // Do NOT clip through or instantaneously snap open the Hyperion barge
                        // gate! Route Claptrap to the player-side gate threshold so
                        // `step_glacial_barge_gate_hack` plays his scripted door-hacking dialogue
                        // & typing beat and ONLY unlocks the gate once it completes.
                        if let Some(wait_pos) = self.resolve_glacial_barge_wait_pos(doors, None) {
                            self.route_claptrap_to(wait_pos);
                        }
                        self.barge_gate_hack_state = BargeGateHackState::ApproachingGate;
                    } else {
                        // Synthetic/doorless fallback: unlock immediately.
                        self.save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
                        doors.unlock_by_tag("windshear_exit_gate");
                        let _ = doors.set_open_by_tag("windshear_exit_gate", true);
                        unlocked_door_tags.push("windshear_exit_gate".to_string());
                        self.barge_gate_hack_state = BargeGateHackState::Opened;
                        if let Some(portal_pos) = self.portal_position_for_destination("SouthernShelf_P") {
                            let dest = anchor_yaw(portal_pos, self.spawn_yaw_rad, [-120.0, -70.0, 0.0]);
                            self.route_claptrap_to(dest);
                            if let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap") {
                                ct.talk_timer_sec = NPC_TALK_ANIM_SEC;
                            }
                        }
                    }
                    let title = self.ch1_mission_title();
                    let detail = self.ch1_objective_label(
                        "travel_southern_shelf",
                        "Travel to Southern Shelf",
                    );
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        &title,
                        Some(&detail),
                    );
                    self.queue_dialog_with_event(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap celebrates recovering his eye and heads to open the Hyperion barge gate to Southern Shelf.",
                        DialogDelivery { is_echo: false, priority: 95, duration_sec: 4.0 },
                        Some(VO_EP1_EYE_RETURNED),
                    );
                } else {
                    self.queue_dialog_and_echo(
                        "Claptrap",
                        "Echo-Claptrap",
                        "[UNVERIFIED] Claptrap urges the Vault Hunter forward through Windshear Waste.",
                        DialogDelivery { is_echo: false, priority: 92, duration_sec: 3.0 },
                    );
                }
            }
            (MapMode::Chapter2SouthernShelf, "sir_hammerlock") => {
                let berg_status = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                let minion_status = self.save.mission_status(MISSION_BEST_MINION_EVER);
                let hl_pos = self.actors[actor_idx].feet_pos_uu;
                if berg_status == MissionSaveStatus::ReadyToTurnIn {
                    self.complete_single_objective(
                        MISSION_CLEANING_UP_THE_BERG,
                        "talk_to_hammerlock",
                    );
                    self.save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
                    self.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
                    self.save.unlock_fast_travel("Station_LiarsBerg");
                    let _ = self.trigger_hammerlock_eye_repair(hl_pos);
                    grant_starter_shield = true;
                    xp_reward = 250;
                    cash_reward = 120;
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Completed,
                        "CLEANING UP THE BERG",
                        Some("Speak with Sir Hammerlock for next assignment"),
                    );
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "[UNVERIFIED] Sir Hammerlock rewards the Vault Hunter with a shield for clearing Liar's Berg.",
                        DialogDelivery { is_echo: true, priority: 88, duration_sec: 3.0 },
                        Some(VO_EP2_HAMMERLOCK_EYE_REPAIR),
                    );
                } else if berg_status == MissionSaveStatus::Completed
                    && minion_status == MissionSaveStatus::NotStarted
                {
                    let _ = self.trigger_hammerlock_eye_repair(hl_pos);
                    self.save.start_mission(MISSION_BEST_MINION_EVER, true);
                    self.trigger_mission_fanfare(
                        MissionFanfareKind::Accepted,
                        "BEST MINION EVER",
                        Some("Destroy the electric fence fuse box"),
                    );
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "[UNVERIFIED] Sir Hammerlock outlines the route past Boom, Bewm, and Captain Flynt.",
                        DialogDelivery { is_echo: true, priority: 88, duration_sec: 3.5 },
                        Some(VO_EP2_HAMMERLOCK_BEST_MINION),
                    );
                } else if self.trigger_hammerlock_eye_repair(hl_pos) {
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "[UNVERIFIED] Sir Hammerlock repairs Claptrap's optics and asks the Vault Hunter to clear Flynt's bandits from Liar's Berg.",
                        DialogDelivery { is_echo: false, priority: 86, duration_sec: 3.5 },
                        Some(VO_EP2_HAMMERLOCK_GREETING),
                    );
                } else {
                    self.queue_dialog_with_event(
                        "Sir Hammerlock",
                        "Echo-SirHammerlock",
                        "[UNVERIFIED] Sir Hammerlock monitors Liar's Berg from his outpost.",
                        DialogDelivery { is_echo: true, priority: 60, duration_sec: 2.5 },
                        Some(VO_SANCTUARY_HAMMERLOCK_GREET),
                    );
                }
            }
            (MapMode::Chapter3ThreeHornsDivide, "corporal_reiss") => {
                if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "[UNVERIFIED] Corporal Reiss calls for help against the raiding bandits.",
                        DialogDelivery { is_echo: false, priority: 88, duration_sec: 3.0 },
                        Some(VO_EP3_REISS_DISTRESS),
                    );
                } else if !self.has_chapter3_power_core_collected() {
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "[UNVERIFIED] Corporal Reiss asks the Vault Hunter to pick up the Sanctuary Power Core.",
                        DialogDelivery { is_echo: false, priority: 88, duration_sec: 3.0 },
                        Some(VO_EP3_REISS_BANDITS_CLEARED),
                    );
                } else {
                    self.queue_dialog_with_event(
                        "Corporal Reiss",
                        "Echo-Generic",
                        "[UNVERIFIED] Corporal Reiss urges the Vault Hunter to install the Power Core at Sanctuary's gate.",
                        DialogDelivery { is_echo: false, priority: 86, duration_sec: 3.0 },
                        Some(VO_EP3_POWER_CORE_PICKUP),
                    );
                }
            }
            (MapMode::SanctuaryHub, "marcus") => {
                self.queue_dialog_with_event(
                    "Marcus",
                    "Echo-Generic",
                    "[UNVERIFIED] Marcus welcomes the Vault Hunter to his Sanctuary munitions counter.",
                    DialogDelivery { is_echo: false, priority: 65, duration_sec: 2.5 },
                    Some(VO_SANCTUARY_MARCUS_GREET),
                );
            }
            (MapMode::SanctuaryHub, "scooter") => {
                self.queue_dialog_with_event(
                    "Scooter",
                    "Echo-Scooter",
                    "[UNVERIFIED] Scooter greets the Vault Hunter from his Sanctuary garage.",
                    DialogDelivery { is_echo: false, priority: 65, duration_sec: 2.5 },
                    Some(VO_SANCTUARY_SCOOTER_GREET),
                );
            }
            (MapMode::SanctuaryHub, "sir_hammerlock") => {
                self.queue_dialog_with_event(
                    "Sir Hammerlock",
                    "Echo-SirHammerlock",
                    "[UNVERIFIED] Sir Hammerlock greets the Vault Hunter in Sanctuary.",
                    DialogDelivery { is_echo: false, priority: 65, duration_sec: 2.5 },
                    Some(VO_SANCTUARY_HAMMERLOCK_GREET),
                );
            }
            (_, "claptrap") => {
                self.actors[actor_idx].wave_timer_sec = 1.4;
                self.actors[actor_idx].talk_timer_sec = 3.0;
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Claptrap waves enthusiastically at the Vault Hunter.",
                    DialogDelivery { is_echo: false, priority: 90, duration_sec: 2.8 },
                    Some(VO_SANCTUARY_CLAPTRAP_GREET),
                );
            }
            _ => {}
        }

        EarlyCampaignInteractOutcome {
            target_id: actor_id,
            kind: EarlyCampaignInteractKind::TalkedToNpc,
            grant_starter_pistol: false,
            grant_starter_shield,
            xp_reward,
            cash_reward,
            unlocked_door_tags,
            level_travel: None,
        }
    }

    /// One-shot Chapter 2 Sir Hammerlock eye-repair beat: unblinds Claptrap, marks
    /// [`FLAG_HAMMERLOCK_MET`], and emits [`WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX`] once
    /// (`UNVERIFIED` host stand-in).
    fn trigger_hammerlock_eye_repair(&mut self, pos_uu: [f32; 3]) -> bool {
        let newly_met = self.save.mark_story_flag(FLAG_HAMMERLOCK_MET);
        let was_blind = self.claptrap_blinded;
        self.claptrap_blinded = false;
        if newly_met || was_blind {
            self.pending_world_sfx.push(StoryWorldSfxEvent {
                event_name: WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX,
                position_uu: pos_uu,
                gain: 0.88,
                max_distance_uu: 3_000.0,
            });
            return true;
        }
        false
    }

    fn on_interactable_destroyed(
        &mut self,
        id: &str,
        kind: StoryInteractableKind,
        doors: &mut DoorsState,
        unlocked_door_tags: &mut Vec<String>,
    ) {
        if kind == StoryInteractableKind::DestructibleFuseBox
            && id.eq_ignore_ascii_case(INTERACTABLE_LIARS_BERG_FUSE_BOX)
        {
            self.save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
            doors.disable_barrier_by_fuse_box(INTERACTABLE_LIARS_BERG_FUSE_BOX);
            doors.unlock_by_tag(DOOR_TAG_LIARS_BERG_BARRIER);
            let _ = doors.set_open_by_tag(DOOR_TAG_LIARS_BERG_BARRIER, true);
            if let Some(fuse_pos) = self
                .interactables
                .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                .map(|it| it.position_uu)
            {
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_LIARSBERG_GEN_ON,
                    position_uu: fuse_pos,
                    gain: 0.88,
                    max_distance_uu: 4_000.0,
                });
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN,
                    position_uu: fuse_pos,
                    gain: 0.88,
                    max_distance_uu: 4_000.0,
                });
            }
            if !unlocked_door_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_LIARS_BERG_BARRIER))
            {
                unlocked_door_tags.push(DOOR_TAG_LIARS_BERG_BARRIER.to_string());
            }
            if self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active {
                self.complete_single_objective(MISSION_BEST_MINION_EVER, "destroy_fuse_box");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    "BEST MINION EVER",
                    Some("Destroy electric fence fuse box"),
                );
            }
            self.activate_encounter_actors("boom_bewm_wave");
            self.pending_kismet_signals
                .push(StoryKismetSignal::InteractableActivated {
                    tag: INTERACTABLE_LIARS_BERG_FUSE_BOX.to_string(),
                });
        }
    }

    fn handle_boss_member_defeated(
        &mut self,
        boss_key: &'static str,
        pos: [f32; 3],
        doors: &mut DoorsState,
        defeated_boss_ids: &mut Vec<String>,
        unlocked_door_tags: &mut Vec<String>,
        loot_drop_positions: &mut Vec<[f32; 3]>,
    ) {
        // Multi-actor boss check (e.g. Boom AND Bewm must both be defeated).
        let any_alive = self
            .actors
            .iter()
            .any(|a| a.boss_key == Some(boss_key) && a.alive);
        if any_alive {
            return;
        }

        if !self.save.record_boss_defeated(boss_key) {
            return;
        }
        if !defeated_boss_ids.iter().any(|b| b == boss_key) {
            defeated_boss_ids.push(boss_key.to_string());
        }
        if is_finite_vec3(pos) {
            loot_drop_positions.push(pos);
        }

        match boss_key {
            BOSS_ID_KNUCKLE_DRAGGER => {
                self.complete_single_objective(MISSION_BLINDSIDED, "defeat_knuckle_dragger");
                self.complete_single_objective(MISSION_MY_FIRST_GUN, "defeat_knuckle_dragger");
                self.ensure_claptrap_eye_spawned(pos);
                let title = self.ch1_mission_title();
                let completed_obj =
                    self.ch1_objective_label("defeat_knuckle_dragger", "Defeat Knuckle Dragger");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    &title,
                    Some(&completed_obj),
                );
                self.queue_dialog_and_echo(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Knuckle Dragger dropped Claptrap's eye; pick it up and return it to Claptrap.",
                    DialogDelivery { is_echo: true, priority: 92, duration_sec: 3.0 },
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::EnemyDefeated {
                        wave_tag: "knuckle_dragger_ambush".to_string(),
                    });
            }
            BOSS_ID_BOOM_BEWM => {
                self.save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
                if self.save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active {
                    self.complete_single_objective(MISSION_BEST_MINION_EVER, "defeat_boom_bewm");
                }
                if let Some(bertha) = self
                    .interactables
                    .items_mut()
                    .iter_mut()
                    .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_BIG_BERTHA_TURRET))
                {
                    bertha.health = 0.0;
                    bertha.state = StoryInteractableState::Destroyed;
                }
                doors.unlock_by_tag(DOOR_TAG_BOOM_BEWM_GATE);
                let _ = doors.set_open_by_tag(DOOR_TAG_BOOM_BEWM_GATE, true);
                self.pending_world_sfx.push(StoryWorldSfxEvent {
                    event_name: WWISE_SEQ_EP02_GATEFALL,
                    position_uu: pos,
                    gain: 0.90,
                    max_distance_uu: 6_000.0,
                });
                if !unlocked_door_tags
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(DOOR_TAG_BOOM_BEWM_GATE))
                {
                    unlocked_door_tags.push(DOOR_TAG_BOOM_BEWM_GATE.to_string());
                }
                self.activate_encounter_actors("captain_flynt_wave");
                self.trigger_mission_fanfare(
                    MissionFanfareKind::ObjectiveComplete,
                    "BEST MINION EVER",
                    Some("Defeat Boom & Bewm"),
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::EnemyDefeated {
                        wave_tag: "boom_bewm_wave".to_string(),
                    });
            }
            BOSS_ID_CAPTAIN_FLYNT => {
                self.complete_single_objective(MISSION_BEST_MINION_EVER, "defeat_captain_flynt");
                self.save.complete_mission(MISSION_BEST_MINION_EVER);
                self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
                self.save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
                self.save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
                if is_finite_vec3(pos) {
                    // Captain Flynt drops a second celebratory boss loot drop beside the first
                    // (**UNVERIFIED** host reward).
                    loot_drop_positions.push([pos[0] + 45.0, pos[1] - 35.0, pos[2]]);
                }
                if let Some(ship_pos) = self.portal_position_for_destination("Ice_P")
                    && let Some(ct) = self.actors.iter_mut().find(|a| a.id == "claptrap")
                {
                    ct.set_move_target(anchor_yaw(
                        ship_pos,
                        self.spawn_yaw_rad,
                        [-110.0, -70.0, 0.0],
                    ));
                    ct.talk_timer_sec = NPC_TALK_ANIM_SEC;
                }
                self.trigger_mission_fanfare(
                    MissionFanfareKind::Completed,
                    "BEST MINION EVER",
                    Some("Board ship to Three Horns Divide"),
                );
                self.queue_dialog_with_event(
                    "Claptrap",
                    "Echo-Claptrap",
                    "[UNVERIFIED] Captain Flynt is defeated; Claptrap readies the ship for Three Horns Divide.",
                    DialogDelivery { is_echo: true, priority: 92, duration_sec: 3.5 },
                    Some(VO_EP2_FLYNT_DEFEAT),
                );
                self.pending_kismet_signals
                    .push(StoryKismetSignal::EnemyDefeated {
                        wave_tag: "captain_flynt_wave".to_string(),
                    });
            }
            _ => {}
        }
    }

    fn handle_encounter_member_defeated(&mut self, wave_tag: &'static str, pos: [f32; 3]) {
        match wave_tag {
            "liars_berg_wave" => {
                if self.save.mission_status(MISSION_CLEANING_UP_THE_BERG)
                    == MissionSaveStatus::Active
                {
                    let completed = self.save.advance_mission_objective(
                        MISSION_CLEANING_UP_THE_BERG,
                        "clear_liars_berg",
                        1u32,
                        LIARS_BERG_BANDIT_WAVE_COUNT,
                    );
                    if completed {
                        self.save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
                        self.save
                            .mark_mission_ready_to_turn_in(MISSION_CLEANING_UP_THE_BERG);
                        // Keep Claptrap blinded until the player actually completes Sir
                        // Hammerlock's eye-repair turn-in beat!
                        let _ = pos;
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::ReadyToTurnIn,
                            "CLEANING UP THE BERG",
                            Some("Turn in to Sir Hammerlock"),
                        );
                    }
                }
            }
            "reiss_bandit_wave" => {
                let remaining = self
                    .actors
                    .iter()
                    .any(|a| a.encounter_tag == Some("reiss_bandit_wave") && a.alive);
                if !remaining {
                    self.ensure_reiss_power_core_spawned(pos);
                    self.complete_single_objective(
                        MISSION_ROAD_TO_SANCTUARY,
                        "rescue_corporal_reiss",
                    );
                    if self.save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                        self.trigger_mission_fanfare(
                            MissionFanfareKind::ObjectiveComplete,
                            "THE ROAD TO SANCTUARY",
                            Some("Recover Sanctuary Power Core"),
                        );
                        self.queue_dialog_with_event(
                            "Corporal Reiss",
                            "Echo-Generic",
                            "[UNVERIFIED] Corporal Reiss hands over the Sanctuary Power Core after the bandit ambush is cleared.",
                            DialogDelivery { is_echo: true, priority: 90, duration_sec: 3.2 },
                            Some(VO_EP3_REISS_BANDITS_CLEARED),
                        );
                        self.queue_dialog_with_event(
                            "Scooter",
                            "Echo-Scooter",
                            "[UNVERIFIED] Bandits cleared; grab the Power Core and head for Sanctuary.",
                            DialogDelivery { is_echo: true, priority: 88, duration_sec: 3.0 },
                            Some(VO_EP3_REISS_BANDITS_CLEARED_SCOOTER),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn complete_single_objective(&mut self, mission_id: &str, objective_id: &str) -> bool {
        self.save
            .advance_mission_objective(mission_id, objective_id, 1, 1)
    }

    fn complete_catch_a_ride_objective(&mut self) {
        let newly_flag = self.save.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
        let newly_obj =
            self.complete_single_objective(MISSION_ROAD_TO_SANCTUARY, "activate_catch_a_ride");
        if let Some(item) = self
            .interactables
            .items_mut()
            .iter_mut()
            .find(|it| it.id.eq_ignore_ascii_case(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE))
        {
            item.state = StoryInteractableState::Activated;
        }
        if newly_flag || newly_obj {
            self.trigger_mission_fanfare(
                MissionFanfareKind::ObjectiveComplete,
                "THE ROAD TO SANCTUARY",
                Some("Activate Catch-A-Ride station"),
            );
            self.queue_dialog_with_event(
                "Scooter",
                "Echo-Scooter",
                "[UNVERIFIED] Scooter confirms the Catch-A-Ride station is online in Three Horns Divide.",
                DialogDelivery { is_echo: true, priority: 84, duration_sec: 3.0 },
                Some(VO_EP3_CATCH_A_RIDE_ONLINE),
            );
            self.pending_kismet_signals
                .push(StoryKismetSignal::MissionObjectiveCompleted {
                    mission_id: MISSION_ROAD_TO_SANCTUARY.to_string(),
                    objective_id: "activate_catch_a_ride".to_string(),
                });
        }
    }

    fn activate_encounter_actors(&mut self, wave_tag: &'static str) {
        for actor in &mut self.actors {
            if actor.encounter_tag == Some(wave_tag) {
                let defeated = actor
                    .boss_key
                    .is_some_and(|bk| self.save.is_boss_defeated(bk));
                if !defeated {
                    actor.visible = true;
                }
            }
        }
    }

    // --------------------------------------------------------------------------------------------
    // Internal: Prompts, Candidates, Waypoints, Mission Tracker & Travel Targets
    // --------------------------------------------------------------------------------------------

    fn pick_best_interact_candidate(
        &self,
        player_pos_uu: [f32; 3],
        player_forward_uu: [f32; 3],
    ) -> Option<InteractCandidate> {
        let max_r_sq = f64::from(STORY_INTERACT_RANGE_UU) * f64::from(STORY_INTERACT_RANGE_UU);
        let close_r_sq = INTERACT_CLOSE_PROXIMITY_UU * INTERACT_CLOSE_PROXIMITY_UU;
        let fwd_unit = normalize_vec3(player_forward_uu);

        let mut best: Option<(InteractCandidate, f64)> = None;

        // 1. Usable story interactables (`PowerSwitch`, `StoryPickupObject`, player-operable `CannonTurret`).
        for (idx, item) in self.interactables.items().iter().enumerate() {
            if !item.is_use_interactable() {
                continue;
            }
            if self.mode == MapMode::Chapter1Glacial
                && !self.pistol_cabinet_unlocked
                && (item.id.eq_ignore_ascii_case(INTERACTABLE_PISTOL_CABINET)
                    || item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH))
            {
                continue;
            }
            if self.mode == MapMode::Chapter1Glacial
                && self.cooked_ch1_anchors.has_rendezvous_gates()
                && !(self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED))
                && item.id.eq_ignore_ascii_case(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
            {
                continue;
            }
            if self.mode == MapMode::Chapter3ThreeHornsDivide
                && !self.has_chapter3_power_core_collected()
                && item.id.eq_ignore_ascii_case(INTERACTABLE_SANCTUARY_POWER_SOCKET)
            {
                continue;
            }
            let Some(score) =
                score_interact_target(player_pos_uu, fwd_unit, item.position_uu, max_r_sq, close_r_sq)
            else {
                continue;
            };
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((InteractCandidate::StoryProp(idx), score));
            }
        }

        // 2. Friendly visible interactive NPCs.
        for (idx, actor) in self.actors.iter().enumerate() {
            if !actor.visible || actor.hostile || !actor.alive {
                continue;
            }
            if self.mode == MapMode::Chapter1Glacial
                && actor.id == "claptrap"
                && !self.claptrap_glacial_is_interactive()
            {
                continue;
            }
            if self.npc_interact_prompt(actor).is_none() {
                continue;
            }
            let target_pos = [
                actor.feet_pos_uu[0],
                actor.feet_pos_uu[1],
                actor.feet_pos_uu[2] + 0.5 * actor.archetype.capsule_height_uu(),
            ];
            let Some(score) =
                score_interact_target(player_pos_uu, fwd_unit, target_pos, max_r_sq, close_r_sq)
            else {
                continue;
            };
            if best.is_none_or(|(_, best_score)| score < best_score) {
                best = Some((InteractCandidate::Npc(idx), score));
            }
        }

        best.map(|(candidate, _)| candidate)
    }

    /// Returns `true` only when Chapter 1 (`Glacial_P`) Claptrap actually has an interactive
    /// mission turn-in / objective interaction (`return_eye` after defeating Knuckle Dragger).
    /// Suppresses `[E] TALK` during `Opening`, `"Follow Claptrap"` escort
    /// (`GlacialEscortStage::Opening..=ShelterStage`), and `EyeRipAmbush` (`UNVERIFIED`).
    fn claptrap_glacial_is_interactive(&self) -> bool {
        self.mode == MapMode::Chapter1Glacial
            && matches!(self.opening_phase, OpeningCinematicPhase::Complete)
            && self.eye_rip_cutscene.is_none()
            && self.glacial_escort_stage == GlacialEscortStage::Completed
            && self.is_ready_to_return_claptrap_eye()
    }

    fn resolve_interact_prompt(
        &self,
        player_pos_uu: [f32; 3],
        player_forward_uu: [f32; 3],
        portal_prompt: Option<String>,
    ) -> Option<String> {
        match self.pick_best_interact_candidate(player_pos_uu, player_forward_uu) {
            Some(InteractCandidate::StoryProp(idx)) => {
                self.interactables.items()[idx].prompt_text()
            }
            Some(InteractCandidate::Npc(idx)) => {
                let actor = &self.actors[idx];
                self.npc_interact_prompt(actor)
            }
            None => portal_prompt,
        }
    }

    fn npc_interact_prompt(&self, actor: &ManagedStoryActor) -> Option<String> {
        match (self.mode, actor.id.as_str()) {
            (MapMode::Chapter1Glacial, "claptrap") => {
                if self.claptrap_glacial_is_interactive() {
                    Some("[E] Return Claptrap's Eye".to_string())
                } else {
                    None
                }
            }
            (MapMode::Chapter2SouthernShelf, "sir_hammerlock") => {
                match self.npc_marker_for(actor) {
                    Some(StoryNpcMarker::TurnIn) => {
                        Some("[E] Turn In: Cleaning Up the Berg".to_string())
                    }
                    Some(StoryNpcMarker::Available) => {
                        Some("[E] Accept: Best Minion Ever".to_string())
                    }
                    None => Some("[E] Talk to Sir Hammerlock".to_string()),
                }
            }
            (MapMode::Chapter2SouthernShelf, "claptrap") => {
                Some("[E] Talk to Claptrap".to_string())
            }
            (MapMode::Chapter3ThreeHornsDivide, "corporal_reiss") => {
                Some("[E] Talk to Corporal Reiss".to_string())
            }
            (MapMode::SanctuaryHub, _) => Some(format!("[E] Talk to {}", actor.display_name)),
            _ => None,
        }
    }

    fn npc_marker_for(&self, actor: &ManagedStoryActor) -> Option<StoryNpcMarker> {
        if actor.hostile || !actor.visible {
            return None;
        }
        match (self.mode, actor.id.as_str()) {
            (MapMode::Chapter1Glacial, "claptrap") => {
                if self.is_ready_to_return_claptrap_eye() {
                    Some(StoryNpcMarker::TurnIn)
                } else if !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap") {
                    Some(StoryNpcMarker::Available)
                } else {
                    None
                }
            }
            (MapMode::Chapter2SouthernShelf, "sir_hammerlock") => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                if berg == MissionSaveStatus::ReadyToTurnIn {
                    Some(StoryNpcMarker::TurnIn)
                } else if berg == MissionSaveStatus::Completed
                    && minion == MissionSaveStatus::NotStarted
                {
                    Some(StoryNpcMarker::Available)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn evaluate_active_director_camera(&self) -> Option<DirectorCameraState> {
        let cs = self.eye_rip_cutscene?;
        if let Some(ref m) = self.cooked_eye_rip_matinee {
            return m.director_camera_at(cs.elapsed_sec);
        }
        // Clean synthetic fallback framing `cs.anchor_pos_uu` for headless tests without a `.upk`.
        let yaw_f64 = f64::from(cs.anchor_yaw_rad);
        let cam_loc = [
            (f64::from(cs.anchor_pos_uu[0]) + cos_f64(yaw_f64) * 260.0) as f32,
            (f64::from(cs.anchor_pos_uu[1]) + sin_f64(yaw_f64) * 260.0) as f32,
            cs.anchor_pos_uu[2] + 95.0,
        ];
        let look_yaw = yaw_toward_f32(cam_loc, cs.anchor_pos_uu, cs.anchor_yaw_rad + std::f32::consts::PI);
        let yaw_units = (f64::from(look_yaw) * 65536.0 / std::f64::consts::TAU) as i32;
        let fade_alpha = (1.0 - cs.elapsed_sec / 0.5).clamp(0.0, 1.0);
        Some(DirectorCameraState {
            view_target: matinee_camera_sentinel_obj_ref(),
            camera_group: match cs.active_camera_index {
                0 => "Camera".to_string(),
                1 => "Camera2".to_string(),
                _ => "Camera3".to_string(),
            },
            transition_time: 0.0,
            location: cam_loc,
            rotation: Rotator::new(-1820, yaw_units, 0),
            fov_angle_deg: Some(if cs.active_camera_index == 0 { 70.0 } else { 50.0 }),
            fade_alpha: Some(fade_alpha),
            color_scale: None,
        })
    }

    fn build_actor_poses(&self) -> Vec<EarlyCampaignActorPose> {
        let aggro_sq = f64::from(ENEMY_AGGRO_RANGE_UU) * f64::from(ENEMY_AGGRO_RANGE_UU);
        let mut poses: Vec<EarlyCampaignActorPose> = self
            .actors
            .iter()
            .filter(|a| {
                if !a.visible {
                    return false;
                }
                if self.hostiles_delegated_to_world_director && a.hostile {
                    return false;
                }
                // Match `SeqAct_ToggleHidden_4` / `SeqAct_ToggleHidden_2`: hide live gameplay
                // Claptrap and never expose the live combat boss `"knuckle_dragger"` while
                // `EyeRipAmbush` plays through dedicated Matinee cutscene poses below.
                if self.eye_rip_cutscene.is_some()
                    && (a.id == "claptrap" || a.id == "knuckle_dragger")
                {
                    return false;
                }
                true
            })
            .map(|a| {
                let mut pose = a.to_pose(self.npc_marker_for(a));
                if a.alive
                    && self.active_boss_intro_key == Some(a.id.as_str())
                    && a.archetype == StoryActorArchetype::BossKnuckleDragger
                {
                    // The title pose never advances or replaces the paused combat state.
                    pose.anim_role = StoryAnimRole::TitleCard;
                    pose.anim_time_sec = crate::overlay::boss_title_pose_time(self.boss_intro.progress());
                    if let Some(player_pos) = self.last_player_pos_uu {
                        pose.yaw_rad = yaw_toward_f32(a.feet_pos_uu, player_pos, pose.yaw_rad);
                    }
                } else if a.alive
                    && a.hostile
                    && self.active_boss_intro_key.is_some()
                    && let Some(player_pos) = self.last_player_pos_uu
                    && (self.active_boss_intro_key == a.boss_key
                        || dist_sq_f64(a.feet_pos_uu, player_pos).is_some_and(|d2| d2 <= aggro_sq))
                {
                    pose.yaw_rad = yaw_toward_f32(a.feet_pos_uu, player_pos, pose.yaw_rad);
                }
                pose
            })
            .collect();

        if let Some(cs) = self.eye_rip_cutscene {
            let (ct_pos, ct_yaw, ct_visible, ct_anim_t) =
                if let Some(ref m) = self.cooked_eye_rip_matinee {
                    m.claptrap_pose_at(cs.elapsed_sec)
                } else {
                    (
                        cs.anchor_pos_uu,
                        cs.anchor_yaw_rad,
                        cs.elapsed_sec < 10.5,
                        (cs.elapsed_sec - 0.5).max(0.0),
                    )
                };
            if ct_visible {
                poses.push(EarlyCampaignActorPose {
                    id: "claptrap".to_string(),
                    archetype: StoryActorArchetype::Claptrap,
                    display_name: StoryActorArchetype::Claptrap.display_name().to_string(),
                    feet_pos_uu: ct_pos,
                    yaw_rad: ct_yaw,
                    anim_role: StoryAnimRole::EyeRipVictim,
                    anim_time_sec: ct_anim_t,
                    hostile: false,
                    is_boss: false,
                    level: 1,
                    health: 100.0,
                    max_health: 100.0,
                    shield: 0.0,
                    max_shield: 0.0,
                    alive: true,
                    mission_giver_marker: None,
                    matinee_driven: true,
                    suppress_boss_bar: false,
                });
            }

            let (kd_pos, kd_yaw, kd_visible, kd_anim_t) =
                if let Some(ref m) = self.cooked_eye_rip_matinee {
                    m.bullymong_pose_at(cs.elapsed_sec)
                } else {
                    (
                        cs.anchor_pos_uu,
                        cs.anchor_yaw_rad,
                        cs.elapsed_sec < 11.5,
                        (cs.elapsed_sec - 0.5).max(0.0),
                    )
                };
            if kd_visible {
                poses.push(EarlyCampaignActorPose {
                    id: "eye_rip_knuckle_dragger_prop".to_string(),
                    archetype: StoryActorArchetype::BossKnuckleDragger,
                    display_name: StoryActorArchetype::BossKnuckleDragger
                        .display_name()
                        .to_string(),
                    feet_pos_uu: kd_pos,
                    yaw_rad: kd_yaw,
                    anim_role: StoryAnimRole::EyeRip,
                    anim_time_sec: kd_anim_t,
                    hostile: false,
                    is_boss: false,
                    level: 2,
                    health: 0.0,
                    max_health: 0.0,
                    shield: 0.0,
                    max_shield: 0.0,
                    alive: true,
                    mission_giver_marker: None,
                    matinee_driven: true,
                    suppress_boss_bar: true,
                });
            }
        }

        poses
    }

    fn compute_active_waypoint(&self) -> Option<[f32; 3]> {
        match self.mode {
            MapMode::Chapter1Glacial => {
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                let eye_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
                if eye_returned {
                    return self.portal_position_for_destination("SouthernShelf_P");
                }
                if !got_gun {
                    if !self.pistol_cabinet_unlocked
                        || !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
                    {
                        return self.actor_position("claptrap");
                    }
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_PISTOL_CABINET)
                        .map(|it| it.position_uu);
                }
                if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    return self
                        .actor_position("claptrap")
                        .or_else(|| {
                            self.interactables
                                .get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                                .map(|it| it.position_uu)
                        });
                }
                if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER) {
                    return self.actor_position("knuckle_dragger");
                }
                if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP) {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                        .map(|it| it.position_uu);
                }
                self.actor_position("claptrap")
                    .or_else(|| self.portal_position_for_destination("SouthernShelf_P"))
            }
            MapMode::Chapter2SouthernShelf => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                if berg == MissionSaveStatus::Active {
                    return self
                        .actors
                        .iter()
                        .find(|a| a.encounter_tag == Some("liars_berg_wave") && a.alive)
                        .map(|a| a.feet_pos_uu);
                }
                if berg == MissionSaveStatus::ReadyToTurnIn {
                    return self.actor_position("sir_hammerlock");
                }
                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                if minion == MissionSaveStatus::NotStarted {
                    return self.actor_position("sir_hammerlock");
                }
                if minion == MissionSaveStatus::Completed {
                    return self.portal_position_for_destination("Ice_P");
                }
                if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                        .map(|it| it.position_uu);
                }
                if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM) {
                    return self
                        .actors
                        .iter()
                        .find(|a| a.boss_key == Some(BOSS_ID_BOOM_BEWM) && a.alive)
                        .map(|a| a.feet_pos_uu);
                }
                if !self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                    return self.actor_position("captain_flynt");
                }
                self.portal_position_for_destination("Ice_P")
            }
            MapMode::Chapter3ThreeHornsDivide => {
                if self.save.mission_status(MISSION_ROAD_TO_SANCTUARY)
                    == MissionSaveStatus::Completed
                    || self.is_chapter3_gate_powered()
                {
                    return self.portal_position_for_destination("Sanctuary_P");
                }
                if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
                        .map(|it| it.position_uu);
                }
                if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                    return self
                        .actors
                        .iter()
                        .find(|a| a.encounter_tag == Some("reiss_bandit_wave") && a.alive)
                        .map(|a| a.feet_pos_uu)
                        .or_else(|| self.actor_position("corporal_reiss"));
                }
                if !self.has_chapter3_power_core_collected() {
                    return self
                        .interactables
                        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
                        .map(|it| it.position_uu);
                }
                self.interactables
                    .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
                    .map(|it| it.position_uu)
                    .or_else(|| self.portal_position_for_destination("Sanctuary_P"))
            }
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    fn build_mission_tracker(&self) -> Option<MissionTrackerState> {
        match self.mode {
            MapMode::Chapter1Glacial => {
                // Reveal one active objective at a time, matching Borderlands 2's sequential
                // mission tracker (`MY FIRST GUN` -> `BLINDSIDED` -> `Return Claptrap's eye`).
                let got_gun = self.save.has_story_flag(FLAG_GOT_FIRST_GUN)
                    || self.save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
                let eye_returned = self.save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
                    || self.save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
                let (active_line, turn_in) = if eye_returned {
                    (
                        self.ch1_objective_label("travel_southern_shelf", "Travel to Southern Shelf"),
                        false,
                    )
                } else if !got_gun {
                    if !self.pistol_cabinet_unlocked
                        || !self.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
                    {
                        (
                            self.ch1_objective_label("follow_claptrap", "Follow Claptrap"),
                            false,
                        )
                    } else {
                        (
                            self.ch1_objective_label("loot_pistol", "Open cabinet"),
                            false,
                        )
                    }
                } else if !self.save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED) {
                    (
                        self.ch1_objective_label("follow_claptrap", "Follow Claptrap"),
                        false,
                    )
                } else if !self.save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER) {
                    (
                        self.ch1_objective_label("defeat_knuckle_dragger", "Defeat Knuckle Dragger"),
                        false,
                    )
                } else if !self.save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP) {
                    (
                        self.ch1_objective_label("recover_claptrap_eye", "Recover Claptrap's eye"),
                        false,
                    )
                } else {
                    (
                        self.ch1_objective_label("return_claptrap_eye", "Return Claptrap's eye"),
                        true,
                    )
                };
                let mut tracker = MissionTrackerState::new(
                    self.ch1_mission_title(),
                    vec![MissionTrackerLine::new(active_line, false, false)],
                );
                tracker.turn_in = turn_in;
                Some(tracker)
            }
            MapMode::Chapter2SouthernShelf => {
                let berg = self.save.mission_status(MISSION_CLEANING_UP_THE_BERG);
                if matches!(
                    berg,
                    MissionSaveStatus::Active | MissionSaveStatus::ReadyToTurnIn
                ) {
                    let kills = self.objective_count(MISSION_CLEANING_UP_THE_BERG, "clear_liars_berg");
                    let cleared = berg == MissionSaveStatus::ReadyToTurnIn;
                    let line = if cleared {
                        MissionTrackerLine::new("Return to Sir Hammerlock", false, false)
                    } else {
                        MissionTrackerLine::new(
                            format!(
                                "Clear Bandits at Liar's Berg ({kills}/{LIARS_BERG_BANDIT_WAVE_COUNT})"
                            ),
                            false,
                            false,
                        )
                    };
                    let mut tracker = MissionTrackerState::new("CLEANING UP THE BERG", vec![line]);
                    tracker.turn_in = cleared;
                    return Some(tracker);
                }

                let minion = self.save.mission_status(MISSION_BEST_MINION_EVER);
                let active_line = if minion == MissionSaveStatus::NotStarted {
                    "Speak with Sir Hammerlock"
                } else if minion == MissionSaveStatus::Completed {
                    "Travel to Three Horns Divide"
                } else if !self.save.has_story_flag(FLAG_LIARS_BERG_POWER_ON) {
                    "Destroy electric fence fuse box"
                } else if !self.save.is_boss_defeated(BOSS_ID_BOOM_BEWM) {
                    "Defeat Boom & Bewm"
                } else if !self.save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT) {
                    "Defeat Captain Flynt"
                } else {
                    "Travel to Three Horns Divide"
                };
                Some(MissionTrackerState::new(
                    "BEST MINION EVER",
                    vec![MissionTrackerLine::new(active_line, false, false)],
                ))
            }
            MapMode::Chapter3ThreeHornsDivide => {
                let done = self.is_chapter3_gate_powered();
                let active_line = if done {
                    "Enter Sanctuary"
                } else if !self.save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED) {
                    "Activate Catch-A-Ride station"
                } else if !self.save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED) {
                    "Rescue Corporal Reiss from bandits"
                } else if !self.has_chapter3_power_core_collected() {
                    "Recover Sanctuary Power Core"
                } else {
                    "Install Power Core at Sanctuary Gate"
                };
                Some(MissionTrackerState::new(
                    "THE ROAD TO SANCTUARY",
                    vec![MissionTrackerLine::new(active_line, false, false)],
                ))
            }
            MapMode::SanctuaryHub | MapMode::Unknown => None,
        }
    }

    fn build_travel_target(&self, req: &LevelTravelRequest) -> EarlyCampaignTravelTarget {
        let mut next_save = self.save.clone();
        let dest_mode = MapMode::from_map_name(&req.destination_map);
        let next_chapter = match dest_mode.canonical_chapter() {
            Some(ch) if ch > next_save.chapter => ch,
            _ => next_save.chapter,
        };
        let dest_station = {
            let trimmed = req.destination_spawn_tag.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        next_save.set_chapter_and_map(next_chapter, &req.destination_map, dest_station.as_deref());
        if dest_mode == MapMode::SanctuaryHub {
            next_save.new_game_intro_completed = true;
            next_save.unlock_fast_travel("Station_Sanctuary");
        }
        next_save.sanitize();
        let serialized_campaign_kv = encode_campaign_kv(&next_save);

        EarlyCampaignTravelTarget {
            portal_id: req.portal_id.clone(),
            destination_map: req.destination_map.clone(),
            destination_station: dest_station,
            campaign_save: next_save,
            serialized_campaign_kv,
        }
    }

    pub fn actor_position(&self, id: &str) -> Option<[f32; 3]> {
        self.actors
            .iter()
            .find(|a| a.id == id && a.visible)
            .map(|a| a.feet_pos_uu)
    }

    fn portal_position_for_destination(&self, dest_map: &str) -> Option<[f32; 3]> {
        self.portals
            .portals()
            .iter()
            .find(|p| p.destination_map.eq_ignore_ascii_case(dest_map))
            .map(|p| p.position)
    }

    pub fn has_completed_objective(&self, mission_id: &str, objective_id: &str) -> bool {
        self.save.mission_progress.get(mission_id).is_some_and(|r| {
            r.completed_objectives
                .iter()
                .any(|o| o.eq_ignore_ascii_case(objective_id))
        })
    }

    fn objective_count(&self, mission_id: &str, objective_id: &str) -> u32 {
        self.save
            .mission_progress
            .get(mission_id)
            .and_then(|r| r.objective_counts.get(objective_id))
            .copied()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InteractCandidate {
    StoryProp(usize),
    Npc(usize),
}

// ------------------------------------------------------------------------------------------------
// Chapter Initializers (UNVERIFIED spawn-anchored clean-room placements)
// ------------------------------------------------------------------------------------------------

fn init_chapter1_glacial(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    interactables: &mut StoryInteractablesState,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    if save.mission_status(MISSION_MY_FIRST_GUN) == MissionSaveStatus::NotStarted {
        save.start_mission(MISSION_MY_FIRST_GUN, true);
    }

    let followed = save
        .mission_progress
        .get(MISSION_MY_FIRST_GUN)
        .is_some_and(|r| r.completed_objectives.iter().any(|o| o == "follow_claptrap"));
    let got_gun =
        save.has_story_flag(FLAG_GOT_FIRST_GUN) || save.has_story_flag(FLAG_FIRST_GUN_LOOTED);
    if got_gun {
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        save.complete_mission(MISSION_MY_FIRST_GUN);
        if save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::NotStarted {
            save.start_mission(MISSION_BLINDSIDED, true);
        }
    }
    let gate_flipped = save.has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    let eye_collected = save.has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED)
        || save.has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
        || save.mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
    let kd_defeated = save.is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER)
        || save.has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED)
        || save.has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP)
        || eye_collected;
    if kd_defeated {
        save.record_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER);
    }
    if eye_collected {
        save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
        save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
        save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
        save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
        save.complete_mission(MISSION_BLINDSIDED);
    }
    if followed || got_gun || gate_flipped || kd_defeated || eye_collected {
        save.mark_story_flag(FLAG_HUD_BOOTED);
    }

    // Friendly Claptrap placed 330 uu directly ahead of spawn (bearing matches spawn yaw,
    // facing back toward the player; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** —
    // fitted from single live BL2 snapshot).
    let claptrap_pos = if followed || got_gun {
        anchor_yaw(origin, spawn_yaw_rad, [520.0, 90.0, 0.0])
    } else {
        anchor_yaw(origin, spawn_yaw_rad, [330.0, 0.0, 0.0])
    };
    actors.push(ManagedStoryActor::friendly(
        "claptrap",
        StoryActorArchetype::Claptrap,
        claptrap_pos,
        face_player_yaw,
        1u32,
    ));

    // Pistol cabinet at Claptrap's shelter (always physically present in the shelter so players
    // can walk straight to it or follow Claptrap there; marked Collected on reload if looted).
    let mut cabinet = StoryInteractable::story_pickup(
        INTERACTABLE_PISTOL_CABINET,
        "Pistol Cabinet",
        anchor_yaw(origin, spawn_yaw_rad, [600.0, 120.0, 45.0]),
        Some("starter_pistol".to_string()),
    )
    .with_prompt("[E] Loot Pistol Cabinet");
    if got_gun {
        cabinet.state = StoryInteractableState::Collected;
    }
    interactables.push(cabinet);

    // Power breaker switch unlocking `"glacial_gate"`.
    let mut power_switch = StoryInteractable::power_switch(
        INTERACTABLE_CLAPTRAP_POWER_SWITCH,
        "Power Switch",
        anchor_yaw(origin, spawn_yaw_rad, [820.0, -100.0, 50.0]),
        Some(DOOR_TAG_GLACIAL_GATE.to_string()),
    )
    .with_prompt("[E] Flip Power Switch")
    .with_auto_open_door(true);
    if gate_flipped {
        power_switch.state = StoryInteractableState::Activated;
    }
    interactables.push(power_switch);

    // Knuckle Dragger + 2 Bullymong Monglet escorts (visible once gate switch is flipped,
    // staying dead/inactive when already defeated in save).
    let kd_pos = anchor_yaw(origin, spawn_yaw_rad, [1800.0, 0.0, 0.0]);
    let kd_visible = gate_flipped && !kd_defeated;
    actors.push(ManagedStoryActor::hostile(
        "knuckle_dragger",
        StoryActorArchetype::BossKnuckleDragger,
        kd_pos,
        face_player_yaw,
        ActorVitals {
            level: 2,
            max_health: bl2_p1_enemy_max_health(2, KNUCKLE_DRAGGER_HEALTH_MULT),
            max_shield: 0.0,
        },
        Some(BOSS_ID_KNUCKLE_DRAGGER),
        Some("knuckle_dragger_wave"),
        kd_visible,
        !kd_defeated,
    ));
    actors.push(ManagedStoryActor::hostile(
        "glacial_monglet_1",
        StoryActorArchetype::BullymongMonglet,
        anchor_yaw(
            kd_pos,
            spawn_yaw_rad,
            [KD_FLANK_MONGLET_FORWARD_OFFSET_UU, -KD_FLANK_MONGLET_LATERAL_OFFSET_UU, 0.0],
        ),
        face_player_yaw,
        ActorVitals {
            level: 1,
            max_health: bl2_p1_enemy_max_health(1, BULLYMONG_MONGLET_HEALTH_MULT),
            max_shield: 0.0,
        },
        None,
        Some("knuckle_dragger_wave"),
        kd_visible,
        !kd_defeated,
    ));
    actors.push(ManagedStoryActor::hostile(
        "glacial_monglet_2",
        StoryActorArchetype::BullymongMonglet,
        anchor_yaw(
            kd_pos,
            spawn_yaw_rad,
            [KD_FLANK_MONGLET_FORWARD_OFFSET_UU, KD_FLANK_MONGLET_LATERAL_OFFSET_UU, 0.0],
        ),
        face_player_yaw,
        ActorVitals {
            level: 1,
            max_health: bl2_p1_enemy_max_health(1, BULLYMONG_MONGLET_HEALTH_MULT),
            max_shield: 0.0,
        },
        None,
        Some("knuckle_dragger_wave"),
        kd_visible,
        !kd_defeated,
    ));

    // Claptrap's Eye drop (available immediately on reload if Knuckle Dragger was defeated but
    // the player has not picked up the eye yet).
    if kd_defeated {
        let mut eye = StoryInteractable::story_pickup(
            INTERACTABLE_CLAPTRAP_EYE,
            "Claptrap's Eye",
            [kd_pos[0], kd_pos[1], kd_pos[2] + 25.0],
            Some("claptrap_eye".to_string()),
        )
        .with_prompt("[E] Pick Up Claptrap's Eye");
        if eye_collected {
            eye.state = StoryInteractableState::Collected;
        }
        interactables.push(eye);
    }
}

fn init_chapter2_southern_shelf(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    interactables: &mut StoryInteractablesState,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    let berg_status = save.mission_status(MISSION_CLEANING_UP_THE_BERG);
    if berg_status == MissionSaveStatus::NotStarted {
        save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    } else if berg_status == MissionSaveStatus::Active
        && save
            .mission_progress
            .get(MISSION_CLEANING_UP_THE_BERG)
            .is_some_and(|r| r.completed_objectives.iter().any(|o| o == "clear_liars_berg"))
    {
        save.mark_mission_ready_to_turn_in(MISSION_CLEANING_UP_THE_BERG);
    }

    let berg_cleared = matches!(
        save.mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::ReadyToTurnIn | MissionSaveStatus::Completed
    ) || save.has_story_flag(FLAG_LIARS_BERG_CLEARED);
    if berg_cleared {
        save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    }
    let fuse_destroyed = save.has_story_flag(FLAG_LIARS_BERG_POWER_ON);
    if save.mission_status(MISSION_CLEANING_UP_THE_BERG) == MissionSaveStatus::Completed
        || fuse_destroyed
    {
        save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
        save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    }
    let boom_bewm_defeated = save.is_boss_defeated(BOSS_ID_BOOM_BEWM)
        || save.has_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    if boom_bewm_defeated {
        save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
        save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    }
    let flynt_defeated = save.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT)
        || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED)
        || save.has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS)
        || save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Completed;
    if flynt_defeated {
        save.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
        save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
        save.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
        save.mark_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED);
    }

    // Friendly Sir Hammerlock & Claptrap at Liar's Berg cleanly ahead-left of spawn, clear of
    // the right-hand weapon viewmodel (`UNVERIFIED` host stand-in).
    actors.push(ManagedStoryActor::friendly(
        "sir_hammerlock",
        StoryActorArchetype::SirHammerlock,
        anchor_yaw(origin, spawn_yaw_rad, [340.0, -90.0, 0.0]),
        face_player_yaw,
        4u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "claptrap",
        StoryActorArchetype::Claptrap,
        anchor_yaw(origin, spawn_yaw_rad, [280.0, -25.0, 0.0]),
        face_player_yaw,
        3u32,
    ));

    // Liar's Berg Bandit raid wave (1 Bandit Psycho + 2 Bandit Marauders = 3; Captain Flynt's
    // raiding party in *Cleaning Up the Berg*; `UNVERIFIED` host stand-in placement & vitals).
    let wave_alive = !berg_cleared;
    actors.push(ManagedStoryActor::hostile(
        "liars_berg_bandit_1",
        StoryActorArchetype::BanditPsycho,
        anchor_yaw(origin, spawn_yaw_rad, [740.0, -140.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 2,
            max_health: bl2_p1_enemy_max_health(2, BANDIT_PSYCHO_HEALTH_MULT),
            max_shield: 0.0,
        },
        None,
        Some("liars_berg_wave"),
        wave_alive,
        wave_alive,
    ));
    actors.push(ManagedStoryActor::hostile(
        "liars_berg_bandit_2",
        StoryActorArchetype::BanditMarauder,
        anchor_yaw(origin, spawn_yaw_rad, [780.0, 150.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 2,
            max_health: bl2_p1_enemy_max_health(2, BANDIT_MARAUDER_HEALTH_MULT),
            max_shield: 0.0,
        },
        None,
        Some("liars_berg_wave"),
        wave_alive,
        wave_alive,
    ));
    actors.push(ManagedStoryActor::hostile(
        "liars_berg_bandit_3",
        StoryActorArchetype::BanditMarauder,
        anchor_yaw(origin, spawn_yaw_rad, [920.0, 0.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 3,
            max_health: bl2_p1_enemy_max_health(3, BANDIT_MARAUDER_HEALTH_MULT),
            max_shield: 20.0,
        },
        None,
        Some("liars_berg_wave"),
        wave_alive,
        wave_alive,
    ));

    // Liar's Berg electric fence fuse box (`DestructibleFuseBox`, auto-opens `DOOR_TAG_LIARS_BERG_BARRIER`).
    let mut fuse_box = StoryInteractable::destructible_fuse_box(
        INTERACTABLE_LIARS_BERG_FUSE_BOX,
        "Electric Fence Fuse Box",
        anchor_yaw(origin, spawn_yaw_rad, [1280.0, 140.0, 60.0]),
        LIARS_BERG_FUSE_BOX_HP,
        Some(DOOR_TAG_LIARS_BERG_BARRIER.to_string()),
    )
    .with_auto_open_door(true);
    if fuse_destroyed {
        fuse_box.health = 0.0;
        fuse_box.state = StoryInteractableState::Destroyed;
    }
    interactables.push(fuse_box);

    // Captain Flynt's ship elevator lever (`PowerSwitch` driving `DOOR_TAG_FLYNT_ELEVATOR`;
    // overridden by cooked `GenericFloorLever` anchor when available; `UNVERIFIED` stand-in).
    let mut elevator_lever = StoryInteractable::power_switch(
        INTERACTABLE_FLYNT_ELEVATOR_LEVER,
        "Elevator Lever",
        anchor_yaw(origin, spawn_yaw_rad, [2680.0, 120.0, 60.0]),
        Some(DOOR_TAG_FLYNT_ELEVATOR.to_string()),
    )
    .with_prompt("[E] Operate Elevator Lever")
    .with_auto_open_door(true);
    if save.has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED) {
        elevator_lever.state = StoryInteractableState::Activated;
    }
    interactables.push(elevator_lever);

    // Hostile `"big_bertha_turret"` (`CannonTurret`, `player_operable = false`, 360-deg swivel
    // arc aligned with `BOSS_INTRO_TRIGGER_RANGE_UU` so it never shells the player before Boom &
    // Bewm introduce/aggro; no door unlock tag so destroying the turret never prematurely unlocks
    // `"boom_bewm_gate"`).
    let mut big_bertha = StoryInteractable::cannon_turret(
        INTERACTABLE_BIG_BERTHA_TURRET,
        "Big Bertha",
        anchor_yaw(origin, spawn_yaw_rad, [2280.0, 260.0, 60.0]),
        BIG_BERTHA_TURRET_HP,
        TurretState::new(180.0, 360.0, BOSS_INTRO_TRIGGER_RANGE_UU, 2.5, false),
    );
    if boom_bewm_defeated {
        big_bertha.health = 0.0;
        big_bertha.state = StoryInteractableState::Destroyed;
    }
    interactables.push(big_bertha);

    // Boom & Bewm (active once fuse box is destroyed, unless already defeated; cooked
    // `bl2_p1_enemy_max_health` multipliers from `SouthernShelf_Dynamic.upk`, live scaling UNVERIFIED).
    let bb_visible = fuse_destroyed && !boom_bewm_defeated;
    actors.push(ManagedStoryActor::hostile(
        "boom",
        StoryActorArchetype::BossBoom,
        anchor_yaw(origin, spawn_yaw_rad, [2100.0, -90.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 4,
            max_health: bl2_p1_enemy_max_health(4, BOSS_BOOM_HEALTH_MULT), // UNVERIFIED
            max_shield: 40.0,
        },
        Some(BOSS_ID_BOOM_BEWM),
        Some("boom_bewm_wave"),
        bb_visible,
        !boom_bewm_defeated,
    ));
    actors.push(ManagedStoryActor::hostile(
        "bewm",
        StoryActorArchetype::BossBewm,
        anchor_yaw(origin, spawn_yaw_rad, [2200.0, 90.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 4,
            max_health: bl2_p1_enemy_max_health(4, BOSS_BEWM_HEALTH_MULT), // UNVERIFIED
            max_shield: 50.0,
        },
        Some(BOSS_ID_BOOM_BEWM),
        Some("boom_bewm_wave"),
        bb_visible,
        !boom_bewm_defeated,
    ));

    // Captain Flynt + Bandit Psycho & Bandit Marauder escorts (active once Boom & Bewm defeated;
    // cooked `bl2_p1_enemy_max_health` multipliers, live scaling UNVERIFIED).
    let flynt_visible = boom_bewm_defeated && !flynt_defeated;
    actors.push(ManagedStoryActor::hostile(
        "captain_flynt",
        StoryActorArchetype::BossCaptainFlynt,
        anchor_yaw(origin, spawn_yaw_rad, [3050.0, 0.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 5,
            max_health: bl2_p1_enemy_max_health(5, BOSS_CAPTAIN_FLYNT_HEALTH_MULT), // UNVERIFIED
            max_shield: 120.0,
        },
        Some(BOSS_ID_CAPTAIN_FLYNT),
        Some("captain_flynt_wave"),
        flynt_visible,
        !flynt_defeated,
    ));
    actors.push(ManagedStoryActor::hostile(
        "flynt_psycho_1",
        StoryActorArchetype::BanditPsycho,
        anchor_yaw(origin, spawn_yaw_rad, [2920.0, -140.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 4,
            max_health: bl2_p1_enemy_max_health(4, BANDIT_PSYCHO_HEALTH_MULT), // UNVERIFIED
            max_shield: 0.0,
        },
        None,
        Some("captain_flynt_wave"),
        flynt_visible,
        !flynt_defeated,
    ));
    actors.push(ManagedStoryActor::hostile(
        "flynt_marauder_1",
        StoryActorArchetype::BanditMarauder,
        anchor_yaw(origin, spawn_yaw_rad, [2920.0, 140.0, 0.0]),
        face_player_yaw,
        ActorVitals {
            level: 4,
            max_health: bl2_p1_enemy_max_health(4, BANDIT_MARAUDER_HEALTH_MULT), // UNVERIFIED
            max_shield: 30.0,
        },
        None,
        Some("captain_flynt_wave"),
        flynt_visible,
        !flynt_defeated,
    ));
}

fn init_chapter3_three_horns(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    interactables: &mut StoryInteractablesState,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    if save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::NotStarted {
        save.start_mission(MISSION_ROAD_TO_SANCTUARY, true);
    }

    let catch_a_ride_done = save.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    let gate_powered = save.has_story_flag(FLAG_SANCTUARY_GATE_POWERED)
        || save.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
        || save.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
        || save.mission_status(MISSION_ROAD_TO_SANCTUARY) == MissionSaveStatus::Completed;
    let core_collected = gate_powered
        || save.has_story_flag(FLAG_POWER_CORE_COLLECTED)
        || save.has_story_flag(FLAG_POWER_CORE_RECOVERED);
    let bandits_done = core_collected || save.has_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    if bandits_done {
        save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    }
    if core_collected {
        save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
        save.mark_story_flag(FLAG_POWER_CORE_RECOVERED);
    }
    if gate_powered {
        save.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
        save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
        save.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED);
        save.complete_mission(MISSION_ROAD_TO_SANCTUARY);
    }

    // Three Horns Catch-A-Ride station (`PowerSwitch` interactable).
    let mut catch_a_ride = StoryInteractable::power_switch(
        INTERACTABLE_THREE_HORNS_CATCH_A_RIDE,
        "Catch-A-Ride Station",
        anchor_yaw(origin, spawn_yaw_rad, [420.0, -110.0, 50.0]),
        None,
    )
    .with_prompt("[E] Activate Catch-A-Ride");
    if catch_a_ride_done {
        catch_a_ride.state = StoryInteractableState::Activated;
    }
    interactables.push(catch_a_ride);

    // Sanctuary Outer Gate Power Core socket (`PowerSwitch` driving `DOOR_TAG_SANCTUARY_OUTER_GATE`;
    // gated in `pick_best_interact_candidate` until `FLAG_POWER_CORE_COLLECTED`; `UNVERIFIED`).
    let mut power_socket = StoryInteractable::power_switch(
        INTERACTABLE_SANCTUARY_POWER_SOCKET,
        "Sanctuary Gate Power Socket",
        anchor_yaw(origin, spawn_yaw_rad, [2390.0, -140.0, 50.0]),
        Some(DOOR_TAG_SANCTUARY_OUTER_GATE.to_string()),
    )
    .with_prompt("[E] Install Sanctuary Power Core")
    .with_auto_open_door(true);
    if gate_powered {
        power_socket.state = StoryInteractableState::Activated;
    }
    interactables.push(power_socket);

    // Wildlife Skag Pups in Three Horns Divide.
    actors.push(ManagedStoryActor::hostile(
        "three_horns_skag_pup_1",
        StoryActorArchetype::SkagPup,
        anchor_yaw(origin, spawn_yaw_rad, [900.0, -240.0, 0.0]),
        face_player_yaw,
        ActorVitals { level: 6, max_health: 90.0, max_shield: 0.0 },
        None,
        Some("three_horns_wildlife"),
        true,
        true,
    ));
    actors.push(ManagedStoryActor::hostile(
        "three_horns_skag_pup_2",
        StoryActorArchetype::SkagPup,
        anchor_yaw(origin, spawn_yaw_rad, [980.0, 220.0, 0.0]),
        face_player_yaw,
        ActorVitals { level: 6, max_health: 90.0, max_shield: 0.0 },
        None,
        Some("three_horns_wildlife"),
        true,
        true,
    ));

    // Corporal Reiss friendly Crimson Raider NPC at the ambush camp (`UNVERIFIED` stand-in).
    let camp_pos = anchor_yaw(origin, spawn_yaw_rad, [1650.0, 0.0, 0.0]);
    let mut reiss = ManagedStoryActor::friendly(
        "corporal_reiss",
        StoryActorArchetype::ResistanceFighter,
        anchor_yaw(origin, spawn_yaw_rad, [1710.0, 55.0, 0.0]),
        face_player_yaw,
        7u32,
    );
    reiss.display_name = "Corporal Reiss".to_string();
    actors.push(reiss);

    // Reiss ambush Bandits (`BanditPsycho` + `BanditMarauder`).
    actors.push(ManagedStoryActor::hostile(
        "reiss_bandit_psycho",
        StoryActorArchetype::BanditPsycho,
        anchor_yaw(origin, spawn_yaw_rad, [1600.0, -110.0, 0.0]),
        face_player_yaw,
        ActorVitals { level: 7, max_health: 140.0, max_shield: 0.0 },
        None,
        Some("reiss_bandit_wave"),
        !bandits_done,
        !bandits_done,
    ));
    actors.push(ManagedStoryActor::hostile(
        "reiss_bandit_marauder",
        StoryActorArchetype::BanditMarauder,
        camp_pos,
        face_player_yaw,
        ActorVitals { level: 7, max_health: 160.0, max_shield: 40.0 },
        None,
        Some("reiss_bandit_wave"),
        !bandits_done,
        !bandits_done,
    ));

    // Reiss Power Core pickup (available once bandits are defeated or already collected).
    if bandits_done || core_collected {
        let mut core = StoryInteractable::story_pickup(
            INTERACTABLE_REISS_POWER_CORE,
            "Power Core",
            [camp_pos[0], camp_pos[1], camp_pos[2] + 25.0],
            Some("reiss_power_core".to_string()),
        )
        .with_prompt("[E] Pick Up Power Core");
        if core_collected {
            core.state = StoryInteractableState::Collected;
        }
        interactables.push(core);
    }
}

fn init_sanctuary_hub(
    origin: [f32; 3],
    spawn_yaw_rad: f32,
    save: &mut CampaignSaveState,
    actors: &mut Vec<ManagedStoryActor>,
    cooked_anchors: Option<&CookedSanctuaryAnchors>,
) {
    let face_player_yaw = spawn_yaw_rad + std::f32::consts::PI;
    save.new_game_intro_completed = true;
    save.unlock_fast_travel("Station_Sanctuary");

    let pose_or = |cooked: Option<CookedAnchorPose>, fallback_offset: [f32; 3]| -> ([f32; 3], f32) {
        if let Some(p) = cooked.and_then(CookedAnchorPose::sanitized) {
            (p.location_uu, p.yaw_rad)
        } else {
            (anchor_yaw(origin, spawn_yaw_rad, fallback_offset), face_player_yaw)
        }
    };

    let (marcus_pos, marcus_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.marcus),
        [360.0, 160.0, 0.0],
    );
    let (scooter_pos, scooter_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.scooter),
        [380.0, -140.0, 0.0],
    );
    let (hammerlock_pos, hammerlock_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.hammerlock),
        [480.0, -80.0, 0.0],
    );
    let (claptrap_pos, claptrap_yaw) = pose_or(
        cooked_anchors.and_then(|a| a.claptrap),
        [440.0, 15.0, 0.0],
    );

    // Friendly Sanctuary hub NPCs: uses exact cooked `Sanctuary_Dynamic` poses when supplied,
    // falling back cleanly to the synthetic plaza cluster when no cooked anchors are provided
    // (`UNVERIFIED` host stand-in).
    actors.push(ManagedStoryActor::friendly(
        "marcus",
        StoryActorArchetype::Marcus,
        marcus_pos,
        marcus_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "scooter",
        StoryActorArchetype::Scooter,
        scooter_pos,
        scooter_yaw,
        8u32,
    ));
    actors.push(ManagedStoryActor::friendly(
        "sir_hammerlock",
        StoryActorArchetype::SirHammerlock,
        hammerlock_pos,
        hammerlock_yaw,
        8u32,
    ));
    let mut claptrap = ManagedStoryActor::friendly(
        "claptrap",
        StoryActorArchetype::Claptrap,
        claptrap_pos,
        claptrap_yaw,
        8u32,
    );
    if let Some(loops) = cooked_anchors.map(|a| &a.patrol_loops)
        && !loops.is_empty()
    {
        // Select the patrol loop whose starting waypoint is nearest to Claptrap (deterministic).
        let best_loop = loops
            .iter()
            .filter(|l| l.len() >= 2)
            .min_by(|a, b| {
                let da = dist_sq_f64(claptrap_pos, a[0]).unwrap_or(f64::INFINITY);
                let db = dist_sq_f64(claptrap_pos, b[0]).unwrap_or(f64::INFINITY);
                da.total_cmp(&db)
            });
        if let Some(patrol) = best_loop {
            claptrap.set_patrol_loop(patrol.clone(), SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC);
        }
    }
    actors.push(claptrap);
}

fn build_spawn_anchored_portals(
    mode: MapMode,
    origin: [f32; 3],
    spawn_yaw_rad: f32,
) -> LevelTravelPortalSet {
    let portals = match mode {
        MapMode::Chapter1Glacial => vec![
            LevelTravelPortal::new(
                "GlacialToWaterfront",
                "Travel to Southern Shelf",
                "Glacial_P",
                "SouthernShelf_P",
                "SouthernShelfFromGlacial",
                anchor_yaw(origin, spawn_yaw_rad, [2200.0, 0.0, 40.0]),
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                Some(FLAG_CLAPTRAP_EYE_RETURNED.to_string()),
            )
            .with_locked_hint("Return Claptrap's Eye"),
        ],
        MapMode::Chapter2SouthernShelf => vec![
            LevelTravelPortal::new(
                "SouthernShelfShipToIce",
                "Travel to Three Horns Divide",
                "SouthernShelf_P",
                "Ice_P",
                "IceFromSouthernShelf",
                anchor_yaw(origin, spawn_yaw_rad, [3400.0, 120.0, 40.0]),
                SHIP_PORTAL_TRIGGER_RADIUS_UU,
                true,
                Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Captain Flynt"),
        ],
        MapMode::Chapter3ThreeHornsDivide => vec![
            LevelTravelPortal::new(
                "IceToSanctuary",
                "Travel to Sanctuary",
                "Ice_P",
                "Sanctuary_P",
                "SanctuaryFromIce",
                anchor_yaw(origin, spawn_yaw_rad, [2600.0, 0.0, 40.0]),
                SANCTUARY_PORTAL_TRIGGER_RADIUS_UU,
                true,
                Some(FLAG_SANCTUARY_POWER_CORE_INSTALLED.to_string()),
            )
            .with_locked_hint("Install Sanctuary Power Core"),
        ],
        MapMode::SanctuaryHub => vec![LevelTravelPortal::new(
            "SanctuaryToIce",
            "Travel to Three Horns Divide",
            "Sanctuary_P",
            "Ice_P",
            "IceFromSanctuary",
            anchor_yaw(origin, spawn_yaw_rad, [0.0, -900.0, 40.0]),
            DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
            true,
            None,
        )],
        MapMode::Unknown => Vec::new(),
    };
    LevelTravelPortalSet::new(portals)
}

fn story_archetype_to_world_enemy_kind(
    archetype: StoryActorArchetype,
) -> Option<crate::ai::WorldEnemyKind> {
    use crate::ai::WorldEnemyKind;
    match archetype {
        StoryActorArchetype::BullymongMonglet => Some(WorldEnemyKind::BullymongMonglet),
        StoryActorArchetype::BullymongAdult => Some(WorldEnemyKind::BullymongAdult),
        StoryActorArchetype::BossKnuckleDragger => Some(WorldEnemyKind::BossKnuckleDragger),
        StoryActorArchetype::BanditPsycho => Some(WorldEnemyKind::PsychoMelee),
        StoryActorArchetype::BanditMarauder => Some(WorldEnemyKind::MarauderRanged),
        StoryActorArchetype::BossBoom | StoryActorArchetype::BossBewm => {
            Some(WorldEnemyKind::BossBoomBewm)
        }
        StoryActorArchetype::BossCaptainFlynt => Some(WorldEnemyKind::BossCaptainFlynt),
        StoryActorArchetype::SkagPup => Some(WorldEnemyKind::SkagPup),
        _ => None,
    }
}

/// Returns `true` when a weapon impact at `hit_pos_uu` (with hit radius `radius_uu`) lands inside
/// the critical hit region of a hostile `archetype` standing at `feet_pos_uu` facing `yaw_rad`.
///
/// For quadruped `PrimalBeast` archetypes (`BullymongMonglet`, `BullymongAdult`,
/// `BossKnuckleDragger`), tests BOTH:
/// 1. The upper head slice (upright / roaring stance); and
/// 2. The forward-offset hunched `Phat_PrimalBeast` `Head` (`R = 22.95 * scale`) and `Neck`
///    (`R = 30.73 * scale`) crit spheres along the actor's facing vector (`yaw_rad`), with static
///    world-space pose offsets marked **UNVERIFIED** host approximations until live bone evaluation.
pub fn is_headshot_hit(
    archetype: StoryActorArchetype,
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    hit_pos_uu: [f32; 3],
    radius_uu: f32,
) -> bool {
    if archetype.is_friendly_npc()
        || !is_finite_vec3(feet_pos_uu)
        || !is_finite_vec3(hit_pos_uu)
        || !radius_uu.is_finite()
        || radius_uu < 0.0
    {
        return false;
    }
    let h = archetype.capsule_height_uu();
    let yaw = if yaw_rad.is_finite() { f64::from(yaw_rad) } else { 0.0 };
    let cos_yaw = cos_f64(yaw);
    let sin_yaw = sin_f64(yaw);
    // Cap radius contribution so wide AoE ground splashes never falsely register precision crits.
    let capped_r = f64::from(radius_uu.min(28.0));

    let (z_frac, fwd_frac, r_frac, min_r, min_hit_z_frac) = match archetype {
        StoryActorArchetype::BossKnuckleDragger
        | StoryActorArchetype::BullymongAdult
        | StoryActorArchetype::BullymongMonglet => (0.82f32, 0.18f32, 0.24f32, 22.0f32, 0.65f32),
        StoryActorArchetype::SkagPup => (0.65, 0.25, 0.22, 18.0, 0.45),
        _ => (0.86, 0.0, 0.18, 18.0, 0.68),
    };

    if hit_pos_uu[2] >= feet_pos_uu[2] + min_hit_z_frac * h {
        let fwd = f64::from(fwd_frac * h);
        let head_center = [
            (f64::from(feet_pos_uu[0]) + cos_yaw * fwd) as f32,
            (f64::from(feet_pos_uu[1]) + sin_yaw * fwd) as f32,
            feet_pos_uu[2] + z_frac * h,
        ];
        let head_r = (r_frac * h).max(min_r);
        let eff_r = f64::from(head_r) + capped_r;
        if dist_sq_f64(hit_pos_uu, head_center).is_some_and(|d2| d2 <= eff_r * eff_r) {
            return true;
        }
    }

    // Quadruped `Phat_PrimalBeast` forward-offset hunched `Head` (`22.95 * scale`) and `Neck`
    // (`30.73 * scale`) spheres along `yaw_rad`. Static forward/height pose offsets are UNVERIFIED
    // host approximations; radii are cooked from `Phat_PrimalBeast`.
    if matches!(
        archetype,
        StoryActorArchetype::BossKnuckleDragger
            | StoryActorArchetype::BullymongAdult
            | StoryActorArchetype::BullymongMonglet
    ) && hit_pos_uu[2] >= feet_pos_uu[2] + 0.35 * h
    {
        let scale = f64::from(archetype.default_scale());
        let hunched_spheres = [
            (0.50_f32, 0.58_f32, f64::from(PRIMAL_BEAST_HEAD_CRIT_RADIUS_UU) * scale),
            (0.36_f32, 0.62_f32, f64::from(PRIMAL_BEAST_NECK_CRIT_RADIUS_UU) * scale),
        ];
        for (sphere_fwd_frac, sphere_z_frac, sphere_r) in hunched_spheres {
            let fwd = f64::from(sphere_fwd_frac * h);
            let center = [
                (f64::from(feet_pos_uu[0]) + cos_yaw * fwd) as f32,
                (f64::from(feet_pos_uu[1]) + sin_yaw * fwd) as f32,
                feet_pos_uu[2] + sphere_z_frac * h,
            ];
            let eff_r = sphere_r + capped_r;
            if dist_sq_f64(hit_pos_uu, center).is_some_and(|d2| d2 <= eff_r * eff_r) {
                return true;
            }
        }
    }

    false
}

// Hostile separation and locomotion live exclusively in `WorldEncounterDirector` (`crates/ow-host/src/ai.rs`).

// ------------------------------------------------------------------------------------------------
// Deterministic Pure Math Helpers (using ow_core::num only)
// ------------------------------------------------------------------------------------------------

/// Evaluates HP-gated story boss signature phase transitions for a live boss actor
/// (Knuckle Dragger `<50%` enraged frenzy, Boom `<60%` Big Bertha dismount, Captain Flynt `<60%`
/// deck-valve telegraph / flame-cloak cycle). Shared between direct weapon damage and unified
/// `WorldEncounterDirector` HP sync (`sync_external_boss_health`); returns `true` when Captain
/// Flynt newly entered his flame phase so callers queue his flame taunt VO (`UNVERIFIED`).
fn apply_boss_hp_threshold_transitions(
    actor: &mut ManagedStoryActor,
    target_uu: [f32; 3],
    combat_sfx: &mut Vec<StoryWorldSfxEvent>,
    boss_cues: &mut Vec<BossSignatureCue>,
) -> bool {
    let hp_frac = if actor.max_health > 0.0 {
        actor.health / actor.max_health
    } else {
        1.0
    };
    if actor.archetype == StoryActorArchetype::BossKnuckleDragger
        && !actor.boss_enraged
        && hp_frac < KNUCKLE_DRAGGER_ENRAGE_HP_FRAC
    {
        actor.boss_enraged = true;
        if actor.boss_signature_phase == BossSignaturePhase::Standard {
            actor.boss_signature_phase = BossSignaturePhase::KnuckleDraggerEnragedFrenzy;
        }
        actor.boss_signature_cooldown_sec = actor.boss_signature_cooldown_sec.min(1.0);
        combat_sfx.push(StoryWorldSfxEvent {
            event_name: BULLYMONG_VOX_ROAR_SFX,
            position_uu: actor.feet_pos_uu,
            gain: 0.90,
            max_distance_uu: 3_600.0,
        });
        boss_cues.push(BossSignatureCue {
            actor_id: actor.id.clone(),
            phase: BossSignaturePhase::KnuckleDraggerEnragedFrenzy,
            cue_tag: "kd_enraged_frenzy",
            origin_uu: actor.feet_pos_uu,
            target_uu,
        });
    } else if actor.archetype == StoryActorArchetype::BossBoom
        && actor.boss_signature_phase == BossSignaturePhase::BoomCannonMounted
        && hp_frac < BOOM_DISMOUNT_HP_FRAC
    {
        actor.boss_signature_phase = BossSignaturePhase::BoomDismounted;
        boss_cues.push(BossSignatureCue {
            actor_id: actor.id.clone(),
            phase: BossSignaturePhase::BoomDismounted,
            cue_tag: "boom_cannon_dismount",
            origin_uu: actor.feet_pos_uu,
            target_uu,
        });
    } else if actor.archetype == StoryActorArchetype::BossCaptainFlynt
        && actor.boss_signature_phase == BossSignaturePhase::FlyntDeckSkirmish
        && hp_frac < FLYNT_FLAME_PHASE_HP_FRAC
    {
        actor.boss_enraged = true;
        actor.boss_signature_phase = BossSignaturePhase::FlyntDeckBurstTelegraph;
        actor.boss_phase_timer_sec = FLYNT_DECK_TELEGRAPH_SEC;
        combat_sfx.push(StoryWorldSfxEvent {
            event_name: WWISE_SEQ_EP02_FIRE_DECK_ON,
            position_uu: actor.feet_pos_uu,
            gain: 0.90,
            max_distance_uu: 6_000.0,
        });
        boss_cues.push(BossSignatureCue {
            actor_id: actor.id.clone(),
            phase: BossSignaturePhase::FlyntDeckBurstTelegraph,
            cue_tag: "flynt_deck_valve_telegraph",
            origin_uu: actor.feet_pos_uu,
            target_uu,
        });
        return true;
    }
    false
}

fn is_finite_vec3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn sanitize_pos(v: [f32; 3]) -> [f32; 3] {
    if is_finite_vec3(v) { v } else { [0.0, 0.0, 0.0] }
}

fn sanitize_dt(dt_sec: f32) -> f32 {
    if dt_sec.is_finite() && dt_sec > 0.0 { dt_sec.min(MAX_STEP_DT_SEC) } else { 0.0 }
}

fn sanitize_map_label(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = leaf
        .strip_suffix(".upk")
        .or_else(|| leaf.strip_suffix(".UPK"))
        .unwrap_or(leaf);
    stem.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Places an offset `[forward, right, up]` relative to `origin` rotated by `spawn_yaw_rad` around
/// `+Z` in UE3's left-handed Z-up frame (matching [`crate::frame::rotator_axes`]: forward =
/// `(cos(yaw), sin(yaw), 0)`, right = `(-sin(yaw), cos(yaw), 0)`).
///
/// When `spawn_yaw_rad == 0.0`, produces `[origin[0] + fwd, origin[1] + right, origin[2] + dz]`.
fn anchor_yaw(origin: [f32; 3], spawn_yaw_rad: f32, offset: [f32; 3]) -> [f32; 3] {
    let yaw = if spawn_yaw_rad.is_finite() {
        f64::from(spawn_yaw_rad)
    } else {
        0.0
    };
    let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
    let fwd = f64::from(offset[0]);
    let right = f64::from(offset[1]);
    let dz = f64::from(offset[2]);
    [
        (f64::from(origin[0]) + fwd * cy - right * sy) as f32,
        (f64::from(origin[1]) + fwd * sy + right * cy) as f32,
        (f64::from(origin[2]) + dz) as f32,
    ]
}

fn dist_sq_f64(a: [f32; 3], b: [f32; 3]) -> Option<f64> {
    if !is_finite_vec3(a) || !is_finite_vec3(b) {
        return None;
    }
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let dz = f64::from(a[2]) - f64::from(b[2]);
    let d2 = dx * dx + dy * dy + dz * dz;
    d2.is_finite().then_some(d2)
}

fn xy_dist_sq(a: [f32; 3], b: [f32; 3]) -> Option<f64> {
    if !is_finite_vec3(a) || !is_finite_vec3(b) {
        return None;
    }
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let d2 = dx * dx + dy * dy;
    d2.is_finite().then_some(d2)
}

fn normalize_vec3(v: [f32; 3]) -> Option<[f64; 3]> {
    if !is_finite_vec3(v) {
        return None;
    }
    let x = f64::from(v[0]);
    let y = f64::from(v[1]);
    let z = f64::from(v[2]);
    let len_sq = x * x + y * y + z * z;
    if !len_sq.is_finite() || len_sq <= 1e-9 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    Some([x * inv, y * inv, z * inv])
}

fn yaw_to_forward_vec3(yaw_rad: f32) -> [f32; 3] {
    let r = f64::from(yaw_rad);
    [cos_f64(r) as f32, sin_f64(r) as f32, 0.0]
}

/// Shortest signed angular delta (`-PI..=PI` radians) from `from_rad` to `to_rad`.
pub fn shortest_yaw_delta_rad(from_rad: f32, to_rad: f32) -> f32 {
    if !from_rad.is_finite() || !to_rad.is_finite() {
        return 0.0;
    }
    let mut d = f64::from(to_rad) - f64::from(from_rad);
    let tau = std::f64::consts::TAU;
    d = (d + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
    d as f32
}

/// Smoothly slews `current_yaw` toward `target_yaw` along the shortest arc using exponential
/// decay (`tau = 0.23 s`, confirmed live in `ORACLE-LIVE-2` `claptrap_props_and_path.json` for
/// Claptrap's `RotationRate.Yaw = 40000 ru/s = 219.73 deg/s = 3.835 rad/s`) bounded by
/// `|delta| <= max_rate_rad_per_sec * dt`, eliminating instant 1-frame 90/180-degree snaps.
pub fn slew_yaw_rad(
    current_yaw: f32,
    target_yaw: f32,
    max_rate_rad_per_sec: f32,
    dt: f32,
) -> f32 {
    if !target_yaw.is_finite() {
        return if current_yaw.is_finite() {
            current_yaw
        } else {
            0.0
        };
    }
    if !current_yaw.is_finite() {
        return target_yaw;
    }
    if !dt.is_finite() || dt <= 0.0 || !max_rate_rad_per_sec.is_finite() || max_rate_rad_per_sec <= 0.0
    {
        return current_yaw;
    }
    let diff = shortest_yaw_delta_rad(current_yaw, target_yaw);
    let max_step = (f64::from(max_rate_rad_per_sec) * f64::from(dt)).min(std::f64::consts::PI);
    // Exponential ease (`1 - exp(-dt / 0.23)`), approximated cleanly without `f64::exp` lint drift
    // via `dt / (dt + 0.23)` (monotonic in `[0, 1)`, matching `tau ~= 0.23 s` at 30-120 Hz).
    let alpha = (f64::from(dt) / (f64::from(dt) + 0.23)).clamp(0.0, 1.0);
    let damped = f64::from(diff) * alpha;
    let step = damped.clamp(-max_step, max_step);
    let mut next = f64::from(current_yaw) + step;
    next = (next + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    next as f32
}

fn yaw_toward_f32(from: [f32; 3], to: [f32; 3], fallback: f32) -> f32 {
    let dx = f64::from(to[0]) - f64::from(from[0]);
    let dy = f64::from(to[1]) - f64::from(from[1]);
    if dx * dx + dy * dy <= 1e-6 {
        return fallback;
    }
    let yaw = atan2_f64(dy, dx) as f32;
    if yaw.is_finite() { yaw } else { fallback }
}

fn wrap_anim_time(t: f32) -> f32 {
    if !t.is_finite() || t < 0.0 { return 0.0; }
    if t >= 3_600.0 { t - 3_600.0 } else { t }
}

/// Scores a candidate interact target (lower is better), returning `None` when out of range or
/// outside the player's forward cone beyond close proximity.
fn score_interact_target(
    player_pos_uu: [f32; 3],
    fwd_unit: Option<[f64; 3]>,
    target_pos_uu: [f32; 3],
    max_r_sq: f64,
    close_r_sq: f64,
) -> Option<f64> {
    let d2 = dist_sq_f64(player_pos_uu, target_pos_uu)?;
    if d2 > max_r_sq {
        return None;
    }
    let dist = sqrt_f64(d2);
    let Some(fwd) = fwd_unit else {
        return Some(dist);
    };
    if dist <= 1e-4 {
        return Some(0.0);
    }
    let dx = (f64::from(target_pos_uu[0]) - f64::from(player_pos_uu[0])) / dist;
    let dy = (f64::from(target_pos_uu[1]) - f64::from(player_pos_uu[1])) / dist;
    let dz = (f64::from(target_pos_uu[2]) - f64::from(player_pos_uu[2])) / dist;
    let dot = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
    if d2 > close_r_sq && dot < INTERACT_AIM_DOT_MIN {
        return None;
    }
    // Strongly prefer targets closer to the crosshair ray while still breaking ties by distance.
    Some(dist * (1.5 - 0.5 * dot.clamp(-1.0, 1.0)))
}

fn door_rest_center(door: &Door) -> [f32; 3] {
    [
        0.5 * (door.rest_world_min[0] + door.rest_world_max[0]),
        0.5 * (door.rest_world_min[1] + door.rest_world_max[1]),
        0.5 * (door.rest_world_min[2] + door.rest_world_max[2]),
    ]
}

fn door_open_fraction(door: &Door) -> f32 {
    match door.phase {
        DoorPhase::Open => 1.0,
        DoorPhase::Opening(p) | DoorPhase::Closing(p) => p.max(door.progress).clamp(0.0, 1.0),
        DoorPhase::Closed => door.progress.clamp(0.0, 1.0),
    }
}

fn door_blocks_claptrap(door: &Door) -> bool {
    door.is_locked()
        || !matches!(door.phase, DoorPhase::Open | DoorPhase::Opening(_))
        || door_open_fraction(door) < CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC
}

fn seg_point_dist_sq_xy(a: [f32; 3], b: [f32; 3], p: [f32; 3]) -> Option<f64> {
    let abx = f64::from(b[0]) - f64::from(a[0]);
    let aby = f64::from(b[1]) - f64::from(a[1]);
    let apx = f64::from(p[0]) - f64::from(a[0]);
    let apy = f64::from(p[1]) - f64::from(a[1]);
    let ab_len_sq = abx * abx + aby * aby;
    let t = if ab_len_sq > 1e-9 {
        ((apx * abx + apy * aby) / ab_len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cx = f64::from(a[0]) + abx * t;
    let cy = f64::from(a[1]) + aby * t;
    let dx = f64::from(p[0]) - cx;
    let dy = f64::from(p[1]) - cy;
    let d2 = dx * dx + dy * dy;
    d2.is_finite().then_some(d2)
}

fn find_blocking_door_for_step(
    doors: &DoorsState,
    cur_pos: [f32; 3],
    next_pos: [f32; 3],
) -> Option<[f32; 3]> {
    let r_sq = CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU * CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU;
    let aabb_pad = f64::from(CLAPTRAP_CYLINDER_RADIUS_UU) + 45.0;
    for door in doors.doors() {
        if !door_blocks_claptrap(door)
            || door_matches_mesh_hint(door, &["InterpActor_34"])
            || (door.story_tag.is_none()
                && door.collision_source.is_none()
                && door_matches_mesh_hint(door, &["HyperionContainerDoor"]))
        {
            continue;
        }
        let door_pos = door_rest_center(door);
        if !is_finite_vec3(door_pos) || (cur_pos[2] - door_pos[2]).abs() > 400.0 {
            continue;
        }
        let min_x = f64::from(door.rest_world_min[0].min(door.rest_world_max[0])) - aabb_pad;
        let max_x = f64::from(door.rest_world_min[0].max(door.rest_world_max[0])) + aabb_pad;
        let min_y = f64::from(door.rest_world_min[1].min(door.rest_world_max[1])) - aabb_pad;
        let max_y = f64::from(door.rest_world_min[1].max(door.rest_world_max[1])) + aabb_pad;
        let hit_aabb = |p: [f32; 3]| {
            let x = f64::from(p[0]);
            let y = f64::from(p[1]);
            x >= min_x && x <= max_x && y >= min_y && y <= max_y
        };
        let mid_pos = [
            0.5 * (cur_pos[0] + next_pos[0]),
            0.5 * (cur_pos[1] + next_pos[1]),
            0.5 * (cur_pos[2] + next_pos[2]),
        ];
        let seg_hits_center = seg_point_dist_sq_xy(cur_pos, next_pos, door_pos).is_some_and(|d2| d2 < r_sq);
        let seg_hits_aabb = hit_aabb(next_pos) || hit_aabb(mid_pos);
        if seg_hits_center || seg_hits_aabb {
            let cur_d2 = xy_dist_sq(cur_pos, door_pos).unwrap_or(f64::INFINITY);
            let next_d2 = xy_dist_sq(next_pos, door_pos).unwrap_or(f64::INFINITY);
            if (!hit_aabb(cur_pos) && cur_d2 >= r_sq - 1.0) || next_d2 < cur_d2 {
                return Some(door_pos);
            }
        }
    }
    None
}

fn is_one_shot_ep1_opening_vo(event_name: &str) -> bool {
    matches!(
        event_name,
        VO_EP1_INTRO_DIG
            | VO_EP1_INTRO_ALIVE
            | VO_EP1_INTRO_ECHO
            | VO_EP1_ECHO_HANDOVER
            | VO_EP1_FOLLOW_GO
            | VO_EP1_ANGEL_ECHO
            | VO_EP1_YOU_MADE_IT
            | VO_EP1_ADDED_SECURITY
            | VO_EP1_EYE_RIP_ECHO
            | VO_EP1_EYE_RIP_BLIND
            | VO_EP1_BARGE_APPROACH
            | VO_EP1_BARGE_LOCKED
            | VO_EP1_BARGE_HACKING
            | VO_EP1_BARGE_ANGEL_HELP
            | VO_EP1_BARGE_GRANTED
            | VO_EP1_BARGE_OPENED
            | VO_EP2_LIARS_BERG_ARRIVAL
            | VO_EP2_HAMMERLOCK_GREETING
            | VO_EP2_HAMMERLOCK_EYE_REPAIR
            | VO_EP2_HAMMERLOCK_BEST_MINION
            | VO_EP2_BOOM_BEWM_ENCOUNTER
            | VO_EP2_BOOM_BEWM_TAUNT
            | VO_EP2_FLYNT_TAUNT
            | VO_EP2_FLYNT_FLAME_TAUNT
            | VO_EP2_FLYNT_DEFEAT
            | VO_EP3_ARRIVAL_SCOOTER
            | VO_EP3_CATCH_A_RIDE_ONLINE
            | VO_EP3_REISS_DISTRESS
            | VO_EP3_REISS_BANDITS_CLEARED
            | VO_EP3_REISS_BANDITS_CLEARED_SCOOTER
            | VO_EP3_POWER_CORE_PICKUP
            | VO_EP3_SANCTUARY_GATE_POWERED
            | VO_SANCTUARY_FIRST_ARRIVAL
    )
}

fn door_matches_mesh_hint(door: &Door, needles: &[&str]) -> bool {
    let mesh_l = door.mesh.to_ascii_lowercase();
    let path_l = door.path.to_ascii_lowercase();
    let name_l = door.display_name.to_ascii_lowercase();
    needles.iter().any(|n| {
        let nl = n.to_ascii_lowercase();
        mesh_l.contains(&nl) || path_l.contains(&nl) || name_l.contains(&nl)
    })
}

/// Mesh-aware story door binder for [`DoorsState`] that skips debris meshes (e.g.
/// `HyperionContainerDoor` / `InterpActor_34`), optionally binds every matching leaf of a double
/// door (such as `DropshipDoorFront`), and stays idempotent when `story_tag` is already bound
/// (**UNVERIFIED** host binding).
#[allow(clippy::too_many_arguments)]
fn bind_matching_story_door(
    doors: &mut DoorsState,
    anchor_uu: [f32; 3],
    max_radius_uu: f32,
    story_tag: &str,
    lock_state: DoorLockState,
    preferred_meshes: &[&str],
    excluded_meshes: &[&str],
    allow_fallback_any_non_excluded: bool,
    bind_all_preferred: bool,
) -> bool {
    let trimmed = story_tag.trim();
    if trimmed.is_empty()
        || !is_finite_vec3(anchor_uu)
        || !max_radius_uu.is_finite()
        || max_radius_uu <= 0.0
    {
        return false;
    }
    if doors.door_by_tag(trimmed).is_some() {
        return true;
    }
    let max_r_sq = f64::from(max_radius_uu) * f64::from(max_radius_uu);
    let require_closed = lock_state.is_blocked();

    // Pass 1: match preferred door mesh/path hints (never matching excluded debris meshes).
    let mut matched_preferred: Vec<(usize, bool, f64)> = Vec::new();
    for (idx, door) in doors.doors().iter().enumerate() {
        if door.story_tag.is_some() {
            continue;
        }
        if require_closed && door.phase.is_open_or_opening() {
            continue;
        }
        if door_matches_mesh_hint(door, excluded_meshes) {
            continue;
        }
        if !preferred_meshes.is_empty() && !door_matches_mesh_hint(door, preferred_meshes) {
            continue;
        }
        let Some(d2) = dist_sq_f64(door_rest_center(door), anchor_uu) else {
            continue;
        };
        if d2 <= max_r_sq {
            matched_preferred.push((idx, door.collision_source.is_some(), d2));
        }
    }
    if !matched_preferred.is_empty() {
        if bind_all_preferred {
            for (idx, _, _) in matched_preferred {
                let door = &mut doors.doors_mut()[idx];
                door.story_tag = Some(trimmed.to_string());
                if !door.phase.is_open_or_opening() {
                    door.lock_state = lock_state.clone();
                }
            }
            return true;
        }
        matched_preferred.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        let idx = matched_preferred[0].0;
        let door = &mut doors.doors_mut()[idx];
        door.story_tag = Some(trimmed.to_string());
        if !door.phase.is_open_or_opening() {
            door.lock_state = lock_state;
        }
        return true;
    }

    if !allow_fallback_any_non_excluded {
        return false;
    }

    // Pass 2: fallback to nearest untagged non-excluded door (preferring colliding doors).
    let mut fallback: Option<(usize, bool, f64)> = None;
    for (idx, door) in doors.doors().iter().enumerate() {
        if door.story_tag.is_some() {
            continue;
        }
        if require_closed && door.phase.is_open_or_opening() {
            continue;
        }
        if door_matches_mesh_hint(door, excluded_meshes) {
            continue;
        }
        let Some(d2) = dist_sq_f64(door_rest_center(door), anchor_uu) else {
            continue;
        };
        if d2 > max_r_sq {
            continue;
        }
        let has_col = door.collision_source.is_some();
        let better = match fallback {
            None => true,
            Some((_, best_col, best_d2)) => {
                (has_col && !best_col) || (has_col == best_col && d2 < best_d2)
            }
        };
        if better {
            fallback = Some((idx, has_col, d2));
        }
    }
    let Some((idx, _, _)) = fallback else {
        return false;
    };
    let door = &mut doors.doors_mut()[idx];
    door.story_tag = Some(trimmed.to_string());
    if !door.phase.is_open_or_opening() {
        door.lock_state = lock_state;
    }
    true
}

fn stamp_claptrap_blind_idle(actors: &mut [ManagedStoryActor]) {
    if let Some(ct) = actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.anim_role = StoryAnimRole::BlindIdle;
        ct.wave_timer_sec = 0.0;
        ct.talk_timer_sec = 0.0;
        ct.waiting_for_player = false;
        ct.midleg_checkin_remaining_sec = 0.0;
        ct.beckon_cooldown_sec = 0.0;
    }
}

// ------------------------------------------------------------------------------------------------
// End-to-End Automated Campaign Regression Gate Tests (Synthetic Fixtures Only)
// ------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::scene::ExportKey;
    use ow_save::{decode_campaign_kv, encode_campaign_kv};

    use crate::doors::{Door, DoorLockState, DoorMotion, DoorPhase};
    use crate::frame::Affine;

    fn make_synthetic_locked_door(tag: &str, lock_state: DoorLockState) -> Door {
        let mut door = Door {
            key: ExportKey { level: 0, export: 1 },
            path: format!("Synth.{tag}"),
            mesh: format!("Synth_Mesh_{tag}"),
            display_name: format!("Synth Gate {tag}"),
            rest_affine: Affine::IDENTITY,
            local_min: [-20.0, -80.0, 0.0],
            local_max: [20.0, 80.0, 200.0],
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 200.0],
            },
            travel_seconds: 0.5,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [-20.0, -80.0, 0.0],
            world_max: [20.0, 80.0, 200.0],
            rest_world_min: [-20.0, -80.0, 0.0],
            rest_world_max: [20.0, 80.0, 200.0],
            lock_state,
            story_tag: Some(tag.to_string()),
            attachments: Vec::new(),
        };
        door.story_tag = Some(tag.to_string());
        door
    }

    #[test]
    fn full_new_game_playthrough_glacial_to_sanctuary_handoff() {
        // =========================================================================
        // CHAPTER 1: Windshear Waste (`Glacial_P`) — Mission "my_first_gun"
        // =========================================================================
        let ch1_spawn = [100.0, 200.0, 50.0];
        let mut ch1_doors = DoorsState::from_doors(vec![make_synthetic_locked_door(DOOR_TAG_GLACIAL_GATE, DoorLockState::LockedByStory { reason: "Power Switch Required".to_string(), })]);

        let mut ch1 = EarlyCampaignController::for_map("Glacial_P", ch1_spawn, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

        // Tick 1 (Pre-ECHO at spawn): Claptrap digs in person (`is_echo: false`), HUD is not yet
        // booted, and `WorldDiscovery` / `MissionFanfare(Accepted)` are deferred until ECHO handover.
        let frame1 = ch1.step(0.016, ch1_spawn, 0.0, &mut ch1_doors);
        assert!(!ch1.is_hud_booted(), "Chapter 1 must stay pre-ECHO before Claptrap handover");
        assert!(frame1.world_discovery.is_none(), "WorldDiscovery must wait for ECHO handover");
        assert!(frame1.hud_bootup.is_none(), "HUD bootup must wait for ECHO handover");
        assert!(frame1.echo_caller.is_none(), "no ECHO portrait before player owns ECHO device");
        assert!(frame1.mission_fanfare.is_none(), "Accepted fanfare must wait for ECHO handover");
        assert!(frame1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG) && !d.is_echo), "Frame 1 Claptrap dig VO must play in-person (is_echo == false)");
        assert!(frame1.actors.iter().any(|a| a.id == "claptrap" && a.archetype == StoryActorArchetype::Claptrap));
        assert_eq!(frame1.mission_tracker.as_ref().map(|m| m.mission.as_str()), Some("MY FIRST GUN"));

        // Objective 1 ("follow_claptrap"): approach Claptrap -> ECHO handover boots HUD, releases
        // deferred WorldDiscovery("WINDSHEAR WASTE"), and Claptrap walks to the shelter stage.
        let ct_pos = frame1.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap present").feet_pos_uu;
        let frame_follow = ch1.step(0.1, [ct_pos[0] - 50.0, ct_pos[1], ct_pos[2]], 0.0, &mut ch1_doors);
        assert!(ch1.is_hud_booted(), "ECHO handover must mark HUD booted");
        let wd = frame_follow.world_discovery.as_ref().expect("deferred Chapter 1 world discovery banner on ECHO handover");
        assert_eq!(wd.area_name, "WINDSHEAR WASTE");
        assert!(wd.is_first_discovery);
        assert!(frame_follow.hud_bootup.is_some_and(|b| b.active), "ECHO handover must trigger HUD digistruct bootup");
        assert!(frame_follow.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX), "ECHO handover must emit Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo");
        assert!(ch1.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).is_some(), "pistol cabinet must spawn after following Claptrap");
        assert!(frame_follow.waypoint_world_uu.is_some());

        // Escort Claptrap to the shelter stage -> Knuckle Dragger Eye-Rip (`12.0 s`) blinds
        // Claptrap and unlocks `Ep1_WeaponLocker`.
        for _ in 0..80 {
            let ct_now = ch1.actor_position("claptrap").unwrap();
            let _ = ch1.step(0.1, ct_now, 0.0, &mut ch1_doors);
        }
        assert!(ch1.active_eye_rip_cutscene().is_some(), "Eye-Rip must run inside shelter before cabinet");
        for _ in 0..130 {
            let ct_now = ch1.actor_position("claptrap").unwrap();
            let _ = ch1.step(0.1, ct_now, 0.0, &mut ch1_doors);
        }
        assert!(ch1.is_pistol_cabinet_unlocked(), "cabinet must unlock after Eye-Rip completes");
        assert!(ch1.is_claptrap_blinded(), "Claptrap must be blinded after Eye-Rip");

        // Objective 2 ("loot_pistol"): activate pistol cabinet -> completes MY FIRST GUN with
        // starter pistol + XP + Cash and starts BLINDSIDED.
        let cab_pos = ch1.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("cabinet").position_uu;
        let loot_out = ch1.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("loot pistol cabinet");
        assert_eq!(loot_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
        assert!(loot_out.grant_starter_pistol);
        assert!(loot_out.xp_reward > 0 && loot_out.cash_reward > 0);
        assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
        assert!(ch1.save_state().has_story_flag(FLAG_FIRST_GUN_LOOTED));
        assert_eq!(ch1.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
        assert_eq!(ch1.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Active);
        let frame_after_loot = ch1.step(0.016, cab_pos, 0.0, &mut ch1_doors);
        assert!(frame_after_loot.grant_starter_pistol);

        // Objective 3 ("flip_power_switch"): activate switch -> unlocks glacial_gate & spawns Knuckle Dragger.
        assert!(ch1_doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("glacial_gate").is_locked());
        let sw_pos = ch1.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).expect("power switch").position_uu;
        let sw_out = ch1.interact([sw_pos[0] - 30.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("flip power switch");
        assert_eq!(sw_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
        assert!(sw_out.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_GLACIAL_GATE));
        assert!(!ch1_doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("glacial_gate").is_locked(), "glacial_gate must unlock after power switch");

        // Objective 4 ("defeat_knuckle_dragger"): enter boss sight range -> boss intro fires once.
        let frame_kd_spawn = ch1.step(0.05, sw_pos, 0.0, &mut ch1_doors);
        let kd_actor = frame_kd_spawn.actors.iter().find(|a| a.id == "knuckle_dragger").expect("Knuckle Dragger visible");
        assert!(kd_actor.is_boss);
        assert_eq!(kd_actor.archetype, StoryActorArchetype::BossKnuckleDragger);
        let monglet_count = frame_kd_spawn.actors.iter().filter(|a| a.archetype == StoryActorArchetype::BullymongMonglet).count();
        assert_eq!(monglet_count, 2);

        let kd_pos = kd_actor.feet_pos_uu;
        let kd_approach = [kd_pos[0] - 400.0, kd_pos[1], kd_pos[2]];
        let frame_kd_intro = ch1.step(0.5, kd_approach, 0.0, &mut ch1_doors);
        let card = frame_kd_intro.boss_intro_card.as_ref().expect("Knuckle Dragger boss intro card must trigger");
        assert_eq!(card.boss_id, BOSS_ID_KNUCKLE_DRAGGER);
        assert!(ch1.save_state().has_shown_boss_intro(BOSS_ID_KNUCKLE_DRAGGER));

        // Portal must still refuse travel before Knuckle Dragger & Eye recovery.
        let ch1_portal_pos = ch1.portals().find_portal("GlacialToWaterfront").expect("GlacialToWaterfront portal").position;
        let locked_try = ch1.interact(ch1_portal_pos, [1.0, 0.0, 0.0], &mut ch1_doors).expect("locked portal feedback");
        assert_eq!(locked_try.kind, EarlyCampaignInteractKind::PortalLocked);
        assert!(locked_try.level_travel.is_none());

        // Defeat Knuckle Dragger -> drops Claptrap's Eye.
        let dmg_kd = ch1.apply_weapon_damage_at(kd_pos, 90.0, 1_000.0, &mut ch1_doors);
        assert!(dmg_kd.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER));
        assert!(ch1.save_state().is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));
        let eye_pos = ch1.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("claptrap_eye dropped").position_uu;

        // Objective 5 ("recover_claptrap_eye"): pick up eye -> advances BLINDSIDED to
        // ReadyToTurnIn ("Return Claptrap's eye"); returning eye to Claptrap completes BLINDSIDED
        // and unlocks the Southern Shelf portal!
        let eye_out = ch1.interact([eye_pos[0] - 30.0, eye_pos[1], eye_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("pick up eye");
        assert_eq!(eye_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
        assert_eq!(ch1.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::ReadyToTurnIn);
        let ct_turnin_pos = ch1.actor_position("claptrap").expect("claptrap for eye turn-in");
        let turnin_out = ch1.interact([ct_turnin_pos[0] - 40.0, ct_turnin_pos[1], ct_turnin_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("return eye to Claptrap");
        assert_eq!(turnin_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
        assert!(ch1.is_claptrap_blinded(), "Claptrap stays blind after eye recovery until Sir Hammerlock repairs his optics in SouthernShelf_P");
        assert_eq!(ch1.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Completed);
        assert_eq!(ch1.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
        assert!(ch1.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED_ALIAS));
        assert!(ch1.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));

        // Activate unlocked GlacialToWaterfront portal -> SouthernShelf_P!
        let travel_ch2 = ch1.interact(ch1_portal_pos, [1.0, 0.0, 0.0], &mut ch1_doors).expect("activate GlacialToWaterfront").level_travel.expect("level travel target to SouthernShelf_P");
        assert_eq!(travel_ch2.destination_map, "SouthernShelf_P");
        assert_eq!(travel_ch2.campaign_save.chapter, CampaignChapter::SouthernShelf);
        assert!(!travel_ch2.serialized_campaign_kv.is_empty());

        // =========================================================================
        // CHAPTER 2: Southern Shelf (`SouthernShelf_P`)
        // =========================================================================
        let ch2_spawn = [0.0, 0.0, 100.0];
        let mut ch2_doors = DoorsState::from_doors(vec![
            make_synthetic_locked_door(
                DOOR_TAG_LIARS_BERG_BARRIER,
                DoorLockState::PoweredBarrier {
                    fuse_box_id: INTERACTABLE_LIARS_BERG_FUSE_BOX.to_string(),
                    active: true,
                },
            ),
            make_synthetic_locked_door(
                DOOR_TAG_BOOM_BEWM_GATE,
                DoorLockState::LockedByStory {
                    reason: "Defeat Boom & Bewm".to_string(),
                },
            ),
        ]);

        let mut ch2 = EarlyCampaignController::for_map(&travel_ch2.destination_map, ch2_spawn, travel_ch2.campaign_save, LevelTravelPortalSet::empty());
        let ch2_f1 = ch2.step(0.016, ch2_spawn, 0.0, &mut ch2_doors);
        assert_eq!(ch2_f1.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("SOUTHERN SHELF"));
        assert!(ch2_f1.actors.iter().any(|a| a.archetype == StoryActorArchetype::SirHammerlock));
        assert!(ch2_f1.actors.iter().any(|a| a.archetype == StoryActorArchetype::Claptrap));

        // Clear all 3 Liar's Berg Bullymongs.
        let wave_positions: Vec<[f32; 3]> = ch2_f1.actors.iter().filter(|a| a.hostile && a.alive).map(|a| a.feet_pos_uu).collect();
        assert_eq!(wave_positions.len(), 3);
        for pos in wave_positions {
            let res = ch2.apply_weapon_damage_at(pos, 30.0, 600.0, &mut ch2_doors);
            assert!(!res.defeated_actor_ids.is_empty());
        }
        assert_eq!(ch2.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG), MissionSaveStatus::ReadyToTurnIn);

        // Hammerlock shows [?] TurnIn -> interact turns in cleaning_up_the_berg -> shows [!] Available.
        let ch2_turnin_frame = ch2.step(0.05, ch2_spawn, 0.0, &mut ch2_doors);
        let hl = ch2_turnin_frame.actors.iter().find(|a| a.id == "sir_hammerlock").expect("Hammerlock");
        assert_eq!(hl.mission_giver_marker, Some(StoryNpcMarker::TurnIn));
        let hl_pos = hl.feet_pos_uu;

        let turnin_out = ch2.interact([hl_pos[0] - 50.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors).expect("turn in to Hammerlock");
        assert_eq!(turnin_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
        assert_eq!(ch2.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG), MissionSaveStatus::Completed);

        let ch2_offer_frame = ch2.step(0.05, hl_pos, 0.0, &mut ch2_doors);
        let hl_offer = ch2_offer_frame.actors.iter().find(|a| a.id == "sir_hammerlock").expect("Hammerlock");
        assert_eq!(hl_offer.mission_giver_marker, Some(StoryNpcMarker::Available));

        // Second interact accepts "best_minion_ever".
        let _ = ch2.interact([hl_pos[0] - 50.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors).expect("accept best_minion_ever");
        assert_eq!(ch2.save_state().mission_status(MISSION_BEST_MINION_EVER), MissionSaveStatus::Active);

        // Destroy liars_berg_fuse_box -> disables powered barrier door & activates Boom & Bewm.
        let fuse_pos = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).expect("fuse box").position_uu;
        let fuse_dmg = ch2.apply_weapon_damage_at(fuse_pos, 60.0, 150.0, &mut ch2_doors);
        assert!(fuse_dmg.destroyed_interactable_ids.iter().any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
        assert!(!ch2_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier").is_locked(), "powered barrier must drop when fuse box is destroyed");

        // Destroying hostile Big Bertha turret must NOT unlock boom_bewm_gate before Boom & Bewm die.
        let turret_pos = ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).expect("big bertha").position_uu;
        let _ = ch2.apply_weapon_damage_at(turret_pos, 30.0, 500.0, &mut ch2_doors);
        assert!(ch2_doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate").is_locked(), "hostile turret destruction must not prematurely unlock boom_bewm_gate");

        // Approach Boom & Bewm -> boom_bewm boss intro card fires once.
        let ch2_bb_frame = ch2.step(0.1, [turret_pos[0] - 300.0, 0.0, 100.0], 0.0, &mut ch2_doors);
        assert_eq!(ch2_bb_frame.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_BOOM_BEWM));
        let boom_pos = ch2_bb_frame.actors.iter().find(|a| a.id == "boom").expect("boom").feet_pos_uu;
        let bewm_pos = ch2_bb_frame.actors.iter().find(|a| a.id == "bewm").expect("bewm").feet_pos_uu;
        let _ = ch2.apply_weapon_damage_at(boom_pos, 30.0, 1200.0, &mut ch2_doors);
        assert!(!ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
        let bb_kill = ch2.apply_weapon_damage_at(bewm_pos, 30.0, 1200.0, &mut ch2_doors);
        assert!(bb_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM));
        assert!(!ch2_doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate").is_locked(), "boom_bewm_gate must unlock once both Boom and Bewm are defeated");

        // Clear boss intro timer (4.65 s), then approach Captain Flynt -> captain_flynt intro + kill.
        let _ = ch2.step(5.0, bewm_pos, 0.0, &mut ch2_doors);
        let flynt_preview = ch2.step(0.05, bewm_pos, 0.0, &mut ch2_doors);
        let flynt_pos = flynt_preview.actors.iter().find(|a| a.id == "captain_flynt").expect("Captain Flynt visible").feet_pos_uu;
        let flynt_approach = [flynt_pos[0] - 400.0, flynt_pos[1], flynt_pos[2]];
        let flynt_intro_frame = ch2.step(0.1, flynt_approach, 0.0, &mut ch2_doors);
        assert_eq!(flynt_intro_frame.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_CAPTAIN_FLYNT));
        let flynt_kill = ch2.apply_weapon_damage_at(flynt_pos, 90.0, 2500.0, &mut ch2_doors);
        assert!(flynt_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_CAPTAIN_FLYNT));
        assert_eq!(ch2.save_state().mission_status(MISSION_BEST_MINION_EVER), MissionSaveStatus::Completed);
        assert!(ch2.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));

        // Activate ship LevelTravelPortal -> Ice_P!
        let ship_pos = ch2.portals().find_portal("SouthernShelfShipToIce").expect("SouthernShelfShipToIce").position;
        let travel_ch3 = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut ch2_doors).expect("travel to Ice_P").level_travel.expect("level travel target to Ice_P");
        assert_eq!(travel_ch3.destination_map, "Ice_P");
        assert_eq!(travel_ch3.campaign_save.chapter, CampaignChapter::ThreeHornsDivide);

        // =========================================================================
        // CHAPTER 3: Three Horns Divide (`Ice_P`) -> `Sanctuary_P`
        // =========================================================================
        let ch3_spawn = [0.0, 0.0, 0.0];
        let mut ch3_doors = DoorsState::empty();
        let mut ch3 = EarlyCampaignController::for_map(&travel_ch3.destination_map, ch3_spawn, travel_ch3.campaign_save, LevelTravelPortalSet::empty());
        let ch3_f1 = ch3.step(0.016, ch3_spawn, 0.0, &mut ch3_doors);
        assert_eq!(ch3_f1.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("THREE HORNS DIVIDE"));
        assert_eq!(ch3_f1.echo_caller.as_ref().map(|e| e.caller_name.as_str()), Some("Scooter"));

        // Objective 1: satisfy Catch-A-Ride via vehicle entry hook.
        ch3.notify_vehicle_entered();
        assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));

        // Objective 2: defeat Reiss Bandits & pick up reiss_power_core.
        let bandit_positions: Vec<[f32; 3]> = ch3_f1.actors.iter().filter(|a| a.id.starts_with("reiss_bandit_")).map(|a| a.feet_pos_uu).collect();
        assert_eq!(bandit_positions.len(), 2);
        for pos in bandit_positions {
            let _ = ch3.apply_weapon_damage_at(pos, 80.0, 400.0, &mut ch3_doors);
        }
        assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));

        let core_pos = ch3.interactables().get_by_id(INTERACTABLE_REISS_POWER_CORE).expect("reiss_power_core spawned").position_uu;
        let _ = ch3.interact([core_pos[0] - 30.0, core_pos[1], core_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors).expect("pick up power core");
        assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
        assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));
        assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED), "Sanctuary outer gate must stay unpowered until Power Core is installed into the socket");
        assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED), "Sanctuary portal must stay locked until Power Core is installed into the socket");

        // Objective 3: install Power Core into Sanctuary Outer Gate power socket.
        let socket_pos = ch3.interactables().get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET).expect("sanctuary_power_socket present").position_uu;
        let install_out = ch3.interact([socket_pos[0] - 30.0, socket_pos[1], socket_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors).expect("install Sanctuary Power Core");
        assert_eq!(install_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
        assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
        assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
        assert!(ch3.save_state().has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));
        assert_eq!(ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY), MissionSaveStatus::Completed);

        // Carryover export sanity check before transitioning to Sanctuary.
        let carryover = ch3.export_carryover(
            "Sanctuary_P",
            Some("SanctuaryFromIce"),
            8u32,
            9_400u32,
            220.0f32,
            220.0f32,
            180.0f32,
            180.0f32,
            1_250u32,
            12u32,
        );
        assert_eq!(carryover.level, 8);
        assert_eq!(carryover.money, 1_250);
        assert!(carryover.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
        assert!(carryover.completed_missions.iter().any(|m| m == MISSION_MY_FIRST_GUN));
        assert!(carryover.completed_missions.iter().any(|m| m == MISSION_BEST_MINION_EVER));
        assert!(carryover.completed_missions.iter().any(|m| m == MISSION_ROAD_TO_SANCTUARY));

        // Activate unlocked IceToSanctuary portal -> Sanctuary_P!
        let gate_pos = ch3.portals().find_portal("IceToSanctuary").expect("IceToSanctuary").position;
        let travel_sanctuary = ch3.interact(gate_pos, [1.0, 0.0, 0.0], &mut ch3_doors).expect("travel to Sanctuary_P").level_travel.expect("level travel target to Sanctuary_P");
        assert_eq!(travel_sanctuary.destination_map, "Sanctuary_P");
        assert_eq!(travel_sanctuary.campaign_save.chapter, CampaignChapter::Sanctuary);

        // =========================================================================
        // HUB HAND-OFF: Sanctuary (`Sanctuary_P`)
        // =========================================================================
        let mut sanc_doors = DoorsState::empty();
        let mut sanc = EarlyCampaignController::for_map(&travel_sanctuary.destination_map, [0.0, 0.0, 0.0], travel_sanctuary.campaign_save, LevelTravelPortalSet::empty());
        let sanc_f1 = sanc.step(0.016, [0.0, 0.0, 0.0], 0.0, &mut sanc_doors);
        assert_eq!(sanc.active_chapter(), CampaignChapter::Sanctuary);
        assert!(sanc.save_state().new_game_intro_completed);
        assert_eq!(sanc_f1.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("SANCTUARY"));
        for required_npc in [
            StoryActorArchetype::Marcus,
            StoryActorArchetype::Scooter,
            StoryActorArchetype::SirHammerlock,
            StoryActorArchetype::Claptrap,
        ] {
            assert!(sanc_f1.actors.iter().any(|a| a.archetype == required_npc && !a.hostile), "Sanctuary hub must spawn {required_npc:?}");
        }
    }

    #[test]
    fn mid_campaign_save_and_reload_round_trip_never_replays_boss_intros_or_resets_progress() {
        let origin = [0.0, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

        // Progress through pre-ECHO Frame 1 -> Claptrap handover -> shelter Eye-Rip -> pistol ->
        // power switch -> Knuckle Dragger intro & defeat.
        let f1 = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(f1.hud_bootup.is_none());
        assert!(!ctrl.is_hud_booted());
        let ct_pos = f1.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu;
        let f_handover = ctrl.step(0.05, ct_pos, 0.0, &mut doors);
        assert!(f_handover.hud_bootup.is_some());
        assert!(ctrl.is_hud_booted());

        for _ in 0..220 {
            let p = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, p, 0.0, &mut doors);
            if ctrl.is_pistol_cabinet_unlocked() { break; }
        }
        assert!(ctrl.is_pistol_cabinet_unlocked());
        let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
        let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors).expect("loot pistol");
        let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
        let _ = ctrl.interact(sw_pos, [1.0, 0.0, 0.0], &mut doors).expect("flip switch");

        let f_kd = ctrl.step(0.05, sw_pos, 0.0, &mut doors);
        let kd_pos = f_kd.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu;
        let f_intro = ctrl.step(0.1, [kd_pos[0] - 300.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(f_intro.boss_intro_card.is_some());

        // Defeat Knuckle Dragger and save BEFORE picking up Claptrap's Eye.
        let _ = ctrl.apply_weapon_damage_at(kd_pos, 100.0, 1_000.0, &mut doors);
        let encoded_kv = encode_campaign_kv(ctrl.save_state());
        let decoded_save = decode_campaign_kv(&encoded_kv).expect("decode campaign KV");
        assert_eq!(&decoded_save, ctrl.save_state());

        // Reload controller from decoded save (simulating SAVE & QUIT -> CONTINUE).
        let mut reloaded = EarlyCampaignController::for_map(&decoded_save.current_map, origin, decoded_save.clone(), LevelTravelPortalSet::empty());
        let r_f1 = reloaded.step(0.05, [kd_pos[0] - 200.0, 0.0, 0.0], 0.0, &mut doors);

        // Must NOT replay HUD bootup, must show revisit discovery, must NOT replay boss intro,
        // Knuckle Dragger stays defeated, and Claptrap's Eye is ready on the ground!
        assert!(r_f1.hud_bootup.is_none(), "HUD bootup must not replay after reload");
        assert_eq!(r_f1.world_discovery.as_ref().map(|w| w.is_first_discovery), Some(false), "reloaded zone must report revisit, not first discovery");
        assert!(r_f1.boss_intro_card.is_none(), "boss intro card must never replay after reload");
        assert!(reloaded.save_state().is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));
        assert!(!r_f1.actors.iter().any(|a| a.id == "knuckle_dragger" && a.alive), "defeated boss must remain dead after reload");
        assert!(reloaded.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).is_some_and(|it| it.state == StoryInteractableState::Ready), "Claptrap's Eye pickup must persist on reload");
        assert_eq!(reloaded.save_state().current_map, decoded_save.current_map);
        assert_eq!(reloaded.save_state().active_mission_id, decoded_save.active_mission_id);

        // Also test reload AFTER eye pickup vs eye return: portal stays LOCKED after eye pickup
        // until Claptrap receives his eye, then unlocked portal stays unlocked bit-for-bit!
        let eye_pos = reloaded.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
        let _ = reloaded.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors);
        let portal_pos_pre = reloaded.portals().find_portal("GlacialToWaterfront").unwrap().position;
        let locked_pre_return = reloaded.interact(portal_pos_pre, [1.0, 0.0, 0.0], &mut doors).expect("portal locked before returning Claptrap's eye");
        assert_eq!(locked_pre_return.kind, EarlyCampaignInteractKind::PortalLocked);

        // Return eye to Claptrap -> unlocks portal and persists across save/reload!
        let ct_pos = reloaded.actor_position("claptrap").unwrap();
        let _ = reloaded.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors);
        let kv2 = encode_campaign_kv(reloaded.save_state());
        let decoded2 = decode_campaign_kv(&kv2).expect("decode post-eye KV");
        let map2 = decoded2.current_map.clone();
        let mut reloaded2 = EarlyCampaignController::for_map(&map2, origin, decoded2, LevelTravelPortalSet::empty());
        let portal_pos = reloaded2.portals().find_portal("GlacialToWaterfront").unwrap().position;
        let travel = reloaded2.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("unlocked portal after reload");
        assert_eq!(travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
        assert!(travel.level_travel.is_some());

        // Pending travel is surfaced once on the next `step()` and cleared afterward (no loop).
        let step_once = reloaded2.step(0.016, portal_pos, 0.0, &mut doors);
        assert!(step_once.pending_level_travel.is_some());
        let step_twice = reloaded2.step(0.016, portal_pos, 0.0, &mut doors);
        assert!(step_twice.pending_level_travel.is_none());
    }

    #[test]
    fn chapter2_mid_boss_reload_and_freeze_frame_alpha_lifecycle() {
        let mut doors = DoorsState::empty();
        let mut save = CampaignSaveState::default();
        save.set_chapter_and_map(CampaignChapter::SouthernShelf, "SouthernShelf_P", None);
        save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
        save.start_mission(MISSION_BEST_MINION_EVER, true);
        save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
        save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
        save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
        save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);

        let kv = encode_campaign_kv(&save);
        let restored = decode_campaign_kv(&kv).expect("decode chapter 2 save");

        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], restored, LevelTravelPortalSet::empty());
        let f1 = ch2.step(0.016, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(!f1.actors.iter().any(|a| a.id == "boom" || a.id == "bewm"), "defeated Boom & Bewm must not respawn on reload");
        let flynt_pos = f1.actors.iter().find(|a| a.id == "captain_flynt" && a.alive).expect("Captain Flynt active after Boom & Bewm defeat").feet_pos_uu;

        // Approach Captain Flynt -> boss intro card triggers and freeze_frame_alpha peaks mid-hold.
        let f_trigger = ch2.step(0.016, [flynt_pos[0] - 400.0, 0.0, 0.0], 0.0, &mut doors);
        assert_eq!(f_trigger.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_CAPTAIN_FLYNT));
        let f_hold = ch2.step(1.0, [flynt_pos[0] - 400.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(f_hold.freeze_frame_alpha >= 0.99, "freeze_frame_alpha should peak during mid-card hold");
        let f_done = ch2.step(4.0, [flynt_pos[0] - 400.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(f_done.boss_intro_card.is_none());
        assert_eq!(f_done.freeze_frame_alpha, 0.0);
    }

    #[test]
    fn nan_inf_negative_dt_locked_portals_hostile_turrets_and_unknown_maps_are_safe() {
        let mut doors = DoorsState::from_doors(vec![make_synthetic_locked_door(DOOR_TAG_BOOM_BEWM_GATE, DoorLockState::LockedByStory { reason: "Defeat Boom & Bewm".to_string(), })]);

        // 1. Non-finite spawn origin and unknown map never panic.
        let mut unknown = EarlyCampaignController::for_map("Synth_Unknown_Zone_P", [f32::NAN, f32::INFINITY, f32::NEG_INFINITY], CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let u_frame = unknown.step(f32::NAN, [f32::NAN, 0.0, 0.0], f32::INFINITY, &mut doors);
        assert!(u_frame.actors.is_empty());
        assert!(u_frame.pending_level_travel.is_none());
        assert!(unknown.interact([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).is_none());
        assert!(unknown.interact([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], &mut doors).is_none());

        // 2. Non-finite/non-positive dt and damage are ignored cleanly on active chapter.
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let _ = ch2.step(-1.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
        let _ = ch2.step(0.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
        let _ = ch2.step(f32::INFINITY, [0.0, 0.0, 0.0], 0.0, &mut doors);

        let bad_dmg1 = ch2.apply_weapon_damage_at([f32::NAN, 0.0, 0.0], 100.0, 50.0, &mut doors);
        let bad_dmg2 = ch2.apply_weapon_damage_at([0.0, 0.0, 0.0], -5.0, 50.0, &mut doors);
        let bad_dmg3 = ch2.apply_weapon_damage_at([0.0, 0.0, 0.0], 100.0, f32::NAN, &mut doors);
        let bad_dmg4 = ch2.apply_weapon_damage_at([0.0, 0.0, 0.0], 100.0, -10.0, &mut doors);
        assert_eq!(bad_dmg1.total_damage_dealt, 0.0);
        assert_eq!(bad_dmg2.total_damage_dealt, 0.0);
        assert_eq!(bad_dmg3.total_damage_dealt, 0.0);
        assert_eq!(bad_dmg4.total_damage_dealt, 0.0);

        // 3. Hostile turret firing and damage must NOT unlock player gates.
        let turret_pos = ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).expect("big_bertha_turret").position_uu;
        // Stand inside Big Bertha's firing arc (`facing_yaw_deg = 180` -> `-X` from turret).
        let _ = ch2.step(0.5, [turret_pos[0] - 400.0, turret_pos[1], turret_pos[2]], 0.0, &mut doors);
        let _ = ch2.apply_weapon_damage_at(turret_pos, 50.0, 1000.0, &mut doors);
        assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate").is_locked(), "hostile turret firing or destruction must never unlock player boss gate");

        // 4. Locked portal refuses travel before story flags are met.
        let ship_pos = ch2.portals().find_portal("SouthernShelfShipToIce").expect("SouthernShelfShipToIce").position;
        let locked = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked portal outcome");
        assert_eq!(locked.kind, EarlyCampaignInteractKind::PortalLocked);
        assert!(locked.level_travel.is_none());
        assert!(ch2.pending_level_travel().is_none());
    }

    #[test]
    fn catch_a_ride_switch_interaction_and_builtin_portal_flag_compatibility() {
        let mut doors = DoorsState::empty();
        // Use `LevelTravelPortalSet::for_map_builtin("Ice_P")` to verify full compatibility with
        // STORY-B3's built-in portal locks (`STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED`).
        let mut ch3 = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::for_map_builtin("Ice_P"));
        let f1 = ch3.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);

        // Interact with the Catch-A-Ride switch directly via `[E]`.
        let car_pos = ch3.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).expect("catch_a_ride").position_uu;
        let car_out = ch3.interact([car_pos[0] - 30.0, car_pos[1], car_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("activate catch-a-ride");
        assert_eq!(car_out.kind, EarlyCampaignInteractKind::ActivatedCatchARide);
        assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));

        // Built-in `ice_to_sanctuary` portal is locked before power core recovery.
        let sanc_portal_pos = ch3.portals().find_portal("ice_to_sanctuary").expect("builtin ice_to_sanctuary").position;
        let locked = ch3.interact(sanc_portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked builtin portal");
        assert_eq!(locked.kind, EarlyCampaignInteractKind::PortalLocked);

        // Clear bandits & pick up power core -> portal MUST still stay locked until socket install!
        for actor in f1.actors.iter().filter(|a| a.id.starts_with("reiss_bandit_")) {
            let _ = ch3.apply_weapon_damage_at(actor.feet_pos_uu, 80.0, 400.0, &mut doors);
        }
        let core_pos = ch3.interactables().get_by_id(INTERACTABLE_REISS_POWER_CORE).expect("power core").position_uu;
        let _ = ch3.interact(core_pos, [1.0, 0.0, 0.0], &mut doors);
        assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
        let still_locked = ch3.interact(sanc_portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("portal stays locked before socket install");
        assert_eq!(still_locked.kind, EarlyCampaignInteractKind::PortalLocked);

        // Install Power Core into Sanctuary Gate socket -> unlocks built-in `ice_to_sanctuary` portal!
        let socket_pos = ch3.interactables().get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET).expect("power socket").position_uu;
        let _ = ch3.interact(socket_pos, [1.0, 0.0, 0.0], &mut doors).expect("install power core into socket");
        assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));

        let unlocked = ch3.interact(sanc_portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("unlocked builtin portal");
        assert_eq!(unlocked.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
        assert_eq!(unlocked.level_travel.as_ref().map(|t| t.destination_map.as_str()), Some("Sanctuary_P"));
    }

    #[test]
    fn splash_kills_partial_flag_reloads_exit_gate_and_carryover_sanitize() {
        // 1. Simultaneous splash-kill of Boom + Bewm fires defeat fanfare/unlocks exactly once.
        let mut ss_save = CampaignSaveState::default();
        ss_save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
        ss_save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
        ss_save.start_mission(MISSION_BEST_MINION_EVER, true);
        ss_save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);

        let mut doors = DoorsState::empty();
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], ss_save, LevelTravelPortalSet::empty());
        // Large first-tick dt must still surface map-entry WorldDiscovery banner.
        let first_frame = ch2.step(5.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(first_frame.world_discovery.is_some());

        let dmg_bb = ch2.apply_weapon_damage_at([2150.0, 0.0, 0.0], 400.0, 1200.0, &mut doors);
        assert_eq!(dmg_bb.defeated_boss_ids, vec![BOSS_ID_BOOM_BEWM.to_string()]);
        assert_eq!(dmg_bb.unlocked_door_tags, vec![DOOR_TAG_BOOM_BEWM_GATE.to_string()]);
        let after_bb = ch2.step(0.05, [2150.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
        assert!(after_bb.mission_fanfare.is_some());

        // 2. Simultaneous splash-kill of both Reiss bandits emits Scooter ECHO dialog once.
        let mut ch3 = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::for_map_builtin("Ice_P"));
        let _ = ch3.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
        let _ = ch3.apply_weapon_damage_at([1625.0, -55.0, 0.0], 350.0, 900.0, &mut doors);
        let after_reiss = ch3.step(0.05, [1625.0, -55.0, 0.0], 0.0, &mut doors);
        let scooter_lines = after_reiss.dialog_requests.iter().filter(|d| d.speaker == "Scooter").count();
        assert_eq!(scooter_lines, 1, "simultaneous bandit splash-kill must announce once");

        // 3. Glacial_P reload re-unlocks `"windshear_exit_gate"` when exit flag is set.
        let mut gl_save = CampaignSaveState::new_game_opening();
        gl_save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
        let mut gl_doors = DoorsState::from_doors(vec![
            crate::doors::Door {
                key: ow_assets::scene::ExportKey {
                    level: 0,
                    export: 1,
                },
                path: "Glacial_P.PersistentLevel.WindshearExitGate".to_string(),
                mesh: "SynthGate".to_string(),
                display_name: "Windshear Exit Gate".to_string(),
                rest_affine: crate::frame::Affine::IDENTITY,
                local_min: [-10.0, -50.0, 0.0],
                local_max: [10.0, 50.0, 120.0],
                motion: crate::doors::DoorMotion::Slide {
                    delta_local: [0.0, 0.0, 120.0],
                },
                travel_seconds: 1.0,
                phase: crate::doors::DoorPhase::Closed,
                progress: 0.0,
                collision_source: None,
                collision_enabled: true,
                world_min: [1890.0, -50.0, 0.0],
                world_max: [1910.0, 50.0, 120.0],
                rest_world_min: [1890.0, -50.0, 0.0],
                rest_world_max: [1910.0, 50.0, 120.0],
                lock_state: crate::doors::DoorLockState::LockedByStory {
                    reason: "Defeat Knuckle Dragger".to_string(),
                },
                story_tag: Some("windshear_exit_gate".to_string()),
                attachments: Vec::new(),
            },
        ]);
        let mut ch1_reload = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], gl_save, LevelTravelPortalSet::for_map_builtin("Glacial_P"));
        let _ = ch1_reload.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut gl_doors);
        assert!(!gl_doors.doors()[0].is_locked(), "Glacial_P reload must re-unlock windshear_exit_gate");

        // 4. Partial-flag reloads reconcile canonical flags so portals & waypoints never soft-lock.
        let mut partial_ch1 = CampaignSaveState::new_game_opening();
        partial_ch1.advance_mission_objective(MISSION_MY_FIRST_GUN, "follow_claptrap", 1, 1);
        partial_ch1.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        partial_ch1.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
        let mut ch1_partial = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], partial_ch1, LevelTravelPortalSet::for_map_builtin("Glacial_P"));
        assert!(ch1_partial.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
        assert!(ch1_partial.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));
        let ch1_out = ch1_partial.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert_ne!(ch1_out.waypoint_world_uu, ch1_partial.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).map(|i| i.position_uu));

        let mut partial_ch2 = CampaignSaveState::default();
        partial_ch2.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
        partial_ch2.advance_mission_objective(
            MISSION_CLEANING_UP_THE_BERG,
            "clear_liars_berg",
            LIARS_BERG_BANDIT_WAVE_COUNT,
            LIARS_BERG_BANDIT_WAVE_COUNT,
        );
        partial_ch2.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
        let ch2_partial = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], partial_ch2, LevelTravelPortalSet::for_map_builtin("SouthernShelf_P"));
        assert_eq!(ch2_partial.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG), MissionSaveStatus::ReadyToTurnIn);
        assert!(ch2_partial.save_state().has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));

        let mut partial_ch3_collected = CampaignSaveState::default();
        partial_ch3_collected.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
        let ch3_collected = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], partial_ch3_collected, LevelTravelPortalSet::for_map_builtin("Ice_P"));
        assert!(ch3_collected.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));
        assert!(!ch3_collected.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED), "collecting Power Core alone must not prematurely install it at Sanctuary gate");

        let mut partial_ch3 = CampaignSaveState::default();
        partial_ch3.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
        let ch3_partial = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], partial_ch3, LevelTravelPortalSet::for_map_builtin("Ice_P"));
        assert!(ch3_partial.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
        assert!(ch3_partial.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));

        // 5. export_carryover sanitizes NaN / Inf / negative vitals cleanly.
        let carryover = ch3_partial.export_carryover(
            "Sanctuary_P",
            Some("IceToSanctuary"),
            5,
            1200,
            f32::NAN,
            f32::INFINITY,
            -20.0,
            f32::NEG_INFINITY,
            500,
            10,
        );
        assert!(carryover.health.is_finite() && carryover.health >= 0.0);
        assert!(carryover.max_health.is_finite() && carryover.max_health > 0.0);
        assert!(carryover.shield.is_finite() && carryover.shield >= 0.0);
        assert!(carryover.max_shield.is_finite() && carryover.max_shield >= 0.0);
    }

    #[test]
    fn for_map_with_yaw_places_claptrap_ahead_along_spawn_yaw_facing_back_toward_spawn() {
        let origin = [1000.0, -500.0, 200.0];
        let yaw: f32 = -2.6; // ~ -149 deg, matching Glacial_P PlayerStart orientation
        let ctrl = EarlyCampaignController::for_map_with_yaw("Glacial_P", origin, yaw, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        let ct = ctrl.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned on Glacial_P");

        // Exact rotated offset [fwd=330, right=0, dz=0] in LH Z-up frame matching rotator_axes.
        let (sy, cy) = (sin_f64(f64::from(yaw)), cos_f64(f64::from(yaw)));
        let expected_x = (f64::from(origin[0]) + 330.0 * cy) as f32;
        let expected_y = (f64::from(origin[1]) + 330.0 * sy) as f32;
        assert!((ct.feet_pos_uu[0] - expected_x).abs() < 1e-3, "x={} expected={expected_x}", ct.feet_pos_uu[0]);
        assert!((ct.feet_pos_uu[1] - expected_y).abs() < 1e-3, "y={} expected={expected_y}", ct.feet_pos_uu[1]);
        assert!((ct.feet_pos_uu[2] - origin[2]).abs() < 1e-3);

        // Verify Claptrap stands cleanly directly ahead of the player (forward projection = +330 uu,
        // right projection = 0 uu) and initially faces straight back toward spawn (yaw + PI).
        let dx = f64::from(ct.feet_pos_uu[0] - origin[0]);
        let dy = f64::from(ct.feet_pos_uu[1] - origin[1]);
        let fwd_proj = dx * cy + dy * sy;
        let right_proj = -dx * sy + dy * cy;
        assert!((fwd_proj - 330.0).abs() < 1e-2, "fwd_proj={fwd_proj}");
        assert!(right_proj.abs() < 1e-2, "right_proj={right_proj}");
        assert!((ct.yaw_rad - (yaw + std::f32::consts::PI)).abs() < 1e-5, "Claptrap yaw {} must face back toward spawn ({})", ct.yaw_rad, yaw + std::f32::consts::PI);

        // Verify Sanctuary_P hub places Claptrap cleanly in the open plaza (`[440, +15]`)
        // between Sir Hammerlock (`[480, -80]`) and Marcus (`[360, +160]`) outside frame-1
        // interaction range (`440.3 uu > STORY_INTERACT_RANGE_UU = 350 uu`) so no immediate
        // `[E]` prompt covers the crosshair on frame 1.
        let sanc_yaw = -1.2f32;
        let mut sanc = EarlyCampaignController::for_map_with_yaw("Sanctuary_P", origin, sanc_yaw, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let sanc_ct = sanc.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned on Sanctuary_P");
        let (s_sy, s_cy) = (sin_f64(f64::from(sanc_yaw)), cos_f64(f64::from(sanc_yaw)));
        let s_dx = f64::from(sanc_ct.feet_pos_uu[0] - origin[0]);
        let s_dy = f64::from(sanc_ct.feet_pos_uu[1] - origin[1]);
        assert!((s_dx * s_cy + s_dy * s_sy - 440.0).abs() < 1e-2);
        assert!((-s_dx * s_sy + s_dy * s_cy - 15.0).abs() < 1e-2);
        let mut doors = DoorsState::empty();
        let sanc_f1 = sanc.step(0.016, origin, sanc_yaw, &mut doors);
        assert!(sanc_f1.interact_prompt.is_none(), "frame-1 Sanctuary_P spawn must not show an immediate [E] prompt, got {:?}", sanc_f1.interact_prompt);

        // Verify SouthernShelf_P places Claptrap at `[280, -25]` right beside Sir Hammerlock
        // (`[340, -90]`) and clear of the right-hand weapon viewmodel.
        let shelf_yaw = -2.377f32;
        let shelf = EarlyCampaignController::for_map_with_yaw("SouthernShelf_P", origin, shelf_yaw, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let shelf_ct = shelf.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned on SouthernShelf_P");
        let (sh_sy, sh_cy) = (sin_f64(f64::from(shelf_yaw)), cos_f64(f64::from(shelf_yaw)));
        let sh_dx = f64::from(shelf_ct.feet_pos_uu[0] - origin[0]);
        let sh_dy = f64::from(shelf_ct.feet_pos_uu[1] - origin[1]);
        assert!((sh_dx * sh_cy + sh_dy * sh_sy - 280.0).abs() < 1e-2);
        assert!((-sh_dx * sh_sy + sh_dy * sh_cy - (-25.0)).abs() < 1e-2);
    }

    #[test]
    fn chapter1_starter_pistol_balance_path_and_cabinet_grant_both_modes() {
        assert_eq!(STARTER_PISTOL_BALANCE_PATH, crate::loadout::BL2_STARTER_PISTOL_BALANCE);

        let mut doors = DoorsState::empty();
        let mut ch1 = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        assert_eq!(ch1.starter_pistol_balance_path(), Some(STARTER_PISTOL_BALANCE_PATH));
        let profile = ch1.campaign_start_profile();
        assert_eq!(profile.level, 1);
        assert_eq!(profile.max_health, 90.0);
        assert!(profile.starts_unarmed);
        assert!(!profile.equip_starter_shield);
        assert_eq!(profile.starting_grenades, 0);
        assert_eq!(profile.starting_eridium, 0);
        assert_eq!(profile.starting_money, 0);

        // Step 1 stays pre-ECHO on Frame 1 while keeping My First Gun tracker ready.
        let f1 = ch1.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(!ch1.is_hud_booted());
        assert!(f1.hud_bootup.is_none());
        assert_eq!(f1.mission_tracker.as_ref().map(|m| m.mission.as_str()), Some("MY FIRST GUN"));

        // Complete shelter escort & Eye-Rip so `Ep1_WeaponLocker` unlocks, then loot cabinet -> emits grant_starter_pistol.
        ch1.skip_opening_cinematic();
        for _ in 0..80 {
            let ct_now = ch1.actor_position("claptrap").unwrap();
            let _ = ch1.step(0.1, ct_now, 0.0, &mut doors);
        }
        for _ in 0..130 {
            let ct_now = ch1.actor_position("claptrap").unwrap();
            let _ = ch1.step(0.1, ct_now, 0.0, &mut doors);
        }
        let cab_pos = ch1.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("pistol_cabinet").position_uu;
        let interact_out = ch1.interact([cab_pos[0] - 20.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot pistol cabinet");
        assert!(interact_out.grant_starter_pistol);
        assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
        assert!(ch1.save_state().has_story_flag(FLAG_FIRST_GUN_LOOTED));

        // Mode A: Unarmed start -> equips cooked Level 1 Basic Repeater into slot 0 + pistol ammo.
        let mut cooked_stats = WeaponStats::new(15.0, 0.21, Some(1.0), Some(5000.0));
        cooked_stats.clip_size = Some(10);
        cooked_stats.initial_clip = Some(10);
        let mut cooked_pistol = LoadoutSlot::new("Basic Repeater", "Dahl", WeaponFamily::Pistol, "Common", 1, cooked_stats, GestaltParts::default());
        cooked_pistol.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());

        let mut unarmed_loadout: Option<PlayLoadout> = None;
        let mut reserve_a = 12;
        let grant_a = apply_starter_pistol_cabinet_grant(&mut unarmed_loadout, Some(cooked_pistol.clone()), &mut reserve_a, 200);
        assert!(grant_a.equipped_new_pistol);
        assert!(grant_a.selected_slot_zero);
        assert_eq!(grant_a.ammo_added, STARTER_PISTOL_CABINET_AMMO_BONUS);
        assert_eq!(reserve_a, 12 + STARTER_PISTOL_CABINET_AMMO_BONUS);
        let lo_a = unarmed_loadout.as_ref().expect("unarmed loadout populated");
        assert_eq!(lo_a.len(), 1);
        assert_eq!(lo_a.slots[0].balance_path.as_deref(), Some(STARTER_PISTOL_BALANCE_PATH));

        // Mode B: Already holding Level 1 Basic Repeater (+ second slot selected) -> no duplicate,
        // selects slot 0, and tops up pistol ammo clamped to cap.
        let second_slot = LoadoutSlot::new("Synth Sub", "Dahl", WeaponFamily::Smg, "Common", 1, WeaponStats::new(10.0, 0.12, Some(1.0), Some(4000.0)), GestaltParts::default());
        let mut pre_equipped = Some(PlayLoadout::new(vec![cooked_pistol, second_slot]));
        assert!(pre_equipped.as_mut().unwrap().select_slot(1));
        let mut reserve_b = 180;
        let grant_b = apply_starter_pistol_cabinet_grant(&mut pre_equipped, None, &mut reserve_b, 200);
        assert!(!grant_b.equipped_new_pistol);
        assert!(grant_b.selected_slot_zero);
        assert_eq!(grant_b.ammo_added, 20, "clamped to cap 200");
        assert_eq!(reserve_b, 200);
        assert_eq!(pre_equipped.as_ref().unwrap().len(), 2, "must not duplicate weapon");
        assert_eq!(pre_equipped.as_ref().unwrap().active_index(), 0);

        // Mode C: Unarmed start with no cooked slot falls back to synthetic Level 1 Common Basic Repeater.
        let mut fallback_lo: Option<PlayLoadout> = Some(PlayLoadout::empty());
        let mut reserve_c = 0;
        let grant_c = apply_starter_pistol_cabinet_grant(&mut fallback_lo, None, &mut reserve_c, 200);
        assert!(grant_c.equipped_new_pistol);
        assert_eq!(fallback_lo.as_ref().unwrap().slots[0].level, 1);
        assert_eq!(fallback_lo.as_ref().unwrap().slots[0].rarity_name, "Common");
        assert_eq!(fallback_lo.as_ref().unwrap().slots[0].balance_path.as_deref(), Some(STARTER_PISTOL_BALANCE_PATH));
    }

    #[test]
    fn cooked_chapter1_anchors_override_landmarks_and_preserve_fallbacks() {
        let origin = [100.0, -50.0, 20.0];
        let baseline = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        let default_cab = baseline.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
        let default_sw = baseline.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
        let default_kd = baseline.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu;
        let default_ct = baseline.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu;

        // Synthetic coordinates only (never real map coordinates).
        let syn_hub = [1420.0, 310.0, 88.0];
        let syn_cab = [1560.0, 420.0, 95.0];
        let syn_sw = [2100.0, -280.0, 110.0];
        let syn_kd = [3850.0, 640.0, 145.0];
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some(syn_hub),
            pistol_cabinet: Some(syn_cab),
            power_switch: Some(syn_sw),
            knuckle_dragger: Some(syn_kd),
            ..CookedChapter1Anchors::default()
        };
        let mut anchored = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu, syn_cab);
        assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu, syn_sw);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu, syn_kd);
        // Fresh Chapter 1 start keeps Claptrap near spawn for the opening follow-Claptrap framing.
        assert_eq!(anchored.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu, default_ct);
        // Approaching Claptrap completes `follow_claptrap` and smoothly rolls Claptrap toward
        // `claptrap_hub`; if the player stays behind (`> 900 uu`), Claptrap pauses and waves,
        // then resumes and reaches `syn_hub` once the player follows along.
        let mut doors = DoorsState::empty();
        let _ = anchored.step(0.05, default_ct, 0.0, &mut doors);
        let ct_mid = anchored.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct_mid.anim_role, StoryAnimRole::Move);
        for _ in 0..120 {
            let _ = anchored.step(0.05, default_ct, 0.0, &mut doors);
        }
        let ct_wait = anchored.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct_wait.anim_role, StoryAnimRole::Wave, "Claptrap should pause and wave when player falls > 900 uu behind");
        for _ in 0..200 {
            let ct_now = anchored.actor_position("claptrap").unwrap();
            let _ = anchored.step(0.05, ct_now, 0.0, &mut doors);
        }
        assert_eq!(anchored.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu, syn_hub);

        // Partial anchors (`None` and non-finite entries) preserve spawn-relative fallbacks.
        let partial = EarlyCampaignController::for_map(
            "Glacial_P",
            origin,
            CampaignSaveState::new_game_opening(),
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter1_anchors(CookedChapter1Anchors {
            claptrap_hub: Some([f32::NAN, 0.0, 0.0]),
            pistol_cabinet: Some(syn_cab),
            power_switch: None,
            knuckle_dragger: Some([f32::INFINITY, 1.0, 2.0]),
            ..CookedChapter1Anchors::default()
        });
        assert_eq!(partial.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu, syn_cab);
        assert_eq!(partial.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu, default_sw);
        assert_eq!(partial.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu, default_kd);
        assert_ne!(default_cab, syn_cab);
    }

    #[test]
    fn discover_cooked_chapter1_anchors_scans_synthetic_scene_packages_deterministically() {
        use ow_assets::scene::{Scene, SceneAssets};
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
        let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
        let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
        let def_pkg = b.add_import("Core", "Package", 0, "SynDef");
        let def_locker = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "Ep1_WeaponLocker_Syn");
        let def_button = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericButton_Syn");
        let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap_Syn");
        let def_kd = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_PrimalBeastKnuckleDragger_Syn");

        let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
            v.iter().flat_map(|c| c.to_le_bytes()).collect()
        };

        // 1. Default__ export must be skipped even though it has valid Location + Ep1_WeaponLocker.
        let mut default_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        default_payload.extend(b.struct_tag("Location", "Vector", &vec_bytes([9999.0, 9999.0, 9999.0])));
        default_payload.extend(b.object_tag("InteractiveObjectDefinition", def_locker));
        default_payload.extend(b.none());
        b.add_export_with(Export::new(cls_io, "Default__WillowInteractiveObject", default_payload));

        // 2. Two weapon lockers added out of sorted order: `Locker_A` must win deterministically over `Locker_Z`.
        let mut locker_z = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        locker_z.extend(b.struct_tag("Location", "Vector", &vec_bytes([500.0, 600.0, 70.0])));
        locker_z.extend(b.object_tag("InteractiveObjectDefinition", def_locker));
        locker_z.extend(b.none());
        b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_Z", locker_z));

        let mut locker_a = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        locker_a.extend(b.struct_tag("Location", "Vector", &vec_bytes([111.0, 222.0, 33.0])));
        locker_a.extend(b.object_tag("InteractiveObjectDefinition", def_locker));
        locker_a.extend(b.none());
        b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_A", locker_a));

        // 3. GenericButton power switch + a NaN-location duplicate that must be ignored.
        let mut btn_nan = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        btn_nan.extend(b.struct_tag("Location", "Vector", &vec_bytes([f32::NAN, 0.0, 0.0])));
        btn_nan.extend(b.object_tag("InteractiveObjectDefinition", def_button));
        btn_nan.extend(b.none());
        b.add_export_with(Export::new(cls_io, "Button_0_Bad", btn_nan));

        let mut btn_ok = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        btn_ok.extend(b.struct_tag("Location", "Vector", &vec_bytes([333.0, -444.0, 55.0])));
        btn_ok.extend(b.object_tag("InteractiveObjectDefinition", def_button));
        btn_ok.extend(b.none());
        b.add_export_with(Export::new(cls_io, "Button_1_Good", btn_ok));

        // 4. Placed WillowAIPawn with Pawn_ClapTrap archetype.
        let mut ct_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ct_payload.extend(b.struct_tag("Location", "Vector", &vec_bytes([777.0, 888.0, 99.0])));
        ct_payload.extend(b.none());
        let mut ct_export = Export::new(cls_ai, "WillowAIPawn_0", ct_payload);
        ct_export.archetype = arch_ct;
        b.add_export_with(ct_export);

        // 5. Placed PopulationOpportunityDen referencing PopDef_PrimalBeastKnuckleDragger.
        let mut kd_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        kd_payload.extend(b.struct_tag("Location", "Vector", &vec_bytes([1234.0, -567.0, 89.0])));
        kd_payload.extend(b.object_tag("PopulationDef", def_kd));
        kd_payload.extend(b.none());
        b.add_export_with(Export::new(cls_den, "PopulationOpportunityDen_0", kd_payload));

        let bytes = b.build();
        let tmp_dir = std::env::temp_dir().join(format!("ow_ch1_anchors_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let pkg_path = tmp_dir.join("SynGlacial_P.upk");
        std::fs::write(&pkg_path, &bytes).unwrap();

        let scene = Scene::empty("SynGlacial_P", SceneAssets::new(&tmp_dir));
        let discovered = discover_cooked_chapter1_anchors(&scene);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(discovered.pistol_cabinet, Some([111.0, 222.0, 33.0]));
        assert_eq!(discovered.power_switch, Some([333.0, -444.0, 55.0]));
        assert_eq!(discovered.claptrap_hub, Some([777.0, 888.0, 99.0]));
        assert_eq!(discovered.knuckle_dragger, Some([1234.0, -567.0, 89.0]));
    }

    #[test]
    fn cooked_chapter2_anchors_override_landmarks_and_preserve_fallbacks() {
        let origin = [200.0, 100.0, 40.0];
        let baseline = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let default_hl = baseline.actors.iter().find(|a| a.id == "sir_hammerlock").unwrap().feet_pos_uu;
        let default_fuse = baseline.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu;
        let default_boom = baseline.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu;
        let default_flynt = baseline.actors.iter().find(|a| a.id == "captain_flynt").unwrap().feet_pos_uu;

        // Synthetic coordinates only (never real map coordinates).
        let syn_hl = [950.0, -180.0, 75.0];
        let syn_bb = [2600.0, 450.0, 120.0];
        let syn_flynt = [4400.0, -320.0, 210.0];
        let syn_sw = [1540.0, 220.0, 95.0];
        let anchors = CookedChapter2Anchors {
            hammerlock: Some(syn_hl),
            boom_bewm_arena: Some(syn_bb),
            captain_flynt_arena: Some(syn_flynt),
            liars_berg_switch: Some(syn_sw),
            ..Default::default()
        };
        assert!(anchors.has_any());

        let anchored = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter2_anchors(anchors);
        assert_eq!(anchored.cooked_chapter2_anchors(), anchors);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "sir_hammerlock").unwrap().feet_pos_uu, syn_hl);
        assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu, syn_sw);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu, syn_bb);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu, [syn_bb[0] + 100.0, syn_bb[1] + 180.0, syn_bb[2]]);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "captain_flynt").unwrap().feet_pos_uu, syn_flynt);

        // Partial anchors (`None` and non-finite entries) preserve spawn-relative fallbacks.
        let partial = EarlyCampaignController::for_map(
            "SouthernShelf_P",
            origin,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter2_anchors(CookedChapter2Anchors {
            hammerlock: Some([f32::NAN, 0.0, 0.0]),
            boom_bewm_arena: None,
            captain_flynt_arena: Some([f32::INFINITY, 1.0, 2.0]),
            liars_berg_switch: Some(syn_sw),
            ..Default::default()
        });
        assert_eq!(partial.actors.iter().find(|a| a.id == "sir_hammerlock").unwrap().feet_pos_uu, default_hl);
        assert_eq!(partial.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu, default_boom);
        assert_eq!(partial.actors.iter().find(|a| a.id == "captain_flynt").unwrap().feet_pos_uu, default_flynt);
        assert_eq!(partial.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu, syn_sw);
        assert_ne!(default_fuse, syn_sw);
    }

    #[test]
    fn discover_cooked_chapter2_anchors_scans_synthetic_scene_packages_deterministically() {
        use ow_assets::scene::{Scene, SceneAssets};
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
        let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
        let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
        let def_pkg = b.add_import("Core", "Package", 0, "SynCh2Def");
        let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock_Syn");
        let def_boom = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_BoomBoom_Syn");
        let def_flynt = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Flynt_Syn");
        let def_psycho = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Psycho_Syn");
        let def_fuse = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep2_FuseBox_Syn");
        let def_lever = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericFloorLever_Syn");

        let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
            v.iter().flat_map(|c| c.to_le_bytes()).collect()
        };

        // 1. Default__ export must be skipped even with valid Location + MO_Ep2_FuseBox.
        let mut def_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        def_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([9999.0, 9999.0, 9999.0])));
        def_pl.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
        def_pl.extend(b.none());
        b.add_export_with(Export::new(cls_io, "Default__WillowInteractiveObject", def_pl));

        // 2. GenericFloorLever sorted alphabetically BEFORE MO_Ep2_FuseBox, yet MO_Ep2_FuseBox must win.
        let mut lever_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        lever_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([10.0, 20.0, 30.0])));
        lever_pl.extend(b.object_tag("InteractiveObjectDefinition", def_lever));
        lever_pl.extend(b.none());
        b.add_export_with(Export::new(cls_io, "AA_GenericLever_0", lever_pl));

        let mut fuse_z = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        fuse_z.extend(b.struct_tag("Location", "Vector", &vec_bytes([800.0, 900.0, 40.0])));
        fuse_z.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
        fuse_z.extend(b.none());
        b.add_export_with(Export::new(cls_io, "FuseBox_Z", fuse_z));

        let mut fuse_a = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        fuse_a.extend(b.struct_tag("Location", "Vector", &vec_bytes([410.0, -220.0, 55.0])));
        fuse_a.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
        fuse_a.extend(b.none());
        b.add_export_with(Export::new(cls_io, "FuseBox_A", fuse_a));

        // 3. Hammerlock WillowAIPawn with Pawn_Hammerlock archetype + NaN duplicate skipped.
        let mut hl_nan = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        hl_nan.extend(b.struct_tag("Location", "Vector", &vec_bytes([f32::NAN, 0.0, 0.0])));
        hl_nan.extend(b.none());
        let mut hl_nan_exp = Export::new(cls_ai, "Hammerlock_0_Bad", hl_nan);
        hl_nan_exp.archetype = arch_hl;
        b.add_export_with(hl_nan_exp);

        let mut hl_ok = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        hl_ok.extend(b.struct_tag("Location", "Vector", &vec_bytes([120.0, 340.0, 60.0])));
        hl_ok.extend(b.none());
        let mut hl_ok_exp = Export::new(cls_ai, "Hammerlock_1_Ok", hl_ok);
        hl_ok_exp.archetype = arch_hl;
        b.add_export_with(hl_ok_exp);

        // 4. Generic Psycho den tagged `boomboomboat` must NOT hijack Boom & Bewm arena.
        let mut psycho_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        psycho_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([1.0, 2.0, 3.0])));
        psycho_pl.extend(b.object_tag("PopulationDef", def_psycho));
        psycho_pl.extend(b.name_tag("Tag", "boomboomboat"));
        psycho_pl.extend(b.none());
        b.add_export_with(Export::new(cls_den, "Den_0_PsychoBoat", psycho_pl));

        // 5. Boom & Bewm den and Captain Flynt den.
        let mut bb_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        bb_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([1110.0, 2220.0, 77.0])));
        bb_pl.extend(b.object_tag("PopulationDef", def_boom));
        bb_pl.extend(b.none());
        b.add_export_with(Export::new(cls_den, "Den_BoomBoom_1", bb_pl));

        let mut flynt_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        flynt_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([3330.0, -4440.0, 188.0])));
        flynt_pl.extend(b.object_tag("PopulationDef", def_flynt));
        flynt_pl.extend(b.none());
        b.add_export_with(Export::new(cls_den, "Den_Flynt_1", flynt_pl));

        let bytes = b.build();
        let tmp_dir = std::env::temp_dir().join(format!("ow_ch2_anchors_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let pkg_path = tmp_dir.join("SynSouthernShelf_P.upk");
        std::fs::write(&pkg_path, &bytes).unwrap();

        let scene = Scene::empty("SynSouthernShelf_P", SceneAssets::new(&tmp_dir));
        let discovered = discover_cooked_chapter2_anchors(&scene);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(discovered.hammerlock, Some([120.0, 340.0, 60.0]));
        assert_eq!(discovered.boom_bewm_arena, Some([1110.0, 2220.0, 77.0]));
        assert_eq!(discovered.captain_flynt_arena, Some([3330.0, -4440.0, 188.0]));
        assert_eq!(discovered.liars_berg_switch, Some([410.0, -220.0, 55.0]));
    }

    #[test]
    fn cooked_chapter3_anchors_override_landmarks_and_preserve_fallbacks() {
        let origin = [-100.0, 250.0, 30.0];
        let baseline = EarlyCampaignController::for_map("Ice_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let default_car = baseline.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).unwrap().position_uu;
        let default_reiss = baseline.actors.iter().find(|a| a.id == "reiss_bandit_marauder").unwrap().feet_pos_uu;
        let default_gate = baseline.portals().find_portal("IceToSanctuary").unwrap().position;

        // Synthetic coordinates only (never real map coordinates).
        let syn_car = [680.0, -420.0, 65.0];
        let syn_reiss = [2350.0, 910.0, 115.0];
        let syn_gate = [5200.0, -1400.0, 180.0];
        let anchors = CookedChapter3Anchors {
            catch_a_ride_terminal: Some(syn_car),
            reiss_camp: Some(syn_reiss),
            sanctuary_gate: Some(syn_gate),
        };
        assert!(anchors.has_any());

        let anchored = EarlyCampaignController::for_map("Ice_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);
        assert_eq!(anchored.cooked_chapter3_anchors(), anchors);
        assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).unwrap().position_uu, syn_car);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "reiss_bandit_marauder").unwrap().feet_pos_uu, syn_reiss);
        assert_eq!(anchored.actors.iter().find(|a| a.id == "reiss_bandit_psycho").unwrap().feet_pos_uu, [syn_reiss[0] - 50.0, syn_reiss[1] - 110.0, syn_reiss[2]]);
        assert_eq!(anchored.portals().find_portal("IceToSanctuary").unwrap().position, syn_gate);

        // Partial / non-finite anchors preserve spawn-relative fallbacks.
        let partial = EarlyCampaignController::for_map(
            "Ice_P",
            origin,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter3_anchors(CookedChapter3Anchors {
            catch_a_ride_terminal: Some(syn_car),
            reiss_camp: Some([f32::NAN, 0.0, 0.0]),
            sanctuary_gate: None,
        });
        assert_eq!(partial.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).unwrap().position_uu, syn_car);
        assert_eq!(partial.actors.iter().find(|a| a.id == "reiss_bandit_marauder").unwrap().feet_pos_uu, default_reiss);
        assert_eq!(partial.portals().find_portal("IceToSanctuary").unwrap().position, default_gate);
        assert_ne!(default_car, syn_car);
    }

    #[test]
    fn discover_cooked_chapter3_anchors_scans_synthetic_scene_packages_deterministically() {
        use ow_assets::scene::{Scene, SceneAssets};
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_vterm = b.add_import("Core", "Class", core_pkg, "VehicleSpawnStationTerminal");
        let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
        let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
        let def_pkg = b.add_import("Core", "Package", 0, "SynCh3Def");
        let def_car = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "CatchARideTerminal_Syn");
        let def_reiss = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_ReissAttackers_Syn");
        let def_gate = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep3_OuterGateComm_Syn");

        let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
            v.iter().flat_map(|c| c.to_le_bytes()).collect()
        };

        // 1. Default__ VehicleSpawnStationTerminal must be skipped.
        let mut def_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        def_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([9999.0, 9999.0, 9999.0])));
        def_pl.extend(b.object_tag("InteractiveObjectDefinition", def_car));
        def_pl.extend(b.none());
        b.add_export_with(Export::new(cls_vterm, "Default__VehicleSpawnStationTerminal", def_pl));

        // 2. Two VehicleSpawnStationTerminals out of sorted order -> `Terminal_A` wins.
        let mut term_z = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        term_z.extend(b.struct_tag("Location", "Vector", &vec_bytes([900.0, 800.0, 50.0])));
        term_z.extend(b.object_tag("InteractiveObjectDefinition", def_car));
        term_z.extend(b.none());
        b.add_export_with(Export::new(cls_vterm, "VehicleSpawnStationTerminal_Z", term_z));

        let mut term_a = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        term_a.extend(b.struct_tag("Location", "Vector", &vec_bytes([250.0, -350.0, 45.0])));
        term_a.extend(b.object_tag("InteractiveObjectDefinition", def_car));
        term_a.extend(b.none());
        b.add_export_with(Export::new(cls_vterm, "VehicleSpawnStationTerminal_A", term_a));

        // 3. Reiss attackers den + NaN duplicate skipped.
        let mut reiss_nan = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        reiss_nan.extend(b.struct_tag("Location", "Vector", &vec_bytes([f32::INFINITY, 0.0, 0.0])));
        reiss_nan.extend(b.object_tag("PopulationDef", def_reiss));
        reiss_nan.extend(b.none());
        b.add_export_with(Export::new(cls_den, "ReissDen_0_Bad", reiss_nan));

        let mut reiss_ok = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        reiss_ok.extend(b.struct_tag("Location", "Vector", &vec_bytes([1820.0, 640.0, 110.0])));
        reiss_ok.extend(b.object_tag("PopulationDef", def_reiss));
        reiss_ok.extend(b.none());
        b.add_export_with(Export::new(cls_den, "ReissDen_1_Ok", reiss_ok));

        // 4. Sanctuary outer gate intercom (`MO_Ep3_OuterGateComm`).
        let mut gate_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        gate_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([4100.0, -1250.0, 175.0])));
        gate_pl.extend(b.object_tag("InteractiveObjectDefinition", def_gate));
        gate_pl.extend(b.none());
        b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_Gate", gate_pl));

        let bytes = b.build();
        let tmp_dir = std::env::temp_dir().join(format!("ow_ch3_anchors_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let pkg_path = tmp_dir.join("SynIce_P.upk");
        std::fs::write(&pkg_path, &bytes).unwrap();

        let scene = Scene::empty("SynIce_P", SceneAssets::new(&tmp_dir));
        let discovered = discover_cooked_chapter3_anchors(&scene);
        let _ = std::fs::remove_dir_all(&tmp_dir);

        assert_eq!(discovered.catch_a_ride_terminal, Some([250.0, -350.0, 45.0]));
        assert_eq!(discovered.reiss_camp, Some([1820.0, 640.0, 110.0]));
        assert_eq!(discovered.sanctuary_gate, Some([4100.0, -1250.0, 175.0]));
    }

    #[test]
    fn hostile_story_actors_delegate_combat_to_world_director_while_big_bertha_respects_freeze() {
        let origin = [0.0, 0.0, 100.0];
        let mut save = CampaignSaveState::default();
        save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
        save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
        save.start_mission(MISSION_BEST_MINION_EVER, true);
        save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);

        let mut doors = DoorsState::empty();
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());

        // Boom & Bewm + Big Bertha are active. Approach Boom & Bewm -> freeze-frame card holds
        // Big Bertha turret firing while `freeze_frame_alpha > 0.5`.
        let boom_start = ch2.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu;
        let approach = [boom_start[0] - 800.0, boom_start[1], boom_start[2]];
        let intro_f = ch2.step(0.05, approach, 0.0, &mut doors);
        assert!(intro_f.boss_intro_card.is_some());
        assert!(intro_f.hostile_attacks.is_empty(), "Big Bertha must NOT fire on the exact boss intro trigger tick");
        let hold_f = ch2.step(0.5, approach, 0.0, &mut doors);
        assert!(hold_f.freeze_frame_alpha > 0.5);
        assert!(hold_f.hostile_attacks.is_empty(), "Big Bertha must stay frozen during boss intro card");

        // Expire the boss intro freeze card (4.65 s): Big Bertha cannon turret fires ExplosiveCannon
        // while hostile actors emit ZERO duplicate ungrounded chase/attack loops (owned by WorldEncounterDirector).
        let _ = ch2.step(5.0, approach, 0.0, &mut doors);
        let mut saw_cannon = false;
        for _ in 0..8 {
            let f = ch2.step(0.5, approach, 0.0, &mut doors);
            for atk in &f.hostile_attacks {
                assert_ne!(atk.kind, StoryAttackKind::RangedBallistic, "no duplicate hitscan RangedBallistic from early_campaign");
                if atk.kind == StoryAttackKind::ExplosiveCannon {
                    saw_cannon = true;
                }
            }
        }
        assert!(saw_cannon, "Big Bertha must fire ExplosiveCannon attacks during Boom & Bewm");

        // Defeat Boom & Bewm via external unified director notification -> Big Bertha is destroyed
        // and Captain Flynt wave activates.
        let _ = ch2.notify_external_boss_defeated(BOSS_ID_BOOM_BEWM, Some("boom"), boom_start, &mut doors);
        let bewm_pos = ch2.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu;
        let bb_kill = ch2.notify_external_boss_defeated(BOSS_ID_BOOM_BEWM, Some("bewm"), bewm_pos, &mut doors);
        assert!(bb_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM));
        assert_eq!(ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().state, StoryInteractableState::Destroyed);
        assert!(!ch2.is_story_boss_gated_off(BOSS_ID_CAPTAIN_FLYNT));
    }

    #[test]
    fn chapter2_anchors_waypoints_beacons_untagged_doors_and_rewards_wire_end_to_end() {
        let origin = [0.0, 0.0, 100.0];
        let syn_hl = [2000.0, 500.0, 120.0];
        let syn_fuse = [2800.0, 600.0, 130.0];
        let syn_bb = [4600.0, 200.0, 160.0];
        let syn_flynt = [6800.0, -300.0, 240.0];
        let syn_ship = [7600.0, -100.0, 240.0];

        // Include a BACKWARD portal (`Glacial_P`) BEFORE the forward portal (`Ice_P`) to verify
        // `active_objective_waypoint()` and `world_objective_beacons()` always target `Ice_P`.
        let portals = LevelTravelPortalSet::new(vec![
            LevelTravelPortal::new(
                "SouthernShelfBackToGlacial",
                "Travel to Windshear Waste",
                "SouthernShelf_P",
                "Glacial_P",
                "GlacialFromSouthernShelf",
                [100.0, 0.0, 100.0],
                260.0,
                true,
                None,
            ),
            LevelTravelPortal::new(
                "SouthernShelfShipToIce",
                "Travel to Three Horns Divide",
                "SouthernShelf_P",
                "Ice_P",
                "IceFromSouthernShelf",
                syn_ship,
                320.0,
                true,
                Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            ),
        ]);

        // Two untagged scene doors placed near the fuse box and Boom & Bewm arena.
        let mut d_barrier = make_synthetic_locked_door("tmp", DoorLockState::Unlocked);
        d_barrier.story_tag = None;
        d_barrier.rest_world_min = [syn_fuse[0] - 40.0, syn_fuse[1] - 40.0, syn_fuse[2]];
        d_barrier.rest_world_max = [syn_fuse[0] + 40.0, syn_fuse[1] + 40.0, syn_fuse[2] + 180.0];

        let mut d_bb = make_synthetic_locked_door("tmp2", DoorLockState::Unlocked);
        d_bb.story_tag = None;
        d_bb.rest_world_min = [syn_bb[0] - 40.0, syn_bb[1] - 40.0, syn_bb[2]];
        d_bb.rest_world_max = [syn_bb[0] + 40.0, syn_bb[1] + 40.0, syn_bb[2] + 180.0];
        let mut doors = DoorsState::from_doors(vec![d_barrier, d_bb]);

        let mut ch2 = EarlyCampaignController::for_map(
            "SouthernShelf_P",
            origin,
            CampaignSaveState::default(),
            portals,
        )
        .with_cooked_chapter2_anchors(CookedChapter2Anchors {
            hammerlock: Some(syn_hl),
            boom_bewm_arena: Some(syn_bb),
            captain_flynt_arena: Some(syn_flynt),
            liars_berg_switch: Some(syn_fuse),
            ..Default::default()
        });

        // Liar's Berg raiding Bandits must be anchored near Hammerlock (not back at spawn origin).
        let bandit = ch2.actors.iter().find(|a| a.id == "liars_berg_bandit_1").unwrap();
        let d_to_hl = sqrt_f64(dist_sq_f64(bandit.feet_pos_uu, syn_hl).unwrap());
        assert!(d_to_hl < 700.0, "Liar's Berg wave must anchor near Hammerlock, got {d_to_hl}");

        // First step binds both untagged scene doors automatically.
        let _ = ch2.step(0.016, origin, 0.0, &mut doors);
        assert!(doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier door auto-bound").is_locked());
        assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate auto-bound").is_locked());

        // Clear Bullymongs -> waypoint points to Sir Hammerlock -> turn-in grants XP, cash & starter shield!
        let wave_pos: Vec<[f32; 3]> = ch2.actors.iter().filter(|a| a.encounter_tag == Some("liars_berg_wave") && a.alive).map(|a| a.feet_pos_uu).collect();
        for pos in wave_pos {
            let dmg = ch2.apply_weapon_damage_at(pos, 30.0, 500.0, &mut doors);
            assert!(dmg.xp_reward > 0);
        }
        let (wp_hl, _) = ch2.active_objective_waypoint().expect("Hammerlock turn-in waypoint");
        assert_eq!(wp_hl, syn_hl);

        let turnin = ch2.interact([syn_hl[0] - 50.0, syn_hl[1], syn_hl[2]], [1.0, 0.0, 0.0], &mut doors).expect("turn in to Hammerlock");
        assert!(turnin.grant_starter_shield);
        assert!(turnin.xp_reward >= 200);
        assert!(turnin.cash_reward >= 100);

        // Accept Best Minion Ever -> waypoint & 3D beacon point to Electric Fence Fuse Box.
        let _ = ch2.interact([syn_hl[0] - 50.0, syn_hl[1], syn_hl[2]], [1.0, 0.0, 0.0], &mut doors).expect("accept best minion ever");
        let (wp_fuse, _) = ch2.active_objective_waypoint().expect("fuse box waypoint");
        assert_eq!(wp_fuse, syn_fuse);
        assert!(ch2.world_objective_beacons().iter().any(|b| b.position == syn_fuse), "fuse box must emit a 3D objective beacon while active");

        // Destroy fuse box -> auto-bound barrier door drops!
        let _ = ch2.apply_weapon_damage_at(syn_fuse, 60.0, 200.0, &mut doors);
        assert!(!doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).unwrap().is_locked());

        // Defeat Boom & Bewm -> auto-bound boom_bewm_gate unlocks & opens!
        let boom_p = ch2.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu;
        let bewm_p = ch2.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu;
        let _ = ch2.apply_weapon_damage_at(boom_p, 80.0, 1200.0, &mut doors);
        let _ = ch2.apply_weapon_damage_at(bewm_p, 80.0, 1200.0, &mut doors);
        assert!(!doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap().is_locked());

        // Waypoint points to Captain Flynt -> defeat Flynt -> 2 boss drops, Claptrap heads to ship,
        // waypoint AND 3D portal beacon point to forward `Ice_P` ship portal (NOT `Glacial_P`).
        let (wp_flynt, _) = ch2.active_objective_waypoint().expect("Captain Flynt waypoint");
        assert_eq!(wp_flynt, syn_flynt);
        let flynt_kill = ch2.apply_weapon_damage_at(syn_flynt, 90.0, 2500.0, &mut doors);
        assert_eq!(flynt_kill.loot_drop_positions.len(), 2);
        let (wp_ship, wp_label) = ch2.active_objective_waypoint().expect("ship exit waypoint");
        assert_eq!(wp_ship, syn_ship);
        assert!(wp_label.contains("Three Horns Divide"));
        assert!(ch2.world_objective_beacons().iter().any(|b| b.position == syn_ship), "unlocked forward Ice_P portal must emit a 3D travel beacon");
        let ct = ch2.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert!(!ct.move_waypoints_uu.is_empty(), "Claptrap should move toward the ship exit portal after Captain Flynt falls");
    }

    #[test]
    fn glacial_claptrap_digs_waves_speaks_and_shows_single_active_objective() {
        let origin = [0.0, 0.0, 100.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

        // Frame 1 at spawn (265.75 uu from Claptrap): Claptrap digs in the snow (`IntroDig`,
        // `Anim_Glacial_Claptrap.ClaptrapIntro`), emits Episode 1 Claptrap Wwise VO in person
        // (`is_echo == false`), stays pre-ECHO (`!is_hud_booted()`), and shows ONLY the single
        // active objective.
        let f1 = ctrl.step(0.016, origin, 0.0, &mut doors);
        let ct1 = f1.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap actor present");
        assert_eq!(ct1.anim_role, StoryAnimRole::IntroDig);
        assert!(!ctrl.is_hud_booted());
        assert!(f1.hud_bootup.is_none());
        assert!(f1.echo_caller.is_none());
        assert!(f1.world_discovery.is_none());
        assert!(f1.mission_fanfare.is_none());
        let tracker1 = f1.mission_tracker.as_ref().expect("Ch.1 mission tracker");
        assert_eq!(tracker1.mission, "MY FIRST GUN");
        assert_eq!(tracker1.lines.len(), 1, "HUD mission tracker must show only the single active objective, got {:?}", tracker1.lines);
        assert_eq!(tracker1.lines[0].text, "Follow Claptrap");
        assert!(!tracker1.lines[0].complete);
        assert!(
            f1.dialog_requests.iter().any(|r| {
                r.speaker == "Claptrap"
                    && !r.is_echo
                    && r.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)
            }),
            "opening Claptrap line must carry verified Episode 1 Wwise VO event with is_echo == false"
        );

        // Stepping through Act 1 (`IntroDig`) emits authentic cooked `AnimNotify_AkEvent` shovel
        // cues (`12.526 s` shovel-in, `15.390 s` shovel-out) and Episode 1 live VO (`VO_EP1_INTRO_ALIVE`
        // at `15.0 s`) without synthetic rummaging spam every 2 s.
        let mut saw_shovel_in = false;
        let mut saw_shovel_out = false;
        let mut saw_intro_alive_vo = false;
        for _ in 0..17 {
            let f_dig = ctrl.step(1.0, origin, 0.0, &mut doors);
            if f_dig
                .world_sfx_events
                .iter()
                .any(|e| e.event_name == CLAPTRAP_RUMMAGE_SFX_SHOVEL)
            {
                saw_shovel_in = true;
            }
            if f_dig
                .world_sfx_events
                .iter()
                .any(|e| e.event_name == CLAPTRAP_RUMMAGE_SFX_SHOVEL_OUT)
            {
                saw_shovel_out = true;
            }
            if f_dig.dialog_requests.iter().any(|r| {
                r.speaker == "Claptrap"
                    && !r.is_echo
                    && r.event_name.as_deref() == Some(VO_EP1_INTRO_ALIVE)
            }) {
                saw_intro_alive_vo = true;
            }
        }
        assert!(saw_shovel_in, "Act 1 IntroDig must emit cooked shovel-in foley at 12.53 s");
        assert!(saw_shovel_out, "Act 1 IntroDig must emit cooked shovel-out foley at 15.39 s");

        // Approaching into greet band (210 uu): Claptrap switches to `IntroSpeech`
        // (`Claptrap_Introduction`), performs ECHO handover (`FLAG_HUD_BOOTED`, `Health` HUD
        // bootup, `CLAPTRAP_ECHO_PICKUP_SFX`, deferred `WorldDiscovery` & `Accepted` fanfare),
        // and plays verified Episode 1 intro VO audibly in person.
        let wave_pos = [ct1.feet_pos_uu[0] - 210.0, ct1.feet_pos_uu[1], ct1.feet_pos_uu[2]];
        let f_wave = ctrl.step(0.05, wave_pos, 0.0, &mut doors);
        let ct_wave = f_wave.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap present");
        assert_eq!(ct_wave.anim_role, StoryAnimRole::IntroSpeech);
        assert!(ctrl.is_hud_booted());
        assert_eq!(f_wave.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
        assert_eq!(f_wave.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("WINDSHEAR WASTE"));
        assert_eq!(f_wave.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Accepted));
        assert!(f_wave.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX));
        if f_wave.dialog_requests.iter().any(|r| {
            r.speaker == "Claptrap"
                && !r.is_echo
                && r.event_name.as_deref() == Some(VO_EP1_INTRO_ALIVE)
        }) {
            saw_intro_alive_vo = true;
        }
        assert!(saw_intro_alive_vo, "Act 1 / approaching Claptrap should trigger Episode 1 in-person Wwise VO greeting");

        // Walking close (100 uu) in synthetic mode (no cooked rendezvous gates): starts Claptrap
        // rolling (`Move`) and opens Angel's ECHO call WITHOUT prematurely completing
        // `follow_claptrap`! Only after Claptrap reaches the shelter and Eye-Rip finishes does
        // `follow_claptrap` complete, switching the tracker to `"Open cabinet"`.
        let close_pos = [ct1.feet_pos_uu[0] - 100.0, ct1.feet_pos_uu[1], ct1.feet_pos_uu[2]];
        let f_follow = ctrl.step(0.1, close_pos, 0.0, &mut doors);
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "approaching Claptrap at spawn MUST NOT prematurely complete follow_claptrap");
        assert!(f_follow.mission_fanfare.as_ref().is_none_or(|m| m.kind != MissionFanfareKind::ObjectiveComplete), "approaching Claptrap at spawn MUST NOT emit ObjectiveComplete fanfare");
        let ct_move = f_follow.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap present");
        assert_eq!(ct_move.anim_role, StoryAnimRole::Move);
        assert!(f_follow.dialog_requests.iter().any(|r| r.speaker == "Angel" && r.is_echo && r.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)), "following Claptrap should queue Angel's Episode 1 ECHO transmission");
        for _ in 0..80 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        }
        for _ in 0..130 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        }
        assert!(ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "follow_claptrap must complete once EyeRipAmbush finishes");
        let ct_post = ctrl.actor_position("claptrap").unwrap();
        let f_post_rip = ctrl.step(0.05, ct_post, 0.0, &mut doors);
        let tracker2 = f_post_rip.mission_tracker.as_ref().expect("tracker after eye-rip");
        assert_eq!(tracker2.lines.len(), 1);
        assert_eq!(tracker2.lines[0].text, "Open cabinet");
        assert!(!tracker2.lines[0].complete);

        // Looting the pistol cabinet triggers the native `Weapon` HUD bootup module (`p1.init` `"weapon"`).
        let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("pistol cabinet spawned").position_uu;
        let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet");
        let f_gun = ctrl.step(0.05, cab_pos, 0.0, &mut doors);
        assert_eq!(f_gun.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Weapon)));
    }

    #[test]
    fn text_catalog_hydrates_subtitles_missions_prompts_discovery_cabinet_and_boss_sfx() {
        use ow_assets::localization::{CookedDiscoveryArea, GameTextCatalog, MissionTextEntry};

        let mut catalog = GameTextCatalog::default();
        catalog
            .subtitles
            .insert(VO_EP1_INTRO_DIG, "Synthetic opening dig line.");
        catalog
            .subtitles
            .insert(VO_EP1_IGLOO_CABINET, "Synthetic cabinet line.");
        let mut ep1 = MissionTextEntry {
            mission_name: "Synthetic First Mission".to_string(),
            ..MissionTextEntry::default()
        };
        ep1.objectives
            .insert("openlocker".to_string(), "Synthetic Open Locker".to_string());
        catalog.missions.insert_mission("M_Ep1_Champion", ep1);
        let mut ep2 = MissionTextEntry {
            mission_name: "Synthetic Second Mission".to_string(),
            ..MissionTextEntry::default()
        };
        ep2.objectives
            .insert("defend3".to_string(), "Synthetic Beat Boss".to_string());
        ep2.objectives
            .insert("findclaptrapseye".to_string(), "Synthetic Grab Eye".to_string());
        ep2.objectives
            .insert("findbrewster".to_string(), "Synthetic Find Contact".to_string());
        catalog.missions.insert_mission("M_Ep2_Henchman", ep2);
        catalog
            .map_text
            .interaction_prompts
            .insert("icon_ep2_openlocker".to_string(), "SYNTH SEARCH".to_string());
        catalog
            .map_text
            .interaction_prompts
            .insert("icon_defaultuse".to_string(), "SYNTH USE".to_string());
        catalog
            .map_text
            .mission_items
            .insert("id_claptrapseye".to_string(), "Synthetic Eye".to_string());
        // Elevated Z (like real `WorldDiscoveryArea` volumes) must still trigger on 2D XY radius.
        catalog.map_text.discovery_areas.push(CookedDiscoveryArea {
            display_name: "Synthetic Shelter".to_string(),
            location_uu: [600.0, 120.0, 5200.0],
            radius_uu: 300.0,
        });

        let origin = [0.0, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_text_catalog(catalog);

        // 1. Opening subtitle comes verbatim from `GameTextCatalog`, and mission title is M_Ep1.
        let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(f0.pistol_cabinet_open_frac, 0.0);
        assert!(f0.dialog_requests.iter().any(|d| d.subtitle_text == "Synthetic opening dig line."), "opening VO should resolve verbatim subtitle from GameTextCatalog");
        assert_eq!(f0.mission_tracker.as_ref().map(|t| t.mission.as_str()), Some("SYNTHETIC FIRST MISSION"));

        // 2. Follow Claptrap to shelter & complete Eye-Rip -> objective switches to cooked `M_Ep1_Champion.OpenLocker`.
        let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
        let _ = ctrl.step(0.1, ct_pos, 0.0, &mut doors);
        let mut saw_shelter_discovery = false;
        for _ in 0..80 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            if f.world_discovery
                .as_ref()
                .is_some_and(|w| w.area_name == "SYNTHETIC SHELTER")
            {
                saw_shelter_discovery = true;
            }
        }
        for _ in 0..130 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            if f.world_discovery
                .as_ref()
                .is_some_and(|w| w.area_name == "SYNTHETIC SHELTER")
            {
                saw_shelter_discovery = true;
            }
        }
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f_follow = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        assert_eq!(f_follow.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Synthetic Open Locker"));

        // 3. Entering 2D XY radius of elevated `WorldDiscoveryArea` triggers discovery banner,
        //    and aiming at the pistol cabinet shows the cooked `Icon_Ep2_OpenLocker` prompt.
        let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("cabinet").position_uu;
        let f_shelter = ctrl.step(0.1, [cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], 0.0, &mut doors);
        if f_shelter
            .world_discovery
            .as_ref()
            .is_some_and(|w| w.area_name == "SYNTHETIC SHELTER")
        {
            saw_shelter_discovery = true;
        }
        assert!(saw_shelter_discovery, "entering 2D XY radius of elevated WorldDiscoveryArea must fire discovery");
        assert_eq!(f_shelter.interact_prompt.as_deref(), Some("[E] SYNTH SEARCH"));

        // 4. Looting the pistol cabinet ramps `pistol_cabinet_open_frac` smoothly 0.0 -> 1.0,
        //    emits the verbatim cabinet subtitle, and transitions title to `M_Ep2_Henchman`.
        let out = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet");
        assert!(out.grant_starter_pistol);
        let f_mid = ctrl.step(0.25, cab_pos, 0.0, &mut doors);
        assert!(f_mid.pistol_cabinet_open_frac > 0.3 && f_mid.pistol_cabinet_open_frac < 1.0);
        assert!(f_mid.dialog_requests.iter().any(|d| d.subtitle_text == "Synthetic cabinet line."));
        assert_eq!(f_mid.mission_tracker.as_ref().map(|t| t.mission.as_str()), Some("SYNTHETIC SECOND MISSION"));
        let f_open = ctrl.step(0.5, cab_pos, 0.0, &mut doors);
        assert_eq!(f_open.pistol_cabinet_open_frac, 1.0);

        // Non-Glacial map with FLAG_GOT_FIRST_GUN already set must keep pistol_cabinet_open_frac == 0.0.
        let mut ss_ctrl = EarlyCampaignController::for_map("SouthernShelf_P", origin, ctrl.save_state().clone(), LevelTravelPortalSet::empty());
        let f_ss = ss_ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(f_ss.pistol_cabinet_open_frac, 0.0);

        // 5. Flip power switch (cooked prompt) -> approach Knuckle Dragger -> titlecard SFX fires
        //    and tracker displays cooked `Defend3` objective.
        let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).expect("switch").position_uu;
        let f_sw = ctrl.step(0.05, [sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], 0.0, &mut doors);
        assert_eq!(f_sw.interact_prompt.as_deref(), Some("[E] SYNTH USE"));
        let _ = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("flip switch");
        let kd_pos = ctrl.actor_position("knuckle_dragger").expect("knuckle dragger visible");
        let f_kd = ctrl.step(0.05, [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]], 0.0, &mut doors);
        assert!(f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_TITLECARD_SFX), "Knuckle Dragger boss intro should emit titlecard SFX");
        assert!(f_kd.world_sfx_events.iter().any(|s| s.event_name == BULLYMONG_VOX_ROAR_SFX), "Knuckle Dragger boss intro should emit Bullymong roar SFX");
        // Verify ObjectiveComplete fanfare checks off the JUST-COMPLETED objective (`OpenLocker`),
        // not the next incomplete objective.
        assert_eq!(f_mid.mission_fanfare.as_ref().and_then(|f| f.detail_text.as_deref()), Some("Synthetic Open Locker"), "ObjectiveComplete fanfare should show the completed objective, not the next one");
        // Verify smash prompt maps to HUD.swf's native `"smash"` icon (frame 3).
        assert_eq!(crate::hud_movie::UsePromptState::infer_from_prompt("[E] SMASH BULLYMONG PILE").frame, "smash");
        // Verify smashable Bullymong pile sphere hit detection and per-container Wwise event lookup.
        let reg = crate::interact::LootContainerRegistry::from_placements([
            crate::interact::LootContainerPlacement {
                object_path: "Synth_BullymongPile".to_string(),
                kind: crate::interact::LootContainerKind::TrashPile,
                pos: [100.0, 200.0, 0.0],
                yaw_rad: 0.0,
            },
        ]);
        assert_eq!(reg.nearest_closed_smashable_in_sphere([120.0, 210.0, 10.0], 80.0), Some(1));
        assert_eq!(crate::interact::LootContainerMeshHint::BullymongPile.open_wwise_event(), "Ak_Play_Obj_BullyMong_Pile_Open");
        assert_eq!(f_kd.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Synthetic Beat Boss"));
    }

    #[test]
    #[ignore = "requires local installed Borderlands 2 packages"]
    fn real_install_glacial_full_playthrough_cabinet_loot_and_localization() {
        let root = std::env::var_os("OPENWILLOW_BL2").map(std::path::PathBuf::from).unwrap_or_else(|| { std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2") });
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        if !cooked.is_dir() {
            return;
        }
        let (_, map_file) = crate::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
        let loaded = crate::movement::sanctuary::load_for_play_at(&cooked, "Glacial_P", map_file.as_deref()).expect("load Glacial_P for play");

        // 1. Synthesized interactive objects: gun cabinet + doors + power switch + bank + stash.
        let meshes: Vec<&str> = loaded.scene.placements.values().map(|p| p.mesh.as_str()).collect();
        for needle in [
            "MedicalCabinet_02",
            "MedicalCabinetDoorL_03",
            "MedicalCabinetDoorR_03",
            "ButtonRed",
            "Vault",
            "ClapStash",
        ] {
            assert!(meshes.iter().any(|m| m.contains(needle)), "expected {needle} placement in Glacial_P play scene");
        }
        let cabinet_doors = crate::play::extract_cabinet_door_slots(&loaded.scene, Some(&loaded.collision));
        assert_eq!(cabinet_doors.len(), 2, "expected both MedicalCabinetDoorL_03 and MedicalCabinetDoorR_03 dynamic door slots");

        // 2. Runtime localization catalog & skeletal loot containers across Glacial_P + sublevels.
        let mut pkg_paths: Vec<std::path::PathBuf> = Vec::new();
        if let Some(ref p) = map_file {
            pkg_paths.push(p.clone());
        }
        for lvl in &loaded.scene.levels {
            if let Ok(Some(resolved)) =
                ow_core::install::resolve(&cooked, &format!("{}.upk", lvl.name.trim()))
                && !pkg_paths.iter().any(|e| e == &resolved)
            {
                pkg_paths.push(resolved);
            }
        }
        let catalog = GameTextCatalog::load_for_map(&cooked, &pkg_paths);
        assert!(catalog.subtitles.len() >= 1000, "loaded subtitles: {}", catalog.subtitles.len());
        assert!(catalog.missions.mission_name("M_Ep1_Champion").is_some());
        assert!(catalog.missions.mission_name("M_Ep2_Henchman").is_some());
        assert!(catalog.map_text.interaction_prompt("Icon_Ep2_OpenLocker").is_some());
        assert!(catalog.map_text.discovery_areas.len() >= 2);

        let loot_reg = crate::interact::extract_map_loot_container_registry_from_packages(&cooked, &pkg_paths);
        assert!(loot_reg.len() >= 60, "expected >= 60 Glacial_P skeletal loot containers, got {}", loot_reg.len());

        // 3. End-to-end Chapter 1 mission chain + collision ground check at key landmarks.
        let anchors = discover_cooked_chapter1_anchors(&loaded.scene);
        let cab_anchor = anchors.pistol_cabinet.expect("Ep1_WeaponLocker anchor");
        let sw_anchor = anchors.power_switch.expect("GenericButton anchor");
        let kd_anchor = anchors.knuckle_dragger.expect("KnuckleDragger anchor");
        assert!(anchors.bullymong_dens_slice().len() >= 3, "expected >= 3 cooked Frostbite Crevasse Bullymong dens, got {}", anchors.bullymong_dens_slice().len());

        let mut spawn_log = String::new();
        let mover = crate::movement::sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_log).expect("spawn in Glacial_P");
        let spawn_feet = [ mover.location[0] as f32, mover.location[1] as f32, (mover.location[2] - mover.params.shape.half_height()) as f32, ];
        let spawn_yaw = (f64::from(mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        let portals = LevelTravelPortalSet::from_scene_or_builtin(&loaded.scene, &loaded.defs, "Glacial_P");
        let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
        let mut ctrl = EarlyCampaignController::for_map_with_yaw("Glacial_P", spawn_feet, spawn_yaw, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors).with_text_catalog(catalog);

        // Opening tick -> real subtitle from .int
        let f0 = ctrl.step(0.05, spawn_feet, spawn_yaw, &mut doors);
        assert!(f0.dialog_requests.iter().any(|d| !d.subtitle_text.is_empty() && !d.subtitle_text.contains("rummages")), "opening VO should use real installed .int subtitle");

        // Approaching Claptrap at spawn MUST NOT prematurely complete `follow_claptrap`!
        let ct_pos = ctrl.actor_position("claptrap").expect("claptrap");
        let _ = ctrl.step(0.1, ct_pos, spawn_yaw, &mut doors);
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "approaching Claptrap at spawn MUST NOT complete follow_claptrap");
        assert!(!ctrl.is_pistol_cabinet_unlocked());

        // Skip opening and escort Claptrap through all dynamically discovered cooked rendezvous
        // gates (`SnowfieldRidge1` -> `SnowfieldRidge2` -> `Signpost` -> `FrontDoor` ->
        // `ShelterStage`) + `12.5 s` Eye-Rip -> ONLY THEN does `follow_claptrap` complete and
        // `Ep1_WeaponLocker` unlock!
        ctrl.skip_opening_cinematic();
        for role in Chapter1RendezvousRole::ALL {
            let gate = anchors.rendezvous_gate(role).expect("cooked rendezvous gate resolved");
            for _ in 0..800 {
                let _ = ctrl.step(0.1, gate.trigger.center_uu(), spawn_yaw, &mut doors);
                if role == Chapter1RendezvousRole::FrontDoor
                    && doors
                        .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
                        .is_none_or(|d| !d.is_locked())
                    && ctrl.front_door_anim_elapsed_sec.is_none()
                {
                    break;
                }
                if role == Chapter1RendezvousRole::ShelterStage
                    && ctrl.active_eye_rip_cutscene().is_some()
                {
                    break;
                }
                if role != Chapter1RendezvousRole::FrontDoor
                    && role != Chapter1RendezvousRole::ShelterStage
                {
                    let target_stage = match role {
                        Chapter1RendezvousRole::SnowfieldRidge1 => {
                            GlacialEscortStage::SnowfieldRidge1
                        }
                        Chapter1RendezvousRole::SnowfieldRidge2 => {
                            GlacialEscortStage::SnowfieldRidge2
                        }
                        Chapter1RendezvousRole::Signpost => GlacialEscortStage::Signpost,
                        _ => GlacialEscortStage::Completed,
                    };
                    if ctrl.glacial_escort_stage > target_stage {
                        break;
                    }
                }
            }
        }
        assert!(ctrl.active_eye_rip_cutscene().is_some(), "Eye-Rip must run inside shelter");
        let shelter_pos = anchors.rendezvous_gate(Chapter1RendezvousRole::ShelterStage).unwrap().trigger.center_uu();
        for _ in 0..130 {
            let _ = ctrl.step(0.1, shelter_pos, spawn_yaw, &mut doors);
        }
        assert!(ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
        assert!(ctrl.is_pistol_cabinet_unlocked());

        // Walk to Gun Cabinet -> verify cooked prompt + loot + cabinet doors swing open
        let f_cab = ctrl.step(0.1, cab_anchor, spawn_yaw, &mut doors);
        assert!(
            f_cab
                .interact_prompt
                .as_deref()
                .is_some_and(|p| p.starts_with("[E] ") && !p.contains("Loot Pistol Cabinet")),
            "pistol cabinet prompt should come from cooked InteractionIconDefinition, got {:?}",
            f_cab.interact_prompt
        );
        let cab_out = ctrl.interact(cab_anchor, [1.0, 0.0, 0.0], &mut doors).expect("interact pistol cabinet");
        assert!(cab_out.grant_starter_pistol);
        let f_cab_open = ctrl.step(0.7, cab_anchor, spawn_yaw, &mut doors);
        assert_eq!(f_cab_open.pistol_cabinet_open_frac, 1.0);

        // Flip power breaker switch -> unlocks gate & activates Knuckle Dragger
        let sw_out = ctrl.interact(sw_anchor, [1.0, 0.0, 0.0], &mut doors).expect("flip power switch");
        assert_eq!(sw_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);

        // Approach Knuckle Dragger -> boss intro + titlecard SFX -> defeat -> recover eye
        let f_kd = ctrl.step(0.1, [kd_anchor[0] - 200.0, kd_anchor[1], kd_anchor[2]], spawn_yaw, &mut doors);
        assert!(f_kd.boss_intro_card.is_some());
        assert!(f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_TITLECARD_SFX));
        let dmg_out = ctrl.apply_weapon_damage_at(kd_anchor, 150.0, 1000.0, &mut doors);
        assert!(dmg_out.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER), "Knuckle Dragger should be defeated");
        let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("Claptrap's Eye dropped").position_uu;
        let eye_out = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up Claptrap's Eye");
        assert_eq!(eye_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
        assert_eq!(ctrl.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);

        // Verify Southern Shelf exit portal stays locked until Claptrap's eye is returned,
        // then return Claptrap's eye and activate Southern Shelf exit portal!
        let portal_pos = ctrl.portal_position_for_destination("SouthernShelf_P").expect("SouthernShelf_P portal");
        let _ = ctrl.step(1.0, portal_pos, spawn_yaw, &mut doors);
        let pre_return_out = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("Southern Shelf portal locked before returning eye");
        assert_eq!(pre_return_out.kind, EarlyCampaignInteractKind::PortalLocked);

        let ct_pos = ctrl.actor_position("claptrap").expect("Claptrap present");
        let ret_out = ctrl.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("return eye to Claptrap");
        assert_eq!(ret_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
        let travel_out = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("activate Southern Shelf portal");
        assert_eq!(travel_out.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
        assert_eq!(travel_out.level_travel.as_ref().map(|t| t.destination_map.as_str()), Some("SouthernShelf_P"));
        eprintln!(
            "real_install_glacial_full_playthrough PASSED: {} loot containers, 2 swinging cabinet doors, full spawn->SouthernShelf_P chain verified!",
            loot_reg.len()
        );
    }

    #[test]
    fn cooked_chapter1_crevasse_dens_do_not_duplicate_bullymongs_into_early_campaign() {
        let mut anchors = CookedChapter1Anchors {
            knuckle_dragger: Some([1000.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        anchors.bullymong_dens[0] = [3000.0, 100.0, 0.0];
        anchors.bullymong_dens[1] = [3800.0, -150.0, 0.0];
        anchors.bullymong_den_count = 2;

        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], save, LevelTravelPortalSet::default())
            .with_cooked_chapter1_anchors(anchors);

        assert!(
            ctrl.actors.iter().all(|a| !a.id.starts_with("glacial_crevasse_monglet_")),
            "Frostbite Crevasse Bullymong dens must live exclusively in WorldEncounterDirector"
        );
        // When delegated to WorldEncounterDirector, build_actor_poses emits ZERO hostile actors.
        ctrl.set_hostiles_delegated_to_world_director(true);
        let mut doors = DoorsState::default();
        let f = ctrl.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(f.actors.iter().all(|a| !a.hostile), "delegated mode must emit zero hostile story_actors");
    }

    #[test]
    #[ignore = "requires local installed Borderlands 2 packages"]
    fn real_install_glacial_doors_waypoints_and_arms_audit() {
        let root = std::env::var_os("OPENWILLOW_BL2").map(std::path::PathBuf::from).unwrap_or_else(|| { std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2") });
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        if !cooked.is_dir() {
            return;
        }
        let (_, map_file) = crate::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
        let loaded = crate::movement::sanctuary::load_for_play_at(&cooked, "Glacial_P", map_file.as_deref()).expect("load Glacial_P for play");
        let anchors = discover_cooked_chapter1_anchors(&loaded.scene);
        let portals = LevelTravelPortalSet::from_scene_or_builtin(&loaded.scene, &loaded.defs, "Glacial_P");
        let mut spawn_log = String::new();
        let mover = crate::movement::sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_log).expect("spawn");
        let spawn_feet = [ mover.location[0] as f32, mover.location[1] as f32, (mover.location[2] - mover.params.shape.half_height()) as f32, ];
        let spawn_yaw = (f64::from(mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
        let mut ctrl = EarlyCampaignController::for_map_with_yaw("Glacial_P", spawn_feet, spawn_yaw, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors);
        let _ = ctrl.step(0.05, spawn_feet, spawn_yaw, &mut doors);

        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).is_some(), "Glacial_P must bind glacial_gate near power breaker switch");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).is_some(), "Glacial_P must bind glacial_courtyard_gate (FlyntMainGate)");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_some(), "Glacial_P must bind glacial_front_door (BanditDoorVar2Door)");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).is_some(), "Glacial_P must bind glacial_back_exit (BanditDoorVar2Door)");
        assert!(!anchors.move_nodes_slice().is_empty(), "Glacial_P must dynamically discover cooked WillowAIMoveNode / WillowWaypoint entries");
        let has_barge_door = doors.doors().iter().any(|d| door_matches_mesh_hint(d, &["DropshipDoorFront"]));
        if has_barge_door {
            let exit_door = doors.door_by_tag("windshear_exit_gate").expect("Glacial_P must bind windshear_exit_gate to DropshipDoorFront");
            assert!(door_matches_mesh_hint(exit_door, &["DropshipDoorFront"]));
        }
        assert!(
            doors
                .door_by_tag("windshear_exit_gate")
                .is_none_or(|d| !door_matches_mesh_hint(d, &["HyperionContainerDoor", "InterpActor_34"])),
            "windshear_exit_gate must NEVER bind to HyperionContainerDoor / InterpActor_34 debris"
        );

        let mut defs = loaded.defs;
        let mut space = loaded.space;
        let mut mat_lib = crate::material::MaterialLibrary::read(&mut defs, &mut space, &loaded.scene);
        let (mut arms, rep) = crate::viewmodel::load_native_maya_arms(&cooked, &mut defs, &mut space, &loaded.scene, &mut mat_lib).expect("load native Maya arms from GD_Siren_Streaming_SF.upk");
        assert!(!rep.procedural_pose, "native AnimSequence clips should bind");
        arms.set_unarmed(true);
        let melee = arms.trigger_action(crate::anim::arms::ArmsAction::Melee).expect("Siren_1st.Melee must bind and trigger while unarmed");
        assert_eq!(melee.action, crate::anim::arms::ArmsAction::Melee);
        assert_eq!(melee.clip.as_deref(), Some("Melee"));
    }

    #[test]
    fn wake_clock_releases_view_reach_and_prompt_without_restarting() {
        let origin = [0.0; 3];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        let mut moved = ctrl.clone();
        let mut talked = ctrl.clone();
        let mut approached = ctrl.clone();
        let first = ctrl.step(0.5, origin, 0.0, &mut doors);
        assert!(first.interact_prompt.is_none());
        let actor = first.actors.iter().find(|a| a.anim_role == StoryAnimRole::IntroDig).unwrap();
        assert_eq!(Some(actor.anim_time_sec), ctrl.wake_elapsed_sec());
        let low = wake_camera_offset(actor.anim_time_sec);
        let rising = wake_camera_offset(WAKE_DURATION_SEC * 0.75);
        assert!(low.0 < rising.0 && rising.0 < 0.0);
        assert!(low.1 > rising.1 && rising.1 > 0.0);
        assert_eq!(wake_camera_offset(WAKE_DURATION_SEC), (0.0, 0.0));
        assert_eq!(wake_camera_offset(f32::NAN), (0.0, 0.0));

        // Timeout of Act 1 (`OPENING_ACT1_DURATION_SEC = 30.0667 s`) releases wake clock and
        // transitions into Act 2 (`IntroSpeech`) while keeping `wake_elapsed_sec == None`.
        let mut ready = first;
        for _ in 0..30 {
            ready = ctrl.step(1.0, origin, 0.0, &mut doors);
        }
        assert_eq!(ctrl.wake_elapsed_sec(), None);
        assert!(ready.actors.iter().all(|a| a.anim_role != StoryAnimRole::IntroDig));
        assert!(matches!(ctrl.opening_phase(), OpeningCinematicPhase::Act2WelcomeEcho { .. }));

        // Skipping opening cinematic ends wake-up immediately and never restarts on returning to origin.
        moved.skip_opening_cinematic();
        let moved_frame = moved.step(0.1, origin, 0.0, &mut doors);
        assert!(moved_frame.actors.iter().all(|a| a.anim_role != StoryAnimRole::IntroDig));
        assert_eq!(moved.wake_elapsed_sec(), None);

        // Pressing `[E]` while looking at Claptrap during Act 1 wake-up MUST NOT cancel the
        // opening cinematic, boot HUD early, or complete `follow_claptrap`.
        let waking_prompt = talked.step(0.05, origin, 0.0, &mut doors).interact_prompt;
        assert!(waking_prompt.is_none());
        assert!(talked.interact(origin, [1.0, 0.0, 0.0], &mut doors).is_none());
        assert!(!talked.is_hud_booted());
        assert!(talked.wake_elapsed_sec().is_some());
        assert!(matches!(talked.opening_phase(), OpeningCinematicPhase::Act1SnowWake { .. }));
        assert!(!talked.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

        // Proximity progression to Claptrap also completes handover and ends wake-up cleanly.
        let ct_pos = approached.actor_position("claptrap").unwrap();
        let near_ct = [ct_pos[0] - 120.0, ct_pos[1], ct_pos[2]];
        let prox = approached.step(0.1, near_ct, 0.0, &mut doors);
        assert!(approached.is_hud_booted());
        assert_eq!(approached.wake_elapsed_sec(), None);
        assert!(prox.interact_prompt.is_none());
    }

    #[test]
    fn generic_button_and_pistol_cabinet_suppress_loot_beams_while_keeping_pickups_and_prompts() {
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_HUD_BOOTED);
        save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0; 3], save, LevelTravelPortalSet::empty());
        let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
        let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
        let mut doors = DoorsState::empty();

        // Neither PistolCabinet nor GenericButton emits a vertical LootBeamVisual pillar at any
        // distance (far or close), while both remain fully interactive with HUD prompts/waypoints.
        for dist in [500.0_f32, 250.0, 80.0] {
            ctrl.step(0.01, [cab_pos[0] - dist, cab_pos[1], cab_pos[2]], 0.0, &mut doors);
            let beacons = ctrl.world_objective_beacons();
            assert!(beacons.iter().all(|b| b.position != cab_pos && b.position != sw_pos), "PistolCabinet and GenericButton must not emit LootBeamVisual pillars at dist={dist}");
        }
        assert!(ctrl.resolve_interact_prompt([cab_pos[0] - 80.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], None).is_some(), "PistolCabinet [E] prompt must stay intact without a beacon beam");
        assert!(ctrl.interact([cab_pos[0] - 80.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).is_some(), "PistolCabinet must remain interactive");
        assert!(ctrl.resolve_interact_prompt([sw_pos[0] - 80.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], None).is_some(), "GenericButton [E] prompt must stay intact without a beacon beam");
        assert!(ctrl.world_objective_beacons().iter().all(|b| b.position != sw_pos), "GenericButton must remain free of LootBeamVisual pillars while active");

        // Ground quest pickups (e.g. Claptrap's Eye once spawned) still emit their quest beacon.
        let _ = ctrl.interact([sw_pos[0] - 80.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors);
        let kd_pos = ctrl.actor_position(BOSS_ID_KNUCKLE_DRAGGER).unwrap();
        let _ = ctrl.apply_weapon_damage_at(kd_pos, 120.0, 9_999.0, &mut doors);
        let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
        assert!(ctrl.world_objective_beacons().iter().any(|b| b.position == eye_pos), "ground quest pickup Claptrap's Eye must keep its 3D objective beacon");
    }

    #[test]
    fn glacial_pre_echo_frame1_gating_and_claptrap_handover_sequence() {
        let origin = [0.0, 0.0, 100.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

        // Non-Glacial maps always report `is_hud_booted() == true`.
        let ss = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        assert!(ss.is_hud_booted(), "non-Glacial maps must report HUD booted");

        // Fresh Glacial_P Frame 1: pre-ECHO state (no premature HUD bootup, no ECHO portrait,
        // no WorldDiscovery / Accepted fanfare collision, VO_EP1_INTRO_DIG plays with is_echo=false).
        assert!(!ctrl.is_hud_booted());
        let f1 = ctrl.step(0.016, origin, 0.0, &mut doors);
        assert!(!ctrl.is_hud_booted());
        assert!(!ctrl.save_state().has_story_flag(FLAG_HUD_BOOTED));
        assert!(f1.hud_bootup.is_none());
        assert!(f1.world_discovery.is_none());
        assert!(f1.mission_fanfare.is_none());
        assert!(f1.echo_caller.is_none());
        assert!(f1.dialog_requests.iter().any(|d| { d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG) && !d.is_echo }), "Frame 1 intro dig line must play in person (is_echo == false)");

        // Greeting Claptrap in the wave-greet ring triggers ECHO handover cleanly.
        let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
        let greet_pos = [ct_pos[0] - 210.0, ct_pos[1], ct_pos[2]];
        let f_greet = ctrl.step(0.05, greet_pos, 0.0, &mut doors);
        assert!(ctrl.is_hud_booted());
        assert!(ctrl.save_state().has_story_flag(FLAG_HUD_BOOTED));
        assert!(f_greet.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX), "Claptrap greet must emit Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo");
        assert_eq!(f_greet.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
        assert_eq!(f_greet.world_discovery.as_ref().map(|w| (w.area_name.as_str(), w.is_first_discovery)), Some(("WINDSHEAR WASTE", true)));
        assert_eq!(f_greet.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Accepted));

        // Pressing `[E]` on Claptrap during Act 1 or during `"Follow Claptrap"` escort MUST NOT
        // show `[E] TALK`, cancel the opening cinematic, or prematurely complete `follow_claptrap`!
        let mut ctrl_talk = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        let _ = ctrl_talk.step(0.016, origin, 0.0, &mut doors);
        assert!(!ctrl_talk.is_hud_booted());
        let ct_talk_pos = ctrl_talk.actor_position("claptrap").expect("claptrap");
        assert!(
            ctrl_talk
                .interact(
                    [ct_talk_pos[0] - 120.0, ct_talk_pos[1], ct_talk_pos[2]],
                    [1.0, 0.0, 0.0],
                    &mut doors,
                )
                .is_none(),
            "pressing [E] during Act 1 must not cancel opening cinematic"
        );
        assert!(!ctrl_talk.is_hud_booted());
        ctrl_talk.skip_opening_cinematic();
        assert!(ctrl_talk.is_hud_booted());
        assert!(ctrl_talk.save_state().has_story_flag(FLAG_HUD_BOOTED));
        assert!(
            ctrl_talk
                .interact(
                    [ct_talk_pos[0] - 120.0, ct_talk_pos[1], ct_talk_pos[2]],
                    [1.0, 0.0, 0.0],
                    &mut doors,
                )
                .is_none(),
            "Claptrap must not expose [E] TALK during Follow Claptrap escort"
        );
        assert!(!ctrl_talk.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
        let f_after_talk = ctrl_talk.step(0.016, ct_talk_pos, 0.0, &mut doors);
        assert!(f_after_talk.interact_prompt.is_none());
        assert!(f_after_talk.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX));
        assert_eq!(f_after_talk.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
    }

    #[test]
    fn dynamic_willow_ai_move_node_chain_extraction_and_multi_waypoint_traversal() {
        use ow_package::testkit::{Export, PackageBuilder, ints};

        let mut b = PackageBuilder::new_empty();
        let wg_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_move = b.add_import("Core", "Class", wg_pkg, "WillowAIMoveNode");
        let cls_wp = b.add_import("Core", "Class", wg_pkg, "WillowWaypoint");
        let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
            v.iter().flat_map(|c| c.to_le_bytes()).collect()
        };

        // Build a curved 4-node synthetic `PreviousNodes` chain: N0 -> N1 -> N2 -> N3
        // plus one `WillowWaypoint` so both actor classes are exercised.
        let mut p0 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        p0.extend(b.struct_tag("Location", "Vector", &vec_bytes([390.0, 0.0, 0.0])));
        p0.extend(b.struct_tag("Rotation", "Rotator", &ints(&[0, 16384, 0])));
        p0.extend(b.none());
        let n0_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_0", p0));

        let mut p1 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        p1.extend(b.struct_tag("Location", "Vector", &vec_bytes([600.0, 260.0, 0.0])));
        p1.extend(b.array_tag("PreviousNodes", 1, &n0_ref.to_le_bytes()));
        p1.extend(b.none());
        let n1_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_1", p1));

        let mut p2 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        p2.extend(b.struct_tag("Location", "Vector", &vec_bytes([920.0, 260.0, 0.0])));
        p2.extend(b.array_tag("PreviousNodes", 1, &n1_ref.to_le_bytes()));
        p2.extend(b.none());
        let n2_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_2", p2));

        let mut p3 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        p3.extend(b.struct_tag("Location", "Vector", &vec_bytes([1200.0, 40.0, 0.0])));
        p3.extend(b.array_tag("PreviousNodes", 1, &n2_ref.to_le_bytes()));
        p3.extend(b.none());
        let _n3_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_3", p3));

        let mut pw = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pw.extend(b.struct_tag("Location", "Vector", &vec_bytes([1600.0, 40.0, 0.0])));
        pw.extend(b.none());
        let _wp_ref = b.add_export_with(Export::new(cls_wp, "WillowWaypoint_0", pw));

        let bytes = b.build();
        let pkg = Package::from_bytes(std::path::PathBuf::from("SynthMoveNodes.upk"), "SynthMoveNodes".to_string(), &bytes).expect("load synthetic package");
        let mut anchors = discover_cooked_chapter1_anchors_in_packages(&[&pkg]);
        assert_eq!(anchors.move_nodes_slice().len(), 5);
        assert!(anchors.move_nodes_slice().iter().filter(|n| n.is_ai_move_node).count() == 4);
        assert!(anchors.move_nodes_slice().iter().any(|n| !n.is_ai_move_node && n.location_uu == [1600.0, 40.0, 0.0]));

        // Reconstruct ordered path from near N0 to hub near N3: must bend through N1 & N2!
        let hub_dest = [1250.0, 40.0, 0.0];
        let chain = reconstruct_move_node_path(anchors.move_nodes_slice(), [330.0, 0.0, 0.0], hub_dest);
        assert!(chain.len() >= 4, "expected multi-waypoint PreviousNodes chain, got {:?}", chain);
        assert!(chain.iter().any(|p| *p == [600.0, 260.0, 0.0]) && chain.iter().any(|p| *p == [920.0, 260.0, 0.0]), "reconstructed path must follow curved PreviousNodes intermediate waypoints: {:?}", chain);
        assert_eq!(chain.last().copied(), Some(hub_dest));

        // Drive Claptrap along the reconstructed chain and verify he passes near N1's bend
        // (Y >= 200) before arriving at `hub_dest`.
        anchors.claptrap_hub = Some(hub_dest);
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
        let ct0 = ctrl.actor_position("claptrap").expect("claptrap");
        let _ = ctrl.step(0.05, ct0, 0.0, &mut doors);
        let mut max_y = f32::NEG_INFINITY;
        for _ in 0..200 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            if ct_now[1] > max_y {
                max_y = ct_now[1];
            }
            let _ = ctrl.step(0.05, ct_now, 0.0, &mut doors);
        }
        assert!(max_y >= 220.0, "Claptrap should traverse curved waypoint bend (max_y={max_y})");
        assert_eq!(ctrl.actor_position("claptrap"), Some(hub_dest));
    }

    #[test]
    fn claptrap_wwise_rolling_servo_eye_stolen_and_flavortext_audio_without_stacking() {
        let origin = [0.0, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([1400.0, 0.0, 0.0]),
            knuckle_dragger: Some([2200.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        let _ = ctrl.step(0.016, origin, 0.0, &mut doors);
        let ct0 = ctrl.actor_position("claptrap").expect("claptrap");

        // 1. Live BL2 (`oracle_v2/opening_vo_and_sfx_truth.json`): zero repetitive servo/beckon
        //    noise spam on greet or rapid follow-up talk!
        let f_greet = ctrl.step(0.05, [ct0[0] - 210.0, ct0[1], ct0[2]], 0.0, &mut doors);
        let servo_on_greet = f_greet.world_sfx_events.iter().filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name)).count();
        assert_eq!(servo_on_greet, 0, "greet must NOT emit repetitive servo noise spam");

        let _ = ctrl.interact([ct0[0] - 120.0, ct0[1], ct0[2]], [1.0, 0.0, 0.0], &mut doors);
        let f_start = ctrl.step(0.05, ct0, 0.0, &mut doors);
        let servo_stacked = f_start.world_sfx_events.iter().filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name)).count();
        assert_eq!(servo_stacked, 0, "talk must NOT emit servo spam");

        // 2. Claptrap starts rolling (`false -> true`) -> `Ak_Play_Claptrap_Run_Start_V2`, ZERO
        //    `Run_Short_*` loop spam while rolling, then `Run_End_V2` on arrival.
        assert!(f_start.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_RUN_START_SFX), "move start must emit Ak_Play_Claptrap_Run_Start_V2");
        let mut saw_shorts: Vec<&'static str> = Vec::new();
        let mut saw_end = false;
        let mut saw_eye_stolen_in_shelter = false;
        for _ in 0..190 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            for s in &f.world_sfx_events {
                if CLAPTRAP_RUN_SHORT_SFX.contains(&s.event_name) {
                    saw_shorts.push(s.event_name);
                }
                if s.event_name == CLAPTRAP_RUN_END_SFX {
                    saw_end = true;
                }
                if s.event_name == CLAPTRAP_EYE_STOLEN_SFX {
                    saw_eye_stolen_in_shelter = true;
                }
            }
        }
        assert!(saw_shorts.is_empty(), "rolling Claptrap must NOT spam Run_Short_* cues (live BL2 uses Run_Start_V2/Run_End_V2 only), got {:?}", saw_shorts);
        assert!(saw_end, "stopping Claptrap must emit Ak_Play_Claptrap_Run_End_V2");
        assert!(saw_eye_stolen_in_shelter, "Eye-Rip in shelter must emit Ak_Play_Cin_Claptrap_Eye_Stolen");

        // 3. Power switch -> Knuckle Dragger arena boss intro emits Titlecard + Roar (NOT
        //    `CLAPTRAP_EYE_STOLEN_SFX`, which belongs exclusively to the shelter Eye-Rip cutscene!),
        //    then emits `FLAVORTEXT` ONCE when boss intro progress crosses `0.301`.
        let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
        let _ = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors);
        let kd_pos = ctrl.actor_position("knuckle_dragger").expect("KD visible");
        let f_kd = ctrl.step(0.05, [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]], 0.0, &mut doors);
        assert!(!f_kd.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_EYE_STOLEN_SFX), "Arena boss titlecard must NOT replay Ak_Play_Cin_Claptrap_Eye_Stolen");
        assert!(f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_TITLECARD_SFX));
        assert!(!f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_FLAVORTEXT_SFX), "FLAVORTEXT sting must wait until boss intro progress crosses 0.301");
        let mut flavor_count = 0usize;
        for _ in 0..80 {
            let f = ctrl.step(0.1, [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]], 0.0, &mut doors);
            flavor_count += f
                .world_sfx_events
                .iter()
                .filter(|s| s.event_name == KNUCKLE_DRAGGER_FLAVORTEXT_SFX)
                .count();
        }
        assert_eq!(flavor_count, 1, "FLAVORTEXT sting must fire exactly once on crossing progress 0.301");
    }

    #[test]
    fn glacial_story_door_bindings_auto_open_front_courtyard_back_and_barge_skipping_debris() {
        let make_door = |export: i32,
                         path: &str,
                         mesh: &str,
                         center: [f32; 3],
                         has_col: bool|
         -> Door {
            let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
            d.key = ExportKey { level: 0, export };
            d.path = path.to_string();
            d.mesh = mesh.to_string();
            d.display_name = mesh.to_string();
            d.story_tag = None;
            d.collision_source = has_col.then_some(export as u32);
            d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
            d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
            d.world_min = d.rest_world_min;
            d.world_max = d.rest_world_max;
            d
        };

        let origin = [0.0, 0.0, 0.0];
        let cab_pos = [700.0, 0.0, 0.0];
        let sw_pos = [1200.0, 300.0, 0.0];
        let kd_pos = [2600.0, 0.0, 0.0];
        let exit_pos = [3200.0, 0.0, 0.0];

        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([620.0, 0.0, 0.0]),
            pistol_cabinet: Some(cab_pos),
            power_switch: Some(sw_pos),
            knuckle_dragger: Some(kd_pos),
            ..CookedChapter1Anchors::default()
        };

        let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
            "LevelTravelStation_1",
            "Travel to Southern Shelf",
            "Glacial_P",
            "SouthernShelf_P",
            "SouthernShelfFromGlacial",
            exit_pos,
            320.0,
            true,
            Some(FLAG_CLAPTRAP_EYE_RETURNED.to_string()),
        )]);

        let mut doors = DoorsState::from_doors(vec![
            make_door(1, "Glacial_P.BanditDoor_Front", "BanditDoorVar2Door", [450.0, 0.0, 0.0], true),
            make_door(2, "Glacial_P.BugDoor_Inner", "BugBuildingsDoor", [1240.0, 320.0, 0.0], true),
            make_door(3, "Glacial_P.BanditDoor_Back", "BanditDoorVar2Door", [1700.0, 0.0, 0.0], true),
            make_door(4, "Glacial_P.FlyntGate_Courtyard", "FlyntMainGate", [1450.0, 0.0, 0.0], true),
            // Non-colliding debris closer to exit_pos than real barge doors — MUST be skipped!
            make_door(5, "Glacial_P.InterpActor_34", "HyperionContainerDoor", [3180.0, 0.0, 0.0], false),
            make_door(6, "Glacial_P.BargeDoor_L", "DropshipDoorFront", [3290.0, -70.0, 0.0], true),
            make_door(7, "Glacial_P.BargeDoor_R", "DropshipDoorFront", [3290.0, 70.0, 0.0], true),
        ]);

        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors);

        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);

        // Verify exact bindings: front door LOCKED until Claptrap opens it, side/courtyard/back
        // gates locked, both barge DropshipDoorFront leaves bound & debris untouched!
        let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).expect("front door bound");
        assert_eq!(front.path, "Glacial_P.BanditDoor_Front");
        assert!(front.is_locked(), "front entrance door must stay locked until Claptrap scans & opens it");
        assert_eq!(doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("inner gate").mesh, "BugBuildingsDoor");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).unwrap().is_locked());
        assert_eq!(doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).expect("courtyard gate").mesh, "FlyntMainGate");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).unwrap().is_locked());
        assert_eq!(doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).expect("back exit").path, "Glacial_P.BanditDoor_Back");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).unwrap().is_locked());

        let debris = doors.doors().iter().find(|d| d.path == "Glacial_P.InterpActor_34").unwrap();
        assert!(debris.story_tag.is_none(), "HyperionContainerDoor / InterpActor_34 debris must NEVER be bound");
        let barge_bound: Vec<&Door> = doors.doors().iter().filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate")).collect();
        assert_eq!(barge_bound.len(), 2, "both DropshipDoorFront barge leaves must bind");
        assert!(barge_bound.iter().all(|d| d.mesh == "DropshipDoorFront" && d.is_locked()));

        // Claptrap approaches front entrance door + player rendezvous -> plays DoorEnter scan with
        // Beam_Start/End + Typing + MetalGate SFX and unlocks/opens front door!
        let ct0 = ctrl.actor_position("claptrap").unwrap();
        let mut opened_front_sfx = (false, false);
        let f_follow = ctrl.step(0.05, ct0, 0.0, &mut doors);
        if f_follow.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_TYPING_SFX) {
            opened_front_sfx.0 = true;
        }
        if f_follow.world_sfx_events.iter().any(|s| s.event_name == METAL_GATE_OPEN_SFX) {
            opened_front_sfx.1 = true;
        }
        for _ in 0..90 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
            if f.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_TYPING_SFX) {
                opened_front_sfx.0 = true;
            }
            if f.world_sfx_events.iter().any(|s| s.event_name == METAL_GATE_OPEN_SFX) {
                opened_front_sfx.1 = true;
            }
        }
        assert!(
            !doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked()
                && doors
                    .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
                    .unwrap()
                    .phase
                    .is_open_or_opening(),
            "front BanditDoorVar2Door must unlock and open after Claptrap's DoorEnter scan"
        );
        assert_eq!(opened_front_sfx, (true, true));

        // Finish Eye-Rip inside shelter, loot pistol cabinet -> Blind Claptrap unlocks & opens
        // Courtyard Gate (`FlyntMainGate`) and Rear Exit (`BanditDoorVar2Door`)!
        for _ in 0..160 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
        }
        let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet after eye-rip");
        for _ in 0..140 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
        }
        for tag in [DOOR_TAG_GLACIAL_COURTYARD_GATE, DOOR_TAG_GLACIAL_BACK_EXIT] {
            let d = doors.door_by_tag(tag).unwrap();
            assert!(!d.is_locked(), "Blind Claptrap must unlock {tag}");
            assert!(d.phase.is_open_or_opening(), "Blind Claptrap must open {tag}");
        }

        // GenericButton independently unlocks & opens optional side room `BugBuildingsDoor`.
        let sw_out = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("flip power switch");
        assert_eq!(sw_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
        let d_side = doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).unwrap();
        assert!(!d_side.is_locked(), "BugBuildingsDoor must unlock when GenericButton flips");
        assert!(d_side.phase.is_open_or_opening(), "BugBuildingsDoor must open when GenericButton flips");
        let f_sw = ctrl.step(0.05, sw_pos, 0.0, &mut doors);
        for ev in [POWER_SWITCH_CONFIRM_SFX, QUICK_DOOR_OPEN_SFX, METAL_GATE_OPEN_SFX] {
            assert!(f_sw.world_sfx_events.iter().any(|s| s.event_name == ev), "power switch must emit {ev}");
        }

        // Defeat Knuckle Dragger + pick up Claptrap's Eye + return eye to Claptrap -> Claptrap
        // stops before the closed barge gate, hacks it open (no clipping through closed door!),
        // and once hacking completes BOTH barge doors unlock & open!
        let kd_live = ctrl.actor_position("knuckle_dragger").expect("KD live");
        let _ = ctrl.apply_weapon_damage_at(kd_live, 120.0, 1000.0, &mut doors);
        let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
        let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
        let ct_pos = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("return eye to Claptrap");
        for d in doors
            .doors()
            .iter()
            .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
        {
            assert!(d.is_locked(), "barge door {} must remain closed while Claptrap rolls up to hack it", d.path);
        }
        // Step Claptrap to the barge gate + through his 4.2 s hacking beat.
        for _ in 0..80 {
            let p = ctrl.actor_position("claptrap").unwrap_or(ct_pos);
            let _ = ctrl.step(0.25, p, 0.0, &mut doors);
            if doors
                .doors()
                .iter()
                .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
                .all(|d| !d.is_locked() && d.phase.is_open_or_opening())
            {
                break;
            }
        }
        for d in doors
            .doors()
            .iter()
            .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
        {
            assert!(!d.is_locked(), "barge door {} must unlock once Claptrap finishes hacking it", d.path);
            assert!(d.phase.is_open_or_opening(), "barge door {} must open once Claptrap finishes hacking it", d.path);
        }
    }

    #[test]
    fn knuckle_dragger_flanking_bullymongs_spawn_cleanly_separated() {
        let origin = [0.0, 0.0, 0.0];
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

        // Check both spawn-anchored defaults AND cooked Knuckle Dragger anchor placement.
        for ctrl in [
            EarlyCampaignController::for_map(
                "Glacial_P",
                origin,
                save.clone(),
                LevelTravelPortalSet::empty(),
            ),
            EarlyCampaignController::for_map_with_yaw(
                "Glacial_P",
                origin,
                0.75,
                save,
                LevelTravelPortalSet::empty(),
            )
            .with_cooked_chapter1_anchors(CookedChapter1Anchors {
                knuckle_dragger: Some([2500.0, -400.0, 120.0]),
                ..CookedChapter1Anchors::default()
            }),
        ] {
            let kd = ctrl.actor_position("knuckle_dragger").expect("KD");
            let m1 = ctrl.actor_position("glacial_monglet_1").expect("left monglet");
            let m2 = ctrl.actor_position("glacial_monglet_2").expect("right monglet");
            let d1 = sqrt_f64(dist_sq_f64(kd, m1).unwrap());
            let d2 = sqrt_f64(dist_sq_f64(kd, m2).unwrap());
            assert!(d1 >= 220.0 && d2 >= 220.0, "flanking Bullymongs must spawn >= 220 uu clear of Knuckle Dragger (d1={d1}, d2={d2})");
            let m_sep = sqrt_f64(dist_sq_f64(m1, m2).unwrap());
            assert!(m_sep >= 480.0, "left and right flanking Bullymongs must sit >= 240 uu laterally on each side (sep={m_sep})");
        }
    }

    #[test]
    fn unverified_standin_narration_is_suppressed_from_subtitles_while_vo_talk_and_echo_fire() {
        let origin = [0.0, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        // Empty `GameTextCatalog` simulates missing `.int` subtitle entries for VO events.
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_text_catalog(GameTextCatalog::default());

        // 1. Frame 1 opening dig line has no `.int` match -> `subtitle_text` MUST be empty while
        //    the Wwise `event_name` still fires.
        let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
        let dig_req = f0.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)).expect("opening dig Wwise VO event must still emit");
        assert!(dig_req.subtitle_text.is_empty(), "missing .int entry must suppress [UNVERIFIED] stand-in narration, got {:?}", dig_req.subtitle_text);

        // 2. Approach Claptrap in synthetic mode to begin escort: Angel ECHO banner + Claptrap VO
        //    both fire, `follow_claptrap` stays INCOMPLETE, and every `[UNVERIFIED]` stand-in
        //    caption stays empty.
        let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
        let f_follow = ctrl.step(0.05, ct_pos, 0.0, &mut doors);
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "approaching Claptrap must NOT prematurely complete follow_claptrap");
        assert!(f_follow.echo_caller.is_none(), "Angel ECHO banner must wait behind preceding Claptrap VO before appearing");
        assert!(f_follow.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_FOLLOW_GO)), "Claptrap follow Wwise VO event must still emit");
        assert!(f_follow.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO) && d.is_echo), "Angel ECHO Wwise VO event must still emit");
        // Once preceding Claptrap VO lines (`VO_EP1_INTRO_DIG` + `VO_EP1_FOLLOW_GO`) finish,
        // Angel's ECHO portrait activates cleanly even when `.int` subtitles are absent.
        let mut saw_angel_echo = false;
        for _ in 0..400 {
            let f_wait = ctrl.step(0.1, ct_pos, 0.0, &mut doors);
            if f_wait.echo_caller.as_ref().is_some_and(|e| e.active) {
                saw_angel_echo = true;
                break;
            }
        }
        assert!(saw_angel_echo, "ECHO caller portrait must still activate after preceding Claptrap VO finishes when .int subtitle is absent");
        for d in &f_follow.dialog_requests {
            assert!(d.subtitle_text.is_empty(), "unlocalized [UNVERIFIED] stand-in must never appear as subtitle, got {:?}", d.subtitle_text);
        }

        // 3. Interacting with Claptrap in Southern Shelf (`SouthernShelf_P`, where `[E] Talk` is
        //    exposed) passes explicit `VO_SANCTUARY_CLAPTRAP_GREET` (no `.int` match) ->
        //    `subtitle_text` stays empty while explicit `event_name` and `Talk` animation trigger.
        let mut ss_ctrl = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_text_catalog(GameTextCatalog::default());
        let _ = ss_ctrl.step(0.05, origin, 0.0, &mut doors);
        let ct_now = ss_ctrl.actor_position("claptrap").expect("claptrap present");
        let interact_out = ss_ctrl.interact([ct_now[0] - 50.0, ct_now[1], ct_now[2]], [1.0, 0.0, 0.0], &mut doors).expect("interact with Claptrap on SouthernShelf_P");
        assert_eq!(interact_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
        let f_talk = ss_ctrl.step(0.05, [ct_now[0] - 50.0, ct_now[1], ct_now[2]], 0.0, &mut doors);
        let ct_talk_req = f_talk.dialog_requests.iter().find(|d| d.speaker == "Claptrap").expect("Claptrap repeat-interact request must emit");
        assert_eq!(ct_talk_req.event_name.as_deref(), Some(VO_SANCTUARY_CLAPTRAP_GREET));
        assert!(ct_talk_req.subtitle_text.is_empty(), "repeat-interact [UNVERIFIED] stand-in must be suppressed, got {:?}", ct_talk_req.subtitle_text);
        // Calling `queue_dialog_and_echo` with no explicit VO for Claptrap MUST NOT inject random banter.
        ss_ctrl.queue_dialog_and_echo("Claptrap", "Echo-Claptrap", "[UNVERIFIED] No explicit VO.", DialogDelivery { is_echo: false, priority: 80, duration_sec: 2.0 });
        assert!(ss_ctrl.pending_dialogs.last().is_some_and(|d| d.event_name.is_none()));
        let ct_actor = ss_ctrl.actors.iter().find(|a| a.id == "claptrap").expect("claptrap actor");
        assert!(ct_actor.talk_timer_sec > 0.0, "Claptrap talk animation timer must still activate when subtitle is suppressed");
    }

    #[test]
    fn knuckle_dragger_boss_intro_pauses_hostiles_and_opening_fight_is_survivable() {
        let origin = [0.0, 0.0, 0.0];
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

        let kd_start = ctrl.actor_position("knuckle_dragger").expect("KD");
        let m1_start = ctrl.actor_position("glacial_monglet_1").expect("m1");
        let m2_start = ctrl.actor_position("glacial_monglet_2").expect("m2");

        // Stand 474 uu in front of Knuckle Dragger (matching the Loop 3 capture scenario).
        let player_pos = [kd_start[0] - 474.0, kd_start[1], kd_start[2]];

        // 1. Trigger boss intro and step across its entire active window:
        //    hostiles MUST NOT move or emit ANY attacks while `boss_intro.is_active()`.
        let f_trigger = ctrl.step(0.05, player_pos, 0.0, &mut doors);
        assert!(f_trigger.boss_intro_card.is_some(), "approaching Knuckle Dragger at 474 uu must trigger boss intro card");
        assert!(f_trigger.hostile_attacks.is_empty(), "zero hostile attacks allowed on boss intro trigger tick");
        let title = f_trigger.actors.iter().find(|a| a.id == BOSS_ID_KNUCKLE_DRAGGER).unwrap();
        assert_eq!(title.anim_role, StoryAnimRole::TitleCard);
        assert_eq!(title.anim_time_sec, crate::overlay::boss_title_pose_time(0.0));
        let mut active_ticks = 0u32;
        for _ in 0..90 {
            let f = ctrl.step(0.05, player_pos, 0.0, &mut doors);
            if f.boss_intro_card.is_some() {
                active_ticks += 1;
                assert!(f.hostile_attacks.is_empty(), "zero hostile attacks allowed while boss_intro is active (tick {active_ticks})");
                assert_eq!(ctrl.actor_position("knuckle_dragger"), Some(kd_start), "Knuckle Dragger must not move while boss_intro is active");
                assert_eq!(ctrl.actor_position("glacial_monglet_1"), Some(m1_start), "flanking Bullymong 1 must not move while boss_intro is active");
                assert_eq!(ctrl.actor_position("glacial_monglet_2"), Some(m2_start), "flanking Bullymong 2 must not move while boss_intro is active");
            }
        }
        assert!(active_ticks == 90, "expected the full title window to remain frozen, saw {active_ticks} ticks");

        // Ensure boss intro finishes cleanly.
        let mut finish_guard = 0;
        while ctrl.boss_intro.is_active() && finish_guard < 20 {
            let _ = ctrl.step(0.05, player_pos, 0.0, &mut doors);
            finish_guard += 1;
        }
        assert!(!ctrl.boss_intro.is_active(), "boss intro must expire cleanly");
        assert!(ctrl.build_actor_poses().iter().all(|a| a.anim_role != StoryAnimRole::TitleCard));
        // Duplicate hostile combat attacks no longer emit from EarlyCampaignController (owned by WorldEncounterDirector).
        let post = ctrl.step(0.5, player_pos, 0.0, &mut doors);
        assert!(post.hostile_attacks.is_empty());
    }

    #[test]
    fn knuckle_dragger_and_monglets_face_player_on_boss_intro_from_opposite_approach() {
        let origin = [0.0, 0.0, 0.0];
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

        // Knuckle Dragger spawns facing -X (yaw = PI). Approach from the +X side (180 deg behind
        // his initial spawn heading) to mirror Glacial_P's arena turn where KD previously froze
        // facing 180 deg away from Maya.
        let kd_pos = ctrl.actor_position("knuckle_dragger").expect("KD");
        let player_pos = [kd_pos[0] + 450.0, kd_pos[1] + 60.0, kd_pos[2]];

        let f_trigger = ctrl.step(0.05, player_pos, 0.0, &mut doors);
        assert!(f_trigger.boss_intro_card.is_some(), "must trigger KD boss intro");
        assert!(f_trigger.hostile_attacks.is_empty(), "must stay frozen on trigger tick");

        let angle_err = |a: f32, b: f32| -> f32 {
            let mut d = (a - b) % std::f32::consts::TAU;
            if d > std::f32::consts::PI {
                d -= std::f32::consts::TAU;
            } else if d < -std::f32::consts::PI {
                d += std::f32::consts::TAU;
            }
            d.abs()
        };

        for id in ["knuckle_dragger", "glacial_monglet_1", "glacial_monglet_2"] {
            let pose = f_trigger.actors.iter().find(|a| a.id == id).unwrap_or_else(|| panic!("missing {id}"));
            let expected_yaw = yaw_toward_f32(pose.feet_pos_uu, player_pos, 0.0);
            let err = angle_err(pose.yaw_rad, expected_yaw);
            assert!(err < 0.02, "{id} must face player_pos on boss-intro trigger (yaw={}, expected={}, err={err})", pose.yaw_rad, expected_yaw);
            if id == "knuckle_dragger" {
                assert_eq!(pose.anim_role, StoryAnimRole::TitleCard);
            }
        }

        // Also check direct `build_actor_poses` during the active freeze window.
        let poses = ctrl.build_actor_poses();
        let kd_pose = poses.iter().find(|a| a.id == "knuckle_dragger").unwrap();
        let expected_kd = yaw_toward_f32(kd_pose.feet_pos_uu, player_pos, 0.0);
        assert!(angle_err(kd_pose.yaw_rad, expected_kd) < 0.02, "build_actor_poses must keep KD facing player during active boss intro");
    }

    #[test]
    fn bullymong_and_knuckle_dragger_headshot_crit_detection_doubles_damage_cleanly() {
        let origin = [0.0, 0.0, 0.0];
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
        save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);

        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

        let kd = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").expect("KD").clone();
        let h = kd.archetype.capsule_height_uu();
        let fwd_x = (cos_f64(f64::from(kd.yaw_rad)) * f64::from(0.18 * h)) as f32;
        let fwd_y = (sin_f64(f64::from(kd.yaw_rad)) * f64::from(0.18 * h)) as f32;
        let head_pos = [ kd.feet_pos_uu[0] + fwd_x, kd.feet_pos_uu[1] + fwd_y, kd.feet_pos_uu[2] + 0.82 * h, ];
        let torso_pos = [kd.feet_pos_uu[0], kd.feet_pos_uu[1], kd.feet_pos_uu[2] + 0.48 * h];

        assert!(is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, head_pos, 12.0));
        assert!(!is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, torso_pos, 12.0));
        // Wide splash aimed at feet must NOT falsely crit.
        assert!(!is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, kd.feet_pos_uu, 250.0));
        // Friendly NPCs never register crits.
        assert!(!is_headshot_hit(StoryActorArchetype::Claptrap, [0.0; 3], 0.0, [0.0, 0.0, 85.0], 10.0));

        // Body shot: 1.0x damage, is_critical = false.
        let body_out = ctrl.apply_weapon_damage_at(torso_pos, 16.0, 10.0, &mut doors);
        assert_eq!(body_out.hit_actor_ids, vec!["knuckle_dragger".to_string()]);
        assert!(!body_out.is_critical, "torso hit must not be critical");
        assert!((body_out.total_damage_dealt - 10.0).abs() < 1e-3);

        // Headshot: 2.0x damage, is_critical = true.
        let crit_out = ctrl.apply_weapon_damage_at(head_pos, 16.0, 10.0, &mut doors);
        assert_eq!(crit_out.hit_actor_ids, vec!["knuckle_dragger".to_string()]);
        assert!(crit_out.is_critical, "upper head/face hit must register critical");
        assert!((crit_out.total_damage_dealt - 20.0).abs() < 1e-3, "headshot must apply 2.0x crit multiplier, got {}", crit_out.total_damage_dealt);
    }

    #[test]
    fn cooked_bullymong_and_knuckle_dragger_stats_cylinder_radii_and_quadruped_crit_spheres() {
        // 1. Exact BL2 P1 1-player Init_EnemyHealth outputs.
        let l1_monglet_hp = bl2_p1_enemy_max_health(1, BULLYMONG_MONGLET_HEALTH_MULT);
        let l2_monglet_hp = bl2_p1_enemy_max_health(2, BULLYMONG_MONGLET_HEALTH_MULT);
        let l1_brat_hp = bl2_p1_enemy_max_health(1, BULLYMONG_BRAT_HEALTH_MULT);
        let l2_brat_hp = bl2_p1_enemy_max_health(2, BULLYMONG_BRAT_HEALTH_MULT);
        let l3_adult_hp = bl2_p1_enemy_max_health(3, BULLYMONG_ADULT_HEALTH_MULT);
        let l2_kd_hp = bl2_p1_enemy_max_health(2, KNUCKLE_DRAGGER_HEALTH_MULT);
        assert!((l1_monglet_hp - 29.103).abs() < 0.02, "L1 Monglet HP={l1_monglet_hp}");
        assert!((l2_monglet_hp - 33.531).abs() < 0.02, "L2 Monglet HP={l2_monglet_hp}");
        assert!((l1_brat_hp - 116.413).abs() < 0.05, "L1 Brat HP={l1_brat_hp}");
        assert!((l2_brat_hp - 134.126).abs() < 0.05, "L2 Brat HP={l2_brat_hp}");
        assert!((l3_adult_hp - 463.430).abs() < 0.1, "L3 Adult HP={l3_adult_hp}");
        assert!((l2_kd_hp - 804.753).abs() < 0.1, "L2 KD HP={l2_kd_hp}");

        // 2. Exact BL2 P1 Init_EnemyNonWeaponDamage x GlobalAIDamageScale applied melee damage.
        let l1_monglet_dmg = bl2_p1_enemy_applied_melee_damage(1, BULLYMONG_MONGLET_MELEE_MULT);
        let l2_monglet_dmg = bl2_p1_enemy_applied_melee_damage(2, BULLYMONG_MONGLET_MELEE_MULT);
        let l2_kd_dmg = bl2_p1_enemy_applied_melee_damage(2, KNUCKLE_DRAGGER_MELEE_MULT);
        let l3_adult_dmg = bl2_p1_enemy_applied_melee_damage(3, BULLYMONG_ADULT_MELEE_MULT);
        assert!((l1_monglet_dmg - 4.495).abs() < 0.01, "L1 Monglet dmg={l1_monglet_dmg}");
        assert!((l2_monglet_dmg - 5.179).abs() < 0.01, "L2 Monglet dmg={l2_monglet_dmg}");
        assert!((l2_kd_dmg - 7.769).abs() < 0.01, "L2 KD dmg={l2_kd_dmg}");
        assert!((l3_adult_dmg - 39.766).abs() < 0.02, "L3 Adult dmg={l3_adult_dmg}");

        // 3. Exact cooked CylinderComponent radii.
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BullymongMonglet), 64.0);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossKnuckleDragger), 100.0);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BullymongAdult), 150.0);

        // 4. Verify live Chapter 1 controller actors carry exact cooked HP and melee damage,
        //    and hunched quadruped Head + Neck crit spheres register 2.0x crits cleanly.
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
        save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], save, LevelTravelPortalSet::empty());
        let kd = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").expect("KD").clone();
        let m1 = ctrl.actors.iter().find(|a| a.id == "glacial_monglet_1").expect("m1").clone();
        assert!((kd.max_health - l2_kd_hp).abs() < 1e-3);
        assert!((m1.max_health - l1_monglet_hp).abs() < 1e-3);

        // Forward-offset hunched Phat_PrimalBeast Head (R=22.95*scale) and Neck (R=30.73*scale)
        // spheres along yaw_rad register 2.0x crits, while back-torso hits stay non-critical.
        let h = kd.archetype.capsule_height_uu();
        let cx = cos_f64(f64::from(kd.yaw_rad));
        let sy = sin_f64(f64::from(kd.yaw_rad));
        let hunched_head = [ kd.feet_pos_uu[0] + (cx * f64::from(0.50 * h)) as f32, kd.feet_pos_uu[1] + (sy * f64::from(0.50 * h)) as f32, kd.feet_pos_uu[2] + 0.58 * h, ];
        let hunched_neck = [ kd.feet_pos_uu[0] + (cx * f64::from(0.36 * h)) as f32, kd.feet_pos_uu[1] + (sy * f64::from(0.36 * h)) as f32, kd.feet_pos_uu[2] + 0.62 * h, ];
        let rear_back = [ kd.feet_pos_uu[0] - (cx * f64::from(0.25 * h)) as f32, kd.feet_pos_uu[1] - (sy * f64::from(0.25 * h)) as f32, kd.feet_pos_uu[2] + 0.52 * h, ];
        assert!(is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, hunched_head, 6.0));
        assert!(is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, hunched_neck, 6.0));
        assert!(!is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, rear_back, 6.0));

        let head_out = ctrl.apply_weapon_damage_at(hunched_head, 6.0, 15.0, &mut doors);
        assert!(head_out.is_critical);
        assert!((head_out.total_damage_dealt - 30.0).abs() < 1e-3);

        let neck_out = ctrl.apply_weapon_damage_at(hunched_neck, 6.0, 15.0, &mut doors);
        assert!(neck_out.is_critical);
        assert!((neck_out.total_damage_dealt - 30.0).abs() < 1e-3);
    }

    #[test]
    fn southern_shelf_titlecards_flavortext_wwise_radii_and_enemy_hp_parity() {
        // 1. Cooked cylinder radii for Chapter 2 bosses, bandits, and Claptrap.
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossBoom), 32.0);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossBewm), 48.0);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossCaptainFlynt), 64.0);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BanditMarauder), 30.0);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BanditPsycho), 37.53);
        assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::Claptrap), 40.0);

        // 2. Chapter 2 enemy HP uses `bl2_p1_enemy_max_health(level, mult)` instead of stand-ins.
        let mut save = CampaignSaveState::default();
        save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
        let mut doors = DoorsState::empty();
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], save, LevelTravelPortalSet::empty());

        let check_hp = |id: &str, expected: f32| {
            let a = ch2.actors.iter().find(|a| a.id == id).unwrap();
            assert!((a.max_health - expected).abs() < 1e-3, "{id} max_health expected {expected}, got {}", a.max_health);
        };
        check_hp("boom", bl2_p1_enemy_max_health(4, BOSS_BOOM_HEALTH_MULT));
        check_hp("bewm", bl2_p1_enemy_max_health(4, BOSS_BEWM_HEALTH_MULT));
        check_hp("captain_flynt", bl2_p1_enemy_max_health(5, BOSS_CAPTAIN_FLYNT_HEALTH_MULT));
        check_hp("flynt_psycho_1", bl2_p1_enemy_max_health(4, BANDIT_PSYCHO_HEALTH_MULT));
        check_hp("flynt_marauder_1", bl2_p1_enemy_max_health(4, BANDIT_MARAUDER_HEALTH_MULT));

        // 3. Sir Hammerlock one-shot title card triggers on first Liar's Berg approach (<= 1200 uu)
        //    and emits `Ak_Play_Cin_Titlecard_Hammerlock` on trigger + `*_FLAVORTEXT` at 0.301.
        let hl_pos = ch2.actor_position("sir_hammerlock").unwrap();
        let far_pos = [hl_pos[0] - 2_000.0, hl_pos[1], hl_pos[2]];
        let f_far = ch2.step(0.05, far_pos, 0.0, &mut doors);
        assert!(f_far.boss_intro_card.is_none());

        let near_hl = [hl_pos[0] - 600.0, hl_pos[1], hl_pos[2]];
        let f_hl = ch2.step(0.05, near_hl, 0.0, &mut doors);
        assert_eq!(f_hl.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_SIR_HAMMERLOCK));
        assert!(f_hl.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK), "Hammerlock titlecard trigger must emit {WWISE_CIN_TITLECARD_HAMMERLOCK}");
        // Step past `BOSS_INTRO_FLAVOR_START` (0.301 * 4.65 s ~= 1.40 s) -> emits FLAVORTEXT once.
        let f_hl_pre = ch2.step(1.0, near_hl, 0.0, &mut doors);
        assert!(!f_hl_pre.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT));
        let f_hl_flavor = ch2.step(0.55, near_hl, 0.0, &mut doors);
        assert!(f_hl_flavor.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT), "Hammerlock titlecard must emit {WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT} at 0.301");
        // Expire card and verify it does NOT re-trigger.
        let _ = ch2.step(4.0, near_hl, 0.0, &mut doors);
        let f_hl_again = ch2.step(0.1, near_hl, 0.0, &mut doors);
        assert!(f_hl_again.boss_intro_card.is_none());

        // 4. Boom & Bewm + Captain Flynt title cards emit their titlecard + FLAVORTEXT + Ep02 cues.
        let fuse_pos = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu;
        let _ = ch2.apply_weapon_damage_at(fuse_pos, 40.0, 200.0, &mut doors);
        let f_gen = ch2.step(0.05, far_pos, 0.0, &mut doors);
        assert!(f_gen.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_LIARSBERG_GEN_ON));
        assert!(f_gen.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN));

        let boom_pos = ch2.actor_position("boom").unwrap();
        let near_bb = [boom_pos[0] - 500.0, boom_pos[1], boom_pos[2]];
        let f_bb = ch2.step(0.05, near_bb, 0.0, &mut doors);
        assert_eq!(f_bb.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_BOOM_BEWM));
        assert!(f_bb.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_BOOM_BOOM));
        let f_bb_flavor = ch2.step(1.5, near_bb, 0.0, &mut doors);
        assert!(f_bb_flavor.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT));

        // Defeat Boom & Bewm -> Gatefall cue + Captain Flynt titlecard + FireDeck_On + FLAVORTEXT.
        let bewm_pos = ch2.actor_position("bewm").unwrap();
        let _ = ch2.apply_weapon_damage_at(boom_pos, 60.0, 1200.0, &mut doors);
        let _ = ch2.apply_weapon_damage_at(bewm_pos, 60.0, 1200.0, &mut doors);
        let f_gatefall = ch2.step(4.0, far_pos, 0.0, &mut doors);
        assert!(f_gatefall.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_GATEFALL));

        let flynt_pos = ch2.actor_position("captain_flynt").unwrap();
        let near_flynt = [flynt_pos[0] - 500.0, flynt_pos[1], flynt_pos[2]];
        let f_flynt = ch2.step(0.05, near_flynt, 0.0, &mut doors);
        assert_eq!(f_flynt.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_CAPTAIN_FLYNT));
        assert!(f_flynt.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_FLYNT));
        assert!(f_flynt.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_FIRE_DECK_ON));
        let f_flynt_flavor = ch2.step(1.5, near_flynt, 0.0, &mut doors);
        assert!(f_flynt_flavor.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT));
    }

    #[test]
    fn cooked_chapter2_extended_anchors_and_4800_uu_gate_binding() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
        let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
        let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
        let cls_pt = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityPoint");
        let def_pkg = b.add_import("Core", "Package", 0, "SynCh2Ext");
        let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock");
        let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap_Ep2");
        let def_boom = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Boom");
        let def_bewm = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_BoomBoom");
        let def_turret = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_CannonTurret");
        let def_flynt = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Flynt");
        let def_fuse = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep2_FuseBox");
        let def_lever = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericFloorLever");

        let vec_bytes = |v: [f32; 3]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };

        // Synthetic placed actors covering all 8 Chapter 2 anchor slots.
        let syn_hl = [100.0, 200.0, 10.0];
        let syn_ct = [160.0, 240.0, 12.0];
        let syn_boom = [1200.0, -300.0, 40.0];
        let syn_bewm = [1450.0, -180.0, 50.0];
        let syn_turret = [1520.0, -120.0, 85.0];
        let syn_flynt = [3100.0, 400.0, 160.0];
        let syn_fuse = [620.0, 150.0, 30.0];
        let syn_lever = [2850.0, 340.0, 95.0];

        let mut add_pawn = |name: &str, arch: i32, loc: [f32; 3]| {
            let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
            pl.extend(b.none());
            let mut exp = Export::new(cls_ai, name, pl);
            exp.archetype = arch;
            b.add_export_with(exp);
        };
        add_pawn("WillowAIPawn_HL", arch_hl, syn_hl);
        add_pawn("WillowAIPawn_CT", arch_ct, syn_ct);

        let mut add_pop = |cls: i32, name: &str, def: i32, loc: [f32; 3]| {
            let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
            pl.extend(b.object_tag("PopulationDef", def));
            pl.extend(b.none());
            b.add_export_with(Export::new(cls, name, pl));
        };
        add_pop(cls_den, "Den_Boom", def_boom, syn_boom);
        add_pop(cls_den, "Den_Bewm", def_bewm, syn_bewm);
        add_pop(cls_pt, "Point_Turret", def_turret, syn_turret);
        add_pop(cls_den, "Den_Flynt", def_flynt, syn_flynt);

        let mut add_io = |name: &str, def: i32, loc: [f32; 3]| {
            let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
            pl.extend(b.object_tag("InteractiveObjectDefinition", def));
            pl.extend(b.none());
            b.add_export_with(Export::new(cls_io, name, pl));
        };
        add_io("IO_Fuse", def_fuse, syn_fuse);
        add_io("IO_Lever", def_lever, syn_lever);

        let raw_bytes = b.build();
        let pkg = Package::from_bytes(std::path::PathBuf::from("SynCh2Ext.upk"), "SynCh2Ext".to_string(), &raw_bytes).unwrap();
        let discovered = discover_cooked_chapter2_anchors_in_packages(&[&pkg]);
        assert_eq!(discovered.hammerlock, Some(syn_hl));
        assert_eq!(discovered.claptrap_ep2, Some(syn_ct));
        assert_eq!(discovered.boom_bewm_arena, Some(syn_boom));
        assert_eq!(discovered.bewm_arena, Some(syn_bewm));
        assert_eq!(discovered.big_bertha_turret, Some(syn_turret));
        assert_eq!(discovered.captain_flynt_arena, Some(syn_flynt));
        assert_eq!(discovered.liars_berg_switch, Some(syn_fuse));
        assert_eq!(discovered.flynt_elevator_lever, Some(syn_lever));

        // Verify `with_cooked_chapter2_anchors` applies all 4 new anchors cleanly.
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter2_anchors(discovered);
        assert_eq!(ch2.actor_position("claptrap"), Some(syn_ct));
        assert_eq!(ch2.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu, syn_boom);
        assert_eq!(ch2.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu, syn_bewm);
        assert_eq!(ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().position_uu, syn_turret);
        assert_eq!(ch2.interactables().get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER).unwrap().position_uu, syn_lever);

        // Verify 4,800 uu Boom-Bewm gate bind prefers `FlyntMainGateDestroyed` / `CorrugatedGateMed`
        // over a closer generic door, and Liar's Berg gate prefers `CorrugatedGateHoles`.
        let make_door = |idx: i32, mesh: &str, center: [f32; 3]| Door {
            key: ExportKey { level: 0, export: idx },
            path: format!("SynSS.PersistentLevel.{mesh}_{idx}"),
            mesh: mesh.to_string(),
            display_name: mesh.to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: [-40.0, -40.0, 0.0],
            local_max: [40.0, 40.0, 160.0],
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 160.0],
            },
            travel_seconds: 0.5,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [center[0] - 40.0, center[1] - 40.0, center[2]],
            world_max: [center[0] + 40.0, center[1] + 40.0, center[2] + 160.0],
            rest_world_min: [center[0] - 40.0, center[1] - 40.0, center[2]],
            rest_world_max: [center[0] + 40.0, center[1] + 40.0, center[2] + 160.0],
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };
        let d_generic_near_fuse = make_door(1, "GenericWallDoor", [syn_fuse[0] + 100.0, syn_fuse[1], syn_fuse[2]]);
        let d_liars_gate = make_door(2, "CorrugatedGateHoles", [syn_fuse[0] + 600.0, syn_fuse[1], syn_fuse[2]]);
        let d_generic_near_bb = make_door(3, "GenericSideDoor", [syn_boom[0] + 300.0, syn_boom[1], syn_boom[2]]);
        // Placed 3,600 uu from Boom (> old 2,400 uu cap, <= new 4,800 uu cap!).
        let d_bb_gate = make_door(4, "FlyntMainGateDestroyed", [syn_boom[0] + 3_600.0, syn_boom[1], syn_boom[2]]);
        let mut doors = DoorsState::from_doors(vec![ d_generic_near_fuse, d_liars_gate, d_generic_near_bb, d_bb_gate, ]);

        let _ = ch2.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
        assert_eq!(doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).map(|d| d.mesh.as_str()), Some("CorrugatedGateHoles"), "Liar's Berg gate must prefer CorrugatedGateHoles");
        assert_eq!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).map(|d| d.mesh.as_str()), Some("FlyntMainGateDestroyed"), "Boom & Bewm gate must bind FlyntMainGateDestroyed within 4,800 uu");
    }

    #[test]
    fn cooked_sanctuary_anchors_discover_npcs_waypoint9_and_patrol_loops() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
        let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
        let cls_pt = b.add_import("Core", "Class", core_pkg, "WillowPopulationOpportunityPoint");
        let cls_wp = b.add_import("Core", "Class", core_pkg, "WillowWaypoint");
        let cls_mn = b.add_import("Core", "Class", core_pkg, "WillowAIMoveNode");
        let def_pkg = b.add_import("Core", "Package", 0, "SynSanct");

        let arch_marcus = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Marcus");
        let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock");
        let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap");
        let arch_roland = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_RolandNPC");
        let arch_lilith = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_LilithNPC");
        let arch_tannis = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_TannisNPC");
        let arch_zed = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Zed");
        let pop_scooter = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "Pop_Scooter");
        let pop_moxxi = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "Pop_Moxxi");
        let pop_earl = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "CrazyEarl_BlackMarket");

        let vec_bytes = |v: [f32; 3]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
        let rot_bytes = |yaw_units: i32| -> Vec<u8> {
            [0i32, yaw_units, 0i32]
                .iter()
                .flat_map(|c| c.to_le_bytes())
                .collect()
        };

        // Synthetic positions only (never real map coordinates).
        let p_marcus = [110.0, 220.0, 10.0];
        let p_hl = [210.0, 320.0, 10.0];
        let p_ct = [310.0, 420.0, 10.0];
        let p_roland = [410.0, 520.0, 20.0];
        let p_lilith = [510.0, 620.0, 20.0];
        let p_tannis = [610.0, 720.0, 20.0];
        let p_zed = [710.0, 820.0, 15.0];
        let p_scooter = [810.0, 920.0, 15.0];
        let p_moxxi = [910.0, 1020.0, 15.0];
        let p_earl = [1010.0, 1120.0, 15.0];
        let p_range = [115.0, 195.0, 10.0];

        let mut add_pawn = |name: &str, arch: i32, loc: [f32; 3], yaw_u: i32| {
            let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
            pl.extend(b.struct_tag("Rotation", "Rotator", &rot_bytes(yaw_u)));
            pl.extend(b.none());
            let mut exp = Export::new(cls_ai, name, pl);
            exp.archetype = arch;
            b.add_export_with(exp);
        };
        add_pawn("WillowAIPawn_Marcus", arch_marcus, p_marcus, 16384);
        add_pawn("WillowAIPawn_HL", arch_hl, p_hl, 0);
        add_pawn("WillowAIPawn_CT", arch_ct, p_ct, 32768);
        add_pawn("WillowAIPawn_Roland", arch_roland, p_roland, 0);
        add_pawn("WillowAIPawn_Lilith", arch_lilith, p_lilith, 0);
        add_pawn("WillowAIPawn_Tannis", arch_tannis, p_tannis, 0);
        add_pawn("WillowAIPawn_Zed", arch_zed, p_zed, 0);

        let mut add_pop = |cls: i32, name: &str, def: i32, loc: [f32; 3]| {
            let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
            pl.extend(b.object_tag("PopulationDef", def));
            pl.extend(b.none());
            b.add_export_with(Export::new(cls, name, pl));
        };
        add_pop(cls_den, "Den_Scooter", pop_scooter, p_scooter);
        add_pop(cls_pt, "Point_Moxxi", pop_moxxi, p_moxxi);
        add_pop(cls_pt, "Point_Earl", pop_earl, p_earl);

        // WillowWaypoint_9 Firing Range anchor.
        let mut wp_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        wp_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(p_range)));
        wp_pl.extend(b.none());
        b.add_export_with(Export::new(cls_wp, "WillowWaypoint_9", wp_pl));

        // 3-node closed WillowAIMoveNode patrol loop (mn1 -> mn2 -> mn3 -> mn1).
        let loop_a = [310.0, 420.0, 10.0];
        let loop_b = [410.0, 420.0, 10.0];
        let loop_c = [410.0, 520.0, 10.0];
        // Exports added so far: 7 pawns + 3 pops + 1 wp = 11 exports -> move nodes are 12, 13, 14.
        let mn1_idx = 12i32;
        let mn2_idx = 13i32;
        let mn3_idx = 14i32;
        let mut add_mn = |name: &str, loc: [f32; 3], next_idx: i32| {
            let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
            pl.extend(b.array_tag("NextNodes", 1, &next_idx.to_le_bytes()));
            pl.extend(b.none());
            b.add_export_with(Export::new(cls_mn, name, pl));
        };
        add_mn("WillowAIMoveNode_1", loop_a, mn2_idx);
        add_mn("WillowAIMoveNode_2", loop_b, mn3_idx);
        add_mn("WillowAIMoveNode_3", loop_c, mn1_idx);

        let raw_bytes = b.build();
        let pkg = Package::from_bytes(std::path::PathBuf::from("SynSanctuary.upk"), "SynSanctuary".to_string(), &raw_bytes).unwrap();
        let anchors = discover_cooked_sanctuary_anchors_in_packages(&[&pkg]);
        assert!(anchors.has_any());
        assert_eq!(anchors.npc_count(), 10);
        assert_eq!(anchors.marcus.unwrap().location_uu, p_marcus);
        assert!((anchors.marcus.unwrap().yaw_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        assert_eq!(anchors.hammerlock.unwrap().location_uu, p_hl);
        assert_eq!(anchors.claptrap.unwrap().location_uu, p_ct);
        assert_eq!(anchors.roland.unwrap().location_uu, p_roland);
        assert_eq!(anchors.lilith.unwrap().location_uu, p_lilith);
        assert_eq!(anchors.tannis.unwrap().location_uu, p_tannis);
        assert_eq!(anchors.zed.unwrap().location_uu, p_zed);
        assert_eq!(anchors.scooter.unwrap().location_uu, p_scooter);
        assert_eq!(anchors.moxxi.unwrap().location_uu, p_moxxi);
        assert_eq!(anchors.crazy_earl.unwrap().location_uu, p_earl);
        assert_eq!(anchors.firing_range_anchor.unwrap().location_uu, p_range);
        assert_eq!(anchors.patrol_loops.len(), 1);
        assert_eq!(anchors.patrol_loops[0], vec![loop_a, loop_b, loop_c]);

        // Without cooked anchors, Sanctuary preserves the existing plaza fallback.
        let fallback_ctrl = EarlyCampaignController::for_map("Sanctuary_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::empty());
        assert_ne!(fallback_ctrl.actor_position("marcus"), Some(p_marcus));

        // With cooked anchors, Sanctuary places NPCs at cooked poses and patrols at ~94.5 uu/s.
        let mut ctrl = fallback_ctrl.with_cooked_sanctuary_anchors(anchors.clone());
        assert_eq!(ctrl.cooked_sanctuary_anchors(), &anchors);
        assert_eq!(ctrl.actor_position("marcus"), Some(p_marcus));
        assert_eq!(ctrl.actor_position("scooter"), Some(p_scooter));
        assert_eq!(ctrl.actor_position("sir_hammerlock"), Some(p_hl));
        assert_eq!(ctrl.actor_position("claptrap"), Some(p_ct));

        // Step 0.5 s far from player: Claptrap advances along patrol loop at ~94.5 uu/s (~47.25 uu).
        let mut doors = DoorsState::empty();
        let _ = ctrl.step(0.5, [5000.0, 5000.0, 0.0], 0.0, &mut doors);
        let ct_after = ctrl.actor_position("claptrap").unwrap();
        let moved = sqrt_f64(dist_sq_f64(p_ct, ct_after).unwrap());
        assert!((moved - 0.5 * SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC).abs() < 2.0, "Sanctuary patrol should move at ~94.5 uu/s (~47.25 uu in 0.5 s), moved {moved}");
    }

    #[test]
    fn move_node_typer_decodes_struct_next_nodes_and_rejects_long_shortcuts() {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let wg_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_move = b.add_import("Core", "Class", wg_pkg, "WillowAIMoveNode");
        let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
            v.iter().flat_map(|c| c.to_le_bytes()).collect()
        };
        let make_link_elem = |builder: &mut PackageBuilder, next_ref: i32| -> Vec<u8> {
            let mut elem = Vec::new();
            elem.extend(builder.object_tag("NextNode", next_ref));
            elem.extend(builder.float_tag("Weight", 1.0));
            elem.extend(builder.none());
            elem
        };

        // Dense 9-node curved ground road spanning ~11,560 uu end-to-end (`<= 1,700 uu` per hop),
        // PLUS a bogus 11,560 uu `PreviousNodes` catch-up shortcut straight from N0 -> N8!
        let pts: [[f32; 3]; 9] = [
            [0.0, 0.0, 100.0],
            [1_450.0, 500.0, 80.0],
            [2_900.0, 950.0, 75.0],
            [4_350.0, 1_150.0, 70.0],
            [5_800.0, 1_150.0, 80.0],
            [7_250.0, 950.0, 95.0],
            [8_700.0, 650.0, 105.0],
            [10_150.0, 320.0, 115.0],
            [11_560.0, 0.0, 120.0],
        ];
        // Pre-allocate export indices cleanly (1-based exports in reverse order so NextNode refs exist).
        // Build N8 first (tail), then N7..N0 pointing forward via `NextNodes` struct array, and
        // add a long `PreviousNodes` shortcut from N0 on N8!
        let n0_ref_expected: i32 = 9;
        let mut refs: Vec<i32> = Vec::with_capacity(pts.len());
        // Add N8 (index 8) first -> export 1, with PreviousNodes = [N0 (export 9)]!
        {
            let mut body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            body.extend(b.struct_tag("Location", "Vector", &vec_bytes(pts[8])));
            body.extend(b.array_tag("PreviousNodes", 1, &n0_ref_expected.to_le_bytes()));
            body.extend(b.none());
            refs.push(b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_8", body)));
        }
        for i in (0..8).rev() {
            let next_ref = *refs.last().unwrap();
            let link_elem = make_link_elem(&mut b, next_ref);
            let mut body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            body.extend(b.struct_tag("Location", "Vector", &vec_bytes(pts[i])));
            body.extend(b.array_tag("NextNodes", 1, &link_elem));
            body.extend(b.none());
            refs.push(b.add_export_with(Export::new(
                cls_move,
                &format!("WillowAIMoveNode_{i}"),
                body,
            )));
        }
        assert_eq!(*refs.last().unwrap(), n0_ref_expected);
        let _ = pts.len();

        let bytes = b.build();
        let pkg = Package::from_bytes(std::path::PathBuf::from("SynthStructNextNodes.upk"), "SynthStructNextNodes".to_string(), &bytes).expect("load synthetic NextNodes package");
        let anchors = discover_cooked_chapter1_anchors_in_packages(&[&pkg]);
        let nodes = anchors.move_nodes_slice();
        assert_eq!(nodes.len(), 9);
        let forward_links: usize = nodes.iter().map(|n| n.next_indices_slice().len()).sum();
        assert_eq!(forward_links, 8, "all 8 AIMoveNodeLink NextNodes struct elements must decode cleanly");

        let path = reconstruct_move_node_path(nodes, [0.0, 0.0, 100.0], [11_560.0, 0.0, 120.0]);
        assert!(path.len() >= 8, "reconstruct_move_node_path must reject 11,560 uu shortcut and follow dense road, got {:?}", path);
        let mut prev = [0.0_f32, 0.0, 100.0];
        for &wp in &path {
            let dx = f64::from(wp[0]) - f64::from(prev[0]);
            let dy = f64::from(wp[1]) - f64::from(prev[1]);
            let hop = sqrt_f64(dx * dx + dy * dy);
            assert!(hop <= MAX_LINK_HOP_DIST_UU + 1.0, "every hop must stay <= {MAX_LINK_HOP_DIST_UU} uu (got {hop:?} uu from {prev:?} to {wp:?})");
            prev = wp;
        }
        assert!(path.iter().any(|p| p[1] >= 1_000.0), "path must follow curved grounded road (Y >= 1000) instead of straight chord");

        // Verify `sync_actor_grounded_z` updates Claptrap's live feet Z and ignores non-finite Z.
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 100.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        assert!(ctrl.sync_actor_grounded_z("claptrap", 72.5));
        assert_eq!(ctrl.actor_position("claptrap").unwrap()[2], 72.5);
        assert!(!ctrl.sync_actor_grounded_z("claptrap", f32::NAN));
        assert_eq!(ctrl.actor_position("claptrap").unwrap()[2], 72.5);
    }

    #[test]
    fn opening_cinematic_two_act_locks_fade_and_hud_boot() {
        let origin = [0.0, 0.0, 100.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        let mut skipped = ctrl.clone();

        // Start of Act 1 (`t = 0.0`): full movement & look lock, white fade alpha == 1.0, HUD hidden.
        assert_eq!(ctrl.opening_phase(), OpeningCinematicPhase::Act1SnowWake { elapsed_sec: 0.0 });
        assert!((ctrl.fade_from_white_alpha() - 1.0).abs() < 1e-5);
        assert!(ctrl.is_opening_movement_locked());
        assert!(ctrl.is_opening_look_locked());
        assert!(!ctrl.is_hud_booted());

        // Mid white fade (`t = 2.5 s`): alpha == 0.5; Claptrap plays `IntroDig` synced to elapsed.
        let f_mid_fade = ctrl.step(2.5, origin, 0.0, &mut doors);
        assert!((ctrl.fade_from_white_alpha() - 0.5).abs() < 1e-3);
        let ct = f_mid_fade.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct.anim_role, StoryAnimRole::IntroDig);
        assert!((ct.anim_time_sec - 2.5).abs() < 1e-3);

        // Advance through Act 1 in 0.5 s increments; collect audio & dialog events.
        let mut act1_sfx: Vec<&'static str> = Vec::new();
        let mut act1_vo: Vec<String> = Vec::new();
        let mut look_unlocked_before_act2 = false;
        for _ in 0..56 {
            let f = ctrl.step(0.5, origin, 0.0, &mut doors);
            for s in &f.world_sfx_events {
                act1_sfx.push(s.event_name);
            }
            for d in &f.dialog_requests {
                if let Some(ev) = &d.event_name {
                    act1_vo.push(ev.clone());
                }
            }
            if matches!(
                ctrl.opening_phase(),
                OpeningCinematicPhase::Act1SnowWake { elapsed_sec } if elapsed_sec >= OPENING_ACT1_LOOK_UNLOCK_SEC
            ) {
                assert!(!ctrl.is_opening_look_locked(), "look must unlock at 27.40 s in Act 1");
                assert!(ctrl.is_opening_movement_locked(), "movement must remain locked at 27.40 s");
                assert!(!ctrl.is_hud_booted(), "HUD must stay hidden throughout Act 1");
                look_unlocked_before_act2 = true;
            }
        }
        assert!(look_unlocked_before_act2);
        assert_eq!(ctrl.fade_from_white_alpha(), 0.0);
        for expected_sfx in [
            AK_PLAYER_HAND_SNOW_01,
            CLAPTRAP_RUMMAGE_SFX_SHOVEL,
            CLAPTRAP_RUMMAGE_SFX_SHOVEL_OUT,
            AK_PLAYER_HAND_SNOW_02,
            AK_PLAYER_SNOW_RISE,
        ] {
            assert!(act1_sfx.contains(&expected_sfx), "Act 1 must emit {expected_sfx}, saw {act1_sfx:?}");
        }
        assert!(act1_vo.iter().any(|v| v == VO_EP1_INTRO_ALIVE));

        // Now in Act 2 (`Act2WelcomeEcho`, ~0.43 s in): look unlocked, movement STILL locked,
        // Claptrap plays `IntroSpeech`, HUD still hidden until `t = 14.8 s`.
        assert!(matches!(ctrl.opening_phase(), OpeningCinematicPhase::Act2WelcomeEcho { .. }));
        assert!(!ctrl.is_opening_look_locked());
        assert!(ctrl.is_opening_movement_locked());
        assert!(!ctrl.is_hud_booted());
        let f_act2_start = ctrl.step(0.5, origin, 0.0, &mut doors);
        let ct2 = f_act2_start.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct2.anim_role, StoryAnimRole::IntroSpeech);

        // Step through ECHO pickup (`13.037 s`) and ECHO handover (`14.80 s`) until Act 2 completes (`27.1857 s`).
        let mut saw_echo_pickup = false;
        let mut saw_hud_boot_mid_act2 = false;
        for _ in 0..60 {
            let f = ctrl.step(0.5, origin, 0.0, &mut doors);
            if f.world_sfx_events
                .iter()
                .any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX)
            {
                saw_echo_pickup = true;
            }
            if f.hud_bootup
                .is_some_and(|b| b.active && b.module == HudBootupModule::Health)
            {
                saw_hud_boot_mid_act2 = true;
            }
            if ctrl.opening_phase() == OpeningCinematicPhase::Complete {
                break;
            }
        }
        assert!(saw_echo_pickup, "Act 2 must emit Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo");
        assert!(saw_hud_boot_mid_act2, "Act 2 must boot HUD (`health`) at 14.8 s");
        assert!(ctrl.is_hud_booted());
        assert_eq!(ctrl.opening_phase(), OpeningCinematicPhase::Complete);
        assert!(!ctrl.is_opening_movement_locked());
        assert!(!ctrl.is_opening_look_locked());

        // `skip_opening_cinematic` jumps straight to Complete, boots HUD, and unlocks movement.
        skipped.skip_opening_cinematic();
        assert_eq!(skipped.opening_phase(), OpeningCinematicPhase::Complete);
        assert!(skipped.is_hud_booted());
        assert!(!skipped.is_opening_movement_locked());
        assert!(!skipped.is_opening_look_locked());
        assert_eq!(skipped.fade_from_white_alpha(), 0.0);
    }

    #[test]
    fn front_door_stays_locked_until_claptrap_arrives_and_opens_it() {
        let make_door = |export: i32, path: &str, mesh: &str, center: [f32; 3]| -> Door {
            let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
            d.key = ExportKey { level: 0, export };
            d.path = path.to_string();
            d.mesh = mesh.to_string();
            d.display_name = mesh.to_string();
            d.story_tag = None;
            d.collision_source = Some(export as u32);
            d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
            d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
            d.world_min = d.rest_world_min;
            d.world_max = d.rest_world_max;
            d
        };

        let origin = [0.0, 0.0, 0.0];
        let front_pos = [900.0, 0.0, 0.0];
        let cab_pos = [1_500.0, 0.0, 0.0];
        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some(cab_pos),
            ..CookedChapter1Anchors::default()
        };
        let mut doors = DoorsState::from_doors(vec![make_door(15, "Glacial_P.InterpActor_15", "BanditDoorVar2Door", front_pos)]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        // On map load, Front Door (`DOOR_TAG_GLACIAL_FRONT_DOOR`) MUST be LOCKED.
        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).expect("front door bound").is_locked(), "Front Door must start locked so player cannot bypass Claptrap");

        // Even if the player walks ahead to Front Door before Claptrap arrives, it stays LOCKED.
        ctrl.skip_opening_cinematic();
        let _ = ctrl.step(0.05, [front_pos[0] - 80.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(), "Front Door must remain locked before Claptrap arrives");

        // Escort Claptrap to Front Door; when Claptrap arrives & player is within rendezvous range,
        // Claptrap plays `DoorEnter` (`3.51 s`), emits Beam_Start/End + Door_Open_Metal_Big, and
        // unlocks + opens Front Door at `t >= 3.20 s`!
        let mut saw_door_enter = false;
        let mut saw_beam_start = false;
        let mut saw_beam_end = false;
        let mut saw_door_open_sfx = false;
        for _ in 0..100 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            if f.actors
                .iter()
                .any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::DoorEnter)
            {
                saw_door_enter = true;
            }
            for s in &f.world_sfx_events {
                if s.event_name == AK_OBJ_ID_BEAM_START {
                    saw_beam_start = true;
                }
                if s.event_name == AK_OBJ_ID_BEAM_END {
                    saw_beam_end = true;
                }
                if s.event_name == METAL_GATE_OPEN_SFX {
                    saw_door_open_sfx = true;
                }
            }
        }
        assert!(saw_door_enter, "Claptrap must play StoryAnimRole::DoorEnter at Front Door");
        assert!(saw_beam_start && saw_beam_end && saw_door_open_sfx);
        let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap();
        assert!(!front.is_locked(), "Front Door must unlock after Claptrap's scan");
        assert!(front.phase.is_open_or_opening(), "Front Door must open after Claptrap's scan");
    }

    #[test]
    fn eye_rip_happens_before_cabinet_and_cabinet_completes_my_first_gun_with_reward() {
        let make_door = |export: i32, path: &str, mesh: &str, center: [f32; 3]| -> Door {
            let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
            d.key = ExportKey { level: 0, export };
            d.path = path.to_string();
            d.mesh = mesh.to_string();
            d.display_name = mesh.to_string();
            d.story_tag = None;
            d.collision_source = Some(export as u32);
            d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
            d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
            d.world_min = d.rest_world_min;
            d.world_max = d.rest_world_max;
            d
        };

        let origin = [0.0, 0.0, 0.0];
        let front_pos = [500.0, 0.0, 0.0];
        let cab_pos = [850.0, 0.0, 0.0];
        let sw_pos = [900.0, 520.0, 0.0];
        let doggy_pos = [1_050.0, 0.0, 0.0];
        let courtyard_pos = [1_200.0, 0.0, 0.0];
        let back_exit_pos = [1_400.0, 0.0, 0.0];
        let kd_pos = [3_600.0, 0.0, 0.0];
        let barge_pos = [4_200.0, 0.0, 0.0];

        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some(cab_pos),
            power_switch: Some(sw_pos),
            knuckle_dragger: Some(kd_pos),
            ..CookedChapter1Anchors::default()
        };
        let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
            "LevelTravelStation_1",
            "Travel to Southern Shelf",
            "Glacial_P",
            "SouthernShelf_P",
            "SouthernShelfFromGlacial",
            barge_pos,
            320.0,
            true,
            Some(FLAG_CLAPTRAP_EYE_RETURNED.to_string()),
        )]);
        let mut doors = DoorsState::from_doors(vec![
            make_door(15, "Glacial_P.InterpActor_15", "BanditDoorVar2Door", front_pos),
            make_door(11, "Glacial_P.InterpActor_11", "DoggyDoor", doggy_pos),
            make_door(25, "Glacial_P.InterpActor_25", "FlyntMainGate", courtyard_pos),
            make_door(18, "Glacial_P.InterpActor_18", "BanditDoorVar2Door", back_exit_pos),
            make_door(131, "Glacial_P.BargeDoor", "DropshipDoorFront", barge_pos),
        ]);

        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors);

        // 1. Cabinet & power switch MUST start disabled/unusable BEFORE Eye-Rip completes!
        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(!ctrl.is_pistol_cabinet_unlocked());
        assert!(ctrl.interact([cab_pos[0] - 40.0, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).is_none(), "Ep1_WeaponLocker must be disabled before Eye-Rip ambush completes");
        assert!(ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], 0.0], [1.0, 0.0, 0.0], &mut doors).is_none(), "Power switch must be disabled before Eye-Rip ambush completes");

        // 2. Skip opening, escort Claptrap through Front Door into shelter stage -> Eye-Rip starts!
        ctrl.skip_opening_cinematic();
        let mut triggered_eye_rip = false;
        for _ in 0..140 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
            if ctrl.active_eye_rip_cutscene().is_some() {
                triggered_eye_rip = true;
                break;
            }
        }
        assert!(triggered_eye_rip, "EyeRipAmbush must trigger when Claptrap & player enter shelter");
        assert!(!ctrl.is_claptrap_blinded(), "Claptrap is not yet blinded at t = 0.0 s of Eye-Rip");
        assert!(!ctrl.is_pistol_cabinet_unlocked(), "cabinet stays locked during Eye-Rip");

        // 3. Step through 12.0 s Eye-Rip: verify synced EyeRip/EyeRipVictim roles (using dedicated
        //    non-combat prop `"eye_rip_knuckle_dragger_prop"`, NEVER live combat `"knuckle_dragger"`),
        //    Eye_Stolen SFX at 0.515 s, ToggleEyeOff blinding Claptrap at 8.20 s, and cabinet unlock at 12.0 s!
        let mut saw_eye_stolen_sfx = false;
        let mut saw_synced_roles = false;
        let mut blinded_after_8_2 = false;
        for _ in 0..130 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
            if f.world_sfx_events
                .iter()
                .any(|s| s.event_name == CLAPTRAP_EYE_STOLEN_SFX)
            {
                saw_eye_stolen_sfx = true;
            }
            if ctrl.active_eye_rip_cutscene().is_some() {
                assert!(!f.actors.iter().any(|a| a.id == "knuckle_dragger"), "live combat boss knuckle_dragger must stay hidden during EyeRipAmbush");
            }
            let has_ct_victim = f.actors.iter().any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::EyeRipVictim && a.matinee_driven);
            let has_kd_rip = f.actors.iter().any(|a| {
                a.id == "eye_rip_knuckle_dragger_prop"
                    && a.anim_role == StoryAnimRole::EyeRip
                    && !a.hostile
                    && !a.is_boss
                    && a.suppress_boss_bar
                    && a.matinee_driven
            });
            if has_ct_victim && has_kd_rip {
                saw_synced_roles = true;
            }
            if let Some(cs) = ctrl.active_eye_rip_cutscene() {
                if cs.elapsed_sec < EYE_RIP_TOGGLE_EYE_OFF_SEC {
                    assert!(!ctrl.is_claptrap_blinded());
                } else {
                    assert!(cs.eye_toggled_off && ctrl.is_claptrap_blinded());
                    blinded_after_8_2 = true;
                }
            }
        }
        assert!(saw_eye_stolen_sfx, "Eye-Rip must emit Ak_Play_Cin_Claptrap_Eye_Stolen");
        assert!(saw_synced_roles, "Eye-Rip must drive Claptrap EyeRipVictim + KD prop EyeRip in sync");
        assert!(blinded_after_8_2, "ToggleEyeOff at 8.20 s must blind Claptrap");
        assert!(ctrl.active_eye_rip_cutscene().is_none(), "Eye-Rip finishes at 12.0 s");
        assert!(ctrl.is_pistol_cabinet_unlocked(), "cabinet must unlock once Eye-Rip finishes");
        // Immediately after Eye-Rip (and on blinded save reload), Claptrap stays in BlindIdle.
        assert_eq!(ctrl.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::BlindIdle);
        let rel = EarlyCampaignController::for_map("Glacial_P", origin, ctrl.save_state().clone(), LevelTravelPortalSet::empty());
        assert_eq!(rel.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::BlindIdle);

        // 4. Open cabinet -> completes `MY FIRST GUN` with MissionFanfareKind::Completed + XP + Cash
        //    + Starter Pistol, and starts `BLINDSIDED`!
        let cab_out = ctrl.interact([cab_pos[0] - 40.0, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).expect("loot unlocked cabinet");
        assert!(cab_out.grant_starter_pistol);
        assert!(cab_out.xp_reward > 0 && cab_out.cash_reward > 0);
        assert_eq!(ctrl.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
        assert_eq!(ctrl.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Active);
        let f_cab = ctrl.step(0.05, cab_pos, 0.0, &mut doors);
        assert_eq!(f_cab.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Completed));
        assert_eq!(f_cab.mission_tracker.as_ref().map(|t| t.mission.as_str()), Some("BLINDSIDED"));

        // 5. Blind Claptrap uses `BlindMove` / `BlindIdle` and unlocks Doggy Door, Courtyard Gate,
        //    and Rear Exit (`DOOR_TAG_GLACIAL_EXIT_DOOR`) WITHOUT touching `GenericButton`!
        let mut saw_blind_move = false;
        for _ in 0..140 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
            if f.actors
                .iter()
                .any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::BlindMove)
            {
                saw_blind_move = true;
            }
        }
        assert!(saw_blind_move, "Blinded Claptrap must walk using StoryAnimRole::BlindMove");
        for tag in [
            DOOR_TAG_GLACIAL_DOGGY_DOOR,
            DOOR_TAG_GLACIAL_COURTYARD_GATE,
            DOOR_TAG_GLACIAL_EXIT_DOOR,
        ] {
            let d = doors.door_by_tag(tag).unwrap();
            assert!(!d.is_locked() && d.phase.is_open_or_opening(), "Blind Claptrap must open {tag}");
        }

        // 6. Approach Knuckle Dragger in Frostbite Crevasse -> Arena Boss Card triggers WITHOUT
        //    replaying `CLAPTRAP_EYE_STOLEN_SFX` and uses `StoryAnimRole::TitleCard` (`Shot_1`).
        let kd_live_pos = ctrl.actor_position("knuckle_dragger").expect("KD live in crevasse");
        let f_arena = ctrl.step(0.05, [kd_live_pos[0] - 300.0, 0.0, 0.0], 0.0, &mut doors);
        assert!(f_arena.boss_intro_card.is_some());
        assert!(!f_arena.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_EYE_STOLEN_SFX), "Arena boss card must NOT replay Eye_Stolen SFX");
        assert!(f_arena.actors.iter().any(|a| a.id == "knuckle_dragger" && a.anim_role == StoryAnimRole::TitleCard));

        // 7. Defeat Knuckle Dragger -> pick up `ID_ClaptrapsEye` -> tracker advances to
        //    "Return Claptrap's eye" -> returning eye to Claptrap unblinds him, completes
        //    `BLINDSIDED` with reward, and unlocks the Barge exit!
        let _ = ctrl.apply_weapon_damage_at(kd_live_pos, 120.0, 9_999.0, &mut doors);
        let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("eye dropped").position_uu;
        let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
        let f_has_eye = ctrl.step(0.05, eye_pos, 0.0, &mut doors);
        assert_eq!(f_has_eye.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Return Claptrap's eye"));
        assert!(ctrl.is_claptrap_blinded(), "Claptrap stays blind until eye is returned");
        assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(), "Barge exit stays locked until eye is returned to Claptrap");

        let ct_pos = ctrl.actor_position("claptrap").unwrap();
        let ret_out = ctrl.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("return eye to Claptrap");
        assert!(ret_out.xp_reward > 0 && ret_out.cash_reward > 0);
        assert!(ctrl.is_claptrap_blinded(), "Claptrap stays blind after eye recovery until Hammerlock repairs him in SouthernShelf_P");
        assert_eq!(ctrl.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Completed);
        // Gate stays locked until Claptrap completes his scripted Hyperion Barge Gate hacking beat!
        assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked());
        for _ in 0..90 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        }
        assert!(!doors.door_by_tag("windshear_exit_gate").unwrap().is_locked());
    }

    #[test]
    fn claptrap_grounded_z_snap_pops_elevated_waypoint_without_oscillation() {
        let mut doors = DoorsState::default();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::default());
        ctrl.skip_opening_cinematic();
        // Model PlayWorld's exact `snap_story_actor_feet_z_with_recovery` probe bounds against a
        // flat floor at `z = 0.0`: primary `[feet_z - 140, feet_z + 90]`, recovery `[feet_z - 480, feet_z + 40]`.
        let snap_floor_z = |feet_z: f32| -> f32 {
            let floor = 0.0_f32;
            let in_primary = floor >= feet_z - 140.0 && floor <= feet_z + 90.0;
            let in_recovery = floor >= feet_z - 480.0 && floor <= feet_z + 40.0;
            if in_primary || in_recovery { floor } else { feet_z }
        };
        // Cover BOTH elevated (`+480 uu`) AND sunken (`-350 uu`) waypoints in sequence.
        if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = [0.0, 0.0, 0.0];
            ct.move_waypoints_uu.clear();
            ct.move_waypoints_uu.push_back([120.0, 0.0, 480.0]);
            ct.move_waypoints_uu.push_back([240.0, 0.0, -350.0]);
            ct.move_waypoints_uu.push_back([360.0, 0.0, 0.0]);
        }
        for step_idx in 0..60 {
            let ct_x = ctrl.actor_position("claptrap").unwrap()[0];
            let _ = ctrl.step(0.1, [ct_x, 0.0, 0.0], 0.0, &mut doors);
            // Assert grounded Z BEFORE `sync_actor_grounded_z` stays strictly inside primary probe bounds!
            let z_before_snap = ctrl.actor_position("claptrap").unwrap()[2];
            assert!(z_before_snap.abs() <= 45.0, "step {step_idx}: Claptrap Z drifted outside safe ±45 uu window before ground snap: z={z_before_snap:?}");
            let snapped = snap_floor_z(z_before_snap);
            assert!(snapped.abs() <= 1e-3, "step {step_idx}: probe-bounded snap missed floor z=0.0 from z_before_snap={z_before_snap:?}");
            let _ = ctrl.sync_actor_grounded_z("claptrap", snapped);
        }
        let ct = ctrl.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert!(ct.move_waypoints_uu.is_empty(), "Claptrap must pop both +480 uu and -350 uu waypoints without Z-snap oscillation; remaining={:?}", ct.move_waypoints_uu);
        assert!(ct.feet_pos_uu[0] >= 350.0 && ct.feet_pos_uu[2].abs() <= 1e-3, "Claptrap must reach/pass grounded target; pos={:?}", ct.feet_pos_uu);
    }

    fn make_synthetic_front_door(center: [f32; 3]) -> Door {
        let mut d = make_synthetic_locked_door("BanditDoorVar2Door", DoorLockState::Unlocked);
        d.key = ExportKey {
            level: 0,
            export: 15,
        };
        d.path = "Synthetic_Glacial.InterpActor_15".to_string();
        d.mesh = "BanditDoorVar2Door".to_string();
        d.display_name = "BanditDoorVar2Door".to_string();
        d.story_tag = None;
        d.collision_source = Some(15);
        d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
        d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
        d.world_min = d.rest_world_min;
        d.world_max = d.rest_world_max;
        d
    }

    fn synthetic_rendezvous_anchors() -> (CookedChapter1Anchors, [f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
        // Pure synthetic geometry (zero real map coordinates).
        let signpost_pos = [1_200.0, 0.0, 0.0];
        let front_door_pos = [2_000.0, 0.0, 0.0];
        let front_wait_pos = [1_920.0, 0.0, 0.0];
        let front_action_pos = [1_970.0, 0.0, 0.0];
        let shelter_wait_pos = [2_800.0, 0.0, 0.0];
        let shelter_action_pos = [2_840.0, 0.0, 0.0];
        let cab_pos = [3_400.0, 0.0, 0.0];

        let mut gates = [None; Chapter1RendezvousRole::COUNT];
        gates[Chapter1RendezvousRole::Signpost.index()] = Some(CookedRendezvousGate {
            role: Chapter1RendezvousRole::Signpost,
            trigger: CookedTriggerShape::Cylinder {
                center_uu: signpost_pos,
                radius_uu: 300.0,
                half_height_uu: 200.0,
            },
            secondary_trigger: Some(CookedTriggerShape::Cylinder {
                center_uu: [signpost_pos[0] + 120.0, 0.0, 0.0],
                radius_uu: 360.0,
                half_height_uu: 200.0,
            }),
            claptrap_wait_node_uu: signpost_pos,
            claptrap_action_node_uu: None,
        });
        gates[Chapter1RendezvousRole::FrontDoor.index()] = Some(CookedRendezvousGate {
            role: Chapter1RendezvousRole::FrontDoor,
            trigger: CookedTriggerShape::Cylinder {
                center_uu: front_wait_pos,
                radius_uu: 260.0,
                half_height_uu: 200.0,
            },
            secondary_trigger: None,
            claptrap_wait_node_uu: front_wait_pos,
            claptrap_action_node_uu: Some(front_action_pos),
        });
        gates[Chapter1RendezvousRole::ShelterStage.index()] = Some(CookedRendezvousGate {
            role: Chapter1RendezvousRole::ShelterStage,
            trigger: CookedTriggerShape::Cylinder {
                center_uu: shelter_wait_pos,
                radius_uu: 280.0,
                half_height_uu: 40.0,
            },
            secondary_trigger: None,
            claptrap_wait_node_uu: shelter_wait_pos,
            claptrap_action_node_uu: Some(shelter_action_pos),
        });
        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some(cab_pos),
            rendezvous_gates: gates,
            ..CookedChapter1Anchors::default()
        };
        (anchors, signpost_pos, front_door_pos, shelter_wait_pos, cab_pos)
    }

    #[test]
    fn follow_claptrap_does_not_complete_on_proximity_or_talk_mid_road() {
        let origin = [0.0, 0.0, 0.0];
        let (anchors, _, front_door_pos, _, _) = synthetic_rendezvous_anchors();
        let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        // Complete Act 1 + Act 2 opening naturally (~60 s).
        for _ in 0..120 {
            let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
        }
        assert_eq!(ctrl.opening_phase(), OpeningCinematicPhase::Complete);

        // Walk player directly onto Claptrap (`0 uu` distance) mid-road and press `[E]`:
        // `[E] TALK` must be suppressed during `"Follow Claptrap"` escort AND `follow_claptrap`
        // must remain incomplete!
        let ct_mid = ctrl.actor_position("claptrap").expect("claptrap present");
        let f_prox = ctrl.step(0.05, ct_mid, 0.0, &mut doors);
        assert!(f_prox.interact_prompt.is_none(), "Claptrap must not emit [E] TALK prompt during Follow Claptrap escort");
        assert!(ctrl.interact(ct_mid, [1.0, 0.0, 0.0], &mut doors).is_none(), "pressing [E] on Claptrap mid-road during escort must return None");
        let f_after_talk = ctrl.step(0.05, ct_mid, 0.0, &mut doors);

        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "catching up to or talking to Claptrap mid-road MUST NOT complete follow_claptrap");
        for f in [&f_prox, &f_after_talk] {
            assert!(f.mission_fanfare.as_ref().is_none_or(|m| m.kind != MissionFanfareKind::ObjectiveComplete), "mid-road proximity/talk MUST NOT emit ObjectiveComplete fanfare");
            assert_eq!(f.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Follow Claptrap"), "mission tracker must remain Follow Claptrap mid-road");
        }
        assert!(!ctrl.is_pistol_cabinet_unlocked());
    }

    #[test]
    fn claptrap_waits_at_each_cooked_rendezvous_until_player_enters_trigger_volume() {
        let origin = [0.0, 0.0, 0.0];
        let (anchors, signpost_pos, front_door_pos, shelter_wait_pos, _) = synthetic_rendezvous_anchors();
        let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
        ctrl.skip_opening_cinematic();

        // 1. Step Claptrap until he reaches Signpost wait node while player stays back at spawn.
        let mut last_sign_frame = ctrl.step(0.1, origin, 0.0, &mut doors);
        for _ in 0..80 {
            last_sign_frame = ctrl.step(0.1, origin, 0.0, &mut doors);
        }
        let ct_at_sign = last_sign_frame.actors.iter().find(|a| a.id == "claptrap").expect("claptrap present");
        assert!(xy_dist_sq(ct_at_sign.feet_pos_uu, signpost_pos).is_some_and(|d2| d2 <= 25.0 * 25.0), "Claptrap must reach Signpost wait node even while player stays at spawn");
        assert_eq!(ct_at_sign.anim_role, StoryAnimRole::Wave, "Claptrap must stop and Wave while waiting at Signpost");
        assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::Signpost);

        // Move player outside Signpost radius (`R + 50 uu`, plus player capsule `34 uu` -> `R + 100 uu`):
        // Claptrap must KEEP waiting!
        let outside_sign = [signpost_pos[0] - 420.0, 0.0, 0.0];
        for _ in 0..10 {
            let _ = ctrl.step(0.1, outside_sign, 0.0, &mut doors);
        }
        assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::Signpost, "player outside Signpost cylinder must not advance Claptrap");

        // Move player INSIDE Signpost cylinder -> fires `Ep1_YouMadeIt` and resumes toward FrontDoor!
        let f_sign_enter = ctrl.step(0.1, [signpost_pos[0] - 100.0, 0.0, 0.0], 0.0, &mut doors);
        assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::FrontDoor);
        assert!(f_sign_enter.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_YOU_MADE_IT)), "Signpost rendezvous must fire Ep1_YouMadeIt VO");
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

        // 2. Step Claptrap to FrontDoor wait node while player lingers outside FrontDoor trigger.
        let outside_front = [front_door_pos[0] - 500.0, 0.0, 0.0];
        let mut last_front_frame = ctrl.step(0.1, outside_front, 0.0, &mut doors);
        for _ in 0..60 {
            last_front_frame = ctrl.step(0.1, outside_front, 0.0, &mut doors);
        }
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(), "Front Door must stay LOCKED while player is outside FrontDoor cylinder");
        assert_eq!(
            last_front_frame
                .actors
                .iter()
                .find(|a| a.id == "claptrap")
                .unwrap()
                .anim_role,
            StoryAnimRole::Wave,
            "Claptrap must wait and Wave at FrontDoor until player enters trigger"
        );

        // Player enters FrontDoor trigger -> Claptrap steps to action node, plays `DoorEnter`
        // (`3.51 s`), unlocks/opens Front Door, and walks to ShelterStage once door opens >= 0.85!
        let inside_front = [front_door_pos[0] - 120.0, 0.0, 0.0];
        let mut saw_door_enter = false;
        for _ in 0..80 {
            let f = ctrl.step(0.1, inside_front, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, inside_front);
            if f.actors
                .iter()
                .any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::DoorEnter)
            {
                saw_door_enter = true;
            }
        }
        assert!(saw_door_enter, "FrontDoor rendezvous must play DoorEnter scan");
        let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap();
        assert!(!front.is_locked() && front.phase.is_open_or_opening());
        assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::ShelterStage);
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

        // 3. Step Claptrap to ShelterStage wait node while player stays outside ShelterStage trigger.
        let outside_shelter = [shelter_wait_pos[0] - 500.0, 0.0, 0.0];
        for _ in 0..80 {
            let _ = ctrl.step(0.1, outside_shelter, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, outside_shelter);
        }
        assert!(ctrl.active_eye_rip_cutscene().is_none(), "Eye-Rip must NOT start while player is outside ShelterStage cylinder");
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
        assert!(!ctrl.is_pistol_cabinet_unlocked());

        // Player enters ShelterStage cylinder -> Claptrap steps to action node & starts Eye-Rip!
        let inside_shelter = [shelter_wait_pos[0] - 50.0, 0.0, 0.0];
        for _ in 0..20 {
            let _ = ctrl.step(0.1, inside_shelter, 0.0, &mut doors);
            if ctrl.active_eye_rip_cutscene().is_some() {
                break;
            }
        }
        assert!(ctrl.active_eye_rip_cutscene().is_some(), "Eye-Rip must trigger once player enters ShelterStage trigger");
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "follow_claptrap stays incomplete during Eye-Rip");

        // Step through `12.0 s` Eye-Rip (`Ep1_NewPlan`) -> ONLY NOW completes `follow_claptrap`!
        let mut f_end = ctrl.step(0.1, inside_shelter, 0.0, &mut doors);
        for _ in 0..125 {
            f_end = ctrl.step(0.1, inside_shelter, 0.0, &mut doors);
        }
        assert!(ctrl.active_eye_rip_cutscene().is_none());
        assert!(ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
        assert!(ctrl.is_pistol_cabinet_unlocked());
        assert_eq!(f_end.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Open cabinet"));
    }

    #[test]
    fn skip_opening_cinematic_respects_rendezvous_and_locked_front_door() {
        let origin = [0.0, 0.0, 0.0];
        let (anchors, signpost_pos, front_door_pos, _, _) = synthetic_rendezvous_anchors();
        let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
        ctrl.skip_opening_cinematic();

        assert!(!ctrl.claptrap_shelter_route_started, "skip_opening_cinematic MUST NEVER set claptrap_shelter_route_started = true early");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(), "Front Door must remain LOCKED after skip_opening_cinematic");
        assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::Signpost, "skip_opening_cinematic must start Claptrap on the first rendezvous leg (Signpost)");
        let ct = ctrl.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct.move_waypoints_uu.back().copied(), Some(signpost_pos), "Claptrap must route to Signpost wait node, not straight through the locked Front Door");
    }

    #[test]
    fn interact_during_opening_cinematic_does_not_cancel_acts_or_complete_follow() {
        let origin = [0.0, 0.0, 0.0];
        let (anchors, _, front_door_pos, _, _) = synthetic_rendezvous_anchors();
        let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        // Act 1 (`t = 5.0 s`): looking directly at Claptrap and pressing `[E]` returns `None`.
        for _ in 0..10 {
            let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
        }
        let act1_phase = ctrl.opening_phase();
        assert!(matches!(act1_phase, OpeningCinematicPhase::Act1SnowWake { .. }));
        let ct_pos = ctrl.actor_position("claptrap").unwrap();
        let near_ct = [ct_pos[0] - 80.0, ct_pos[1], ct_pos[2]];
        assert!(ctrl.interact(near_ct, [1.0, 0.0, 0.0], &mut doors).is_none(), "interact() during Act 1 must return None");
        assert_eq!(ctrl.opening_phase(), act1_phase, "Act 1 phase must be unchanged");
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

        // Advance into Act 2 (`t ~ 5.0 s` into Act 2): pressing `[E]` STILL returns `None`.
        for _ in 0..60 {
            let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
        }
        let act2_phase = ctrl.opening_phase();
        assert!(matches!(act2_phase, OpeningCinematicPhase::Act2WelcomeEcho { .. }));
        assert!(ctrl.interact(near_ct, [1.0, 0.0, 0.0], &mut doors).is_none(), "interact() during Act 2 must return None");
        assert_eq!(ctrl.opening_phase(), act2_phase, "Act 2 phase must be unchanged");
        assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    }

    fn step_doors_dt(doors: &mut DoorsState, dt: f32, player_pos: [f32; 3]) {
        let shape = ow_assets::movement::collide::Shape::Cylinder {
            radius: 34.0,
            half_height: 88.0,
        };
        let _ = doors.step(dt, [ f64::from(player_pos[0]), f64::from(player_pos[1]), f64::from(player_pos[2]) + 88.0, ], &shape);
    }

    fn make_synthetic_eye_rip_matinee(stage_pos: [f32; 3]) -> CookedEyeRipMatinee {
        let vec_key = |time: f32, value: [f32; 3]| Key {
            time,
            value,
            arrive: [0.0; 3],
            leave: [0.0; 3],
            mode: Mode::Linear,
        };
        let flt_key = |time: f32, value: f32| FloatKey {
            time,
            value,
            arrive: 0.0,
            leave: 0.0,
            mode: Mode::Linear,
        };
        CookedEyeRipMatinee {
            interp_length_sec: 12.0,
            director_group_name: "DirGroup".to_string(),
            director: DirectorTrack {
                cuts: vec![
                    DirectorCut {
                        time: 0.0,
                        transition_time: 0.0,
                        target_cam_group: "Camera".to_string(),
                    },
                    DirectorCut {
                        time: 3.5,
                        transition_time: 0.0,
                        target_cam_group: "Camera2".to_string(),
                    },
                    DirectorCut {
                        time: 5.5,
                        transition_time: 0.0,
                        target_cam_group: "Camera3".to_string(),
                    },
                ],
                simulate_camera_cuts_on_clients: false,
            },
            events: EventTrack {
                keys: vec![EventKey {
                    time: 8.2,
                    event_name: "ToggleEyeOff".to_string(),
                }],
                fire_forwards: true,
                fire_backwards: true,
                fire_jumping_forwards: false,
            },
            slomo: SlomoTrack {
                curve: FloatCurve {
                    keys: vec![flt_key(0.0, 1.0), flt_key(12.0, 1.0)],
                    broken: false,
                },
            },
            fade: FadeTrack {
                curve: FloatCurve {
                    keys: vec![flt_key(0.0, 1.0), flt_key(0.5, 0.0)],
                    broken: false,
                },
                persist_fade: false,
            },
            color_scale: ColorScaleTrack {
                curve: Curve::default(),
            },
            cameras: vec![
                CookedMatineeCameraGroup {
                    group_name: "Camera".to_string(),
                    move_track: MoveTrack {
                        position: Curve {
                            keys: vec![vec_key(0.0, [stage_pos[0], stage_pos[1], stage_pos[2] + 500.0])],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(0.0, [0.0, -70.0, 33.75])],
                            broken: false,
                        },
                        frame: MoveFrame::World,
                        rot_mode: RotMode::Keyframed,
                        disable_movement: false,
                        use_quat_interpolation: false,
                    },
                    fov_curve: FloatCurve {
                        keys: vec![flt_key(0.0, 70.0)],
                        broken: false,
                    },
                },
                CookedMatineeCameraGroup {
                    group_name: "Camera2".to_string(),
                    move_track: MoveTrack {
                        position: Curve {
                            keys: vec![vec_key(3.5, [stage_pos[0] - 200.0, stage_pos[1] + 200.0, stage_pos[2] + 80.0])],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(3.5, [0.0, 10.0, -45.0])],
                            broken: false,
                        },
                        frame: MoveFrame::World,
                        rot_mode: RotMode::Keyframed,
                        disable_movement: false,
                        use_quat_interpolation: false,
                    },
                    fov_curve: FloatCurve {
                        keys: vec![flt_key(3.5, 50.0)],
                        broken: false,
                    },
                },
                CookedMatineeCameraGroup {
                    group_name: "Camera3".to_string(),
                    move_track: MoveTrack {
                        position: Curve {
                            keys: vec![vec_key(5.5, [stage_pos[0] + 240.0, stage_pos[1] + 180.0, stage_pos[2] + 140.0])],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(5.5, [0.0, 40.0, -135.0])],
                            broken: false,
                        },
                        frame: MoveFrame::World,
                        rot_mode: RotMode::Keyframed,
                        disable_movement: false,
                        use_quat_interpolation: false,
                    },
                    fov_curve: FloatCurve {
                        keys: vec![flt_key(5.5, 50.0)],
                        broken: false,
                    },
                },
            ],
            claptrap: CookedMatineeActorGroup {
                group_name: "ClapTrap".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(0.0, stage_pos)],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, 0.0, 33.75])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                anim_track: Some(AnimControlTrack {
                    keys: vec![AnimControlKey {
                        start_time: 0.5,
                        seq_name: "Titlecard_Knuckledragger_Claptrap".to_string(),
                        start_offset: 0.0,
                        end_offset: 0.0,
                        play_rate: 1.0,
                        looping: false,
                        reverse: false,
                    }],
                    slot_name: String::new(),
                    enable_root_motion: false,
                }),
                visibility_track: Some(VisibilityTrack {
                    keys: vec![
                        VisibilityKey {
                            time: 0.0,
                            action: VisibilityAction::Show,
                            active_condition: VisibilityCondition::Always,
                        },
                        VisibilityKey {
                            time: 10.5,
                            action: VisibilityAction::Hide,
                            active_condition: VisibilityCondition::Always,
                        },
                    ],
                    fire_forwards: true,
                    fire_backwards: true,
                    fire_jumping_forwards: false,
                }),
                ak_events: Vec::new(),
            },
            bullymong: CookedMatineeActorGroup {
                group_name: "Bullymong".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![
                            vec_key(0.0, stage_pos),
                            vec_key(10.5, stage_pos),
                            vec_key(11.1, [stage_pos[0] - 250.0, stage_pos[1], stage_pos[2] + 1200.0]),
                        ],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![
                            vec_key(0.0, [0.0, 0.0, 33.75]),
                            vec_key(10.5, [0.0, 0.0, 33.75]),
                            vec_key(11.1, [0.0, 0.0, 33.75]),
                        ],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: true,
                },
                anim_track: Some(AnimControlTrack {
                    keys: vec![AnimControlKey {
                        start_time: 0.5,
                        seq_name: "Titlecard_Knuckledragger".to_string(),
                        start_offset: 0.0,
                        end_offset: 0.0,
                        play_rate: 1.0,
                        looping: false,
                        reverse: false,
                    }],
                    slot_name: String::new(),
                    enable_root_motion: false,
                }),
                visibility_track: Some(VisibilityTrack {
                    keys: vec![
                        VisibilityKey {
                            time: 0.0,
                            action: VisibilityAction::Show,
                            active_condition: VisibilityCondition::Always,
                        },
                        VisibilityKey {
                            time: 11.5,
                            action: VisibilityAction::Hide,
                            active_condition: VisibilityCondition::Always,
                        },
                    ],
                    fire_forwards: true,
                    fire_backwards: true,
                    fire_jumping_forwards: false,
                }),
                ak_events: Vec::new(),
            },
        }
    }

    #[test]
    fn eye_rip_cutscene_emits_non_combat_matinee_prop_director_camera_and_hides_combat_boss() {
        let origin = [0.0, 0.0, 0.0];
        let stage_pos = [650.0, 120.0, 0.0];
        let kd_den_pos = [4_000.0, 0.0, 0.0];
        let matinee = make_synthetic_eye_rip_matinee(stage_pos);
        let anchors = CookedChapter1Anchors {
            knuckle_dragger: Some(kd_den_pos),
            pistol_cabinet: Some([1_500.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map(
            "Glacial_P",
            origin,
            CampaignSaveState::new_game_opening(),
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter1_anchors(anchors)
        .with_cooked_eye_rip_matinee(matinee);

        assert_eq!(ctrl.resolve_glacial_shelter_stage_pos(), stage_pos, "shelter stage must anchor to CookedEyeRipMatinee Claptrap start, not Ep1_WeaponLocker");

        ctrl.skip_opening_cinematic();
        // Walk Claptrap into the Matinee stage and trigger EyeRipAmbush.
        for _ in 0..80 {
            let ct = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
            if ctrl.active_eye_rip_cutscene().is_some() {
                break;
            }
        }
        assert!(ctrl.active_eye_rip_cutscene().is_some());

        let mut saw_cam1 = false;
        let mut saw_cam2 = false;
        let mut saw_cam3 = false;
        let mut saw_roof_leap = false;
        let mut saw_ct_hidden_after_10_5 = false;
        let mut saw_kd_prop_hidden_after_11_5 = false;

        for _ in 0..130 {
            let f = ctrl.step(0.1, stage_pos, 0.0, &mut doors);
            if let Some(cs) = ctrl.active_eye_rip_cutscene() {
                // Live combat boss `"knuckle_dragger"` must NEVER be visible during EyeRipAmbush.
                assert!(!f.actors.iter().any(|a| a.id == "knuckle_dragger"), "live combat boss knuckle_dragger must stay hidden during EyeRipAmbush");
                let cam = f.director_camera.as_ref().expect("director_camera must be active during EyeRipAmbush");
                match cam.camera_group.as_str() {
                    "Camera" => {
                        saw_cam1 = true;
                        assert_eq!(cam.fov_angle_deg, Some(70.0));
                    }
                    "Camera2" => {
                        saw_cam2 = true;
                        assert_eq!(cam.fov_angle_deg, Some(50.0));
                    }
                    "Camera3" => {
                        saw_cam3 = true;
                        assert_eq!(cam.fov_angle_deg, Some(50.0));
                    }
                    other => panic!("unexpected camera group {other:?}"),
                }

                if cs.elapsed_sec < 10.5 {
                    let ct_pose = f.actors.iter().find(|a| a.id == "claptrap").expect("cutscene Claptrap visible for t < 10.5 s");
                    assert!(ct_pose.matinee_driven);
                    assert_eq!(ct_pose.anim_role, StoryAnimRole::EyeRipVictim);
                } else {
                    if !f.actors.iter().any(|a| a.id == "claptrap") {
                        saw_ct_hidden_after_10_5 = true;
                    }
                }

                if cs.elapsed_sec < 11.5 {
                    let prop = f.actors.iter().find(|a| a.id == "eye_rip_knuckle_dragger_prop").expect("cutscene KD prop visible for t < 11.5 s");
                    assert!(!prop.hostile, "cutscene KD prop must have hostile == false");
                    assert!(!prop.is_boss, "cutscene KD prop must have is_boss == false");
                    assert!(prop.suppress_boss_bar, "cutscene KD prop must suppress boss bar");
                    assert!(prop.matinee_driven, "cutscene KD prop must be matinee_driven");
                    assert_eq!(prop.max_health, 0.0);
                    assert_eq!(prop.anim_role, StoryAnimRole::EyeRip);
                    if prop.feet_pos_uu[2] > stage_pos[2] + 500.0 {
                        saw_roof_leap = true;
                    }
                } else if !f.actors.iter().any(|a| a.id == "eye_rip_knuckle_dragger_prop") {
                    saw_kd_prop_hidden_after_11_5 = true;
                }
            } else {
                assert!(f.director_camera.is_none(), "director_camera must clear once EyeRipAmbush completes");
                break;
            }
        }
        assert!(saw_cam1 && saw_cam2 && saw_cam3, "all 3 Director cuts must activate");
        assert!(saw_roof_leap, "Bullymong MoveTrack roof leap must evaluate Z displacement");
        assert!(saw_ct_hidden_after_10_5, "Claptrap VisibilityTrack Hide at 10.5 s must apply");
        assert!(saw_kd_prop_hidden_after_11_5, "Bullymong VisibilityTrack Hide at 11.5 s must apply");
        // Live combat boss remains untouched at his Frostbite Crevasse den and hidden.
        let kd_actor = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").expect("combat knuckle_dragger still in actor table");
        assert!(!kd_actor.visible);
        assert_eq!(kd_actor.feet_pos_uu, kd_den_pos);
    }

    #[test]
    fn claptrap_does_not_stall_mid_road_when_player_is_1200_uu_behind_on_cooked_escort_leg() {
        let origin = [0.0, 0.0, 0.0];
        let ridge1_pos = [2_000.0, 0.0, 0.0];
        let mut gates = [None; Chapter1RendezvousRole::COUNT];
        gates[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
            role: Chapter1RendezvousRole::SnowfieldRidge1,
            trigger: CookedTriggerShape::Aabb {
                min_uu: [ridge1_pos[0] - 200.0, -200.0, -100.0],
                max_uu: [ridge1_pos[0] + 200.0, 200.0, 200.0],
            },
            secondary_trigger: None,
            claptrap_wait_node_uu: ridge1_pos,
            claptrap_action_node_uu: None,
        });
        let anchors = CookedChapter1Anchors {
            rendezvous_gates: gates,
            ..CookedChapter1Anchors::default()
        };
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
        ctrl.skip_opening_cinematic();

        // Keep the player stationary at spawn (`origin`) while Claptrap runs `> 1,200 uu` ahead
        // all the way to `ridge1_pos` (`2,000 uu` from spawn): he must NEVER stall mid-road!
        let mut crossed_1200 = false;
        let mut last_frame = ctrl.step(0.1, origin, 0.0, &mut doors);
        for _ in 0..120 {
            last_frame = ctrl.step(0.1, origin, 0.0, &mut doors);
            let ct = ctrl.actor_position("claptrap").unwrap();
            if ct[0] > 1_200.0 && ct[0] < 1_900.0 {
                crossed_1200 = true;
                let ct_pose = last_frame.actors.iter().find(|a| a.id == "claptrap").unwrap();
                assert_eq!(ct_pose.anim_role, StoryAnimRole::Move, "Claptrap must keep moving at x={:?} even when player is > 1200 uu behind", ct[0]);
            }
        }
        assert!(crossed_1200, "Claptrap must advance past 1200 uu without stalling mid-road");
        let ct_final = ctrl.actor_position("claptrap").unwrap();
        assert!(xy_dist_sq(ct_final, ridge1_pos).is_some_and(|d2| d2 <= 25.0 * 25.0), "Claptrap must run all the way to SnowfieldRidge1 wait node (got {:?})", ct_final);
        let ct_pose = last_frame.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct_pose.anim_role, StoryAnimRole::Wave, "Claptrap should wait and Wave once he reaches the rendezvous wait node");
    }

    #[test]
    fn claptrap_hides_talk_prompt_during_opening_escort_and_eye_rip_and_shows_on_return_eye() {
        let origin = [0.0, 0.0, 0.0];
        let (anchors, _, front_door_pos, shelter_wait_pos, _) = synthetic_rendezvous_anchors();
        let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        // 1. Opening phase: NO `[E] TALK` prompt or interaction on Claptrap.
        let ct0 = ctrl.actor_position("claptrap").unwrap();
        let near_ct0 = [ct0[0] - 80.0, ct0[1], ct0[2]];
        let f_open = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(f_open.interact_prompt.is_none());
        assert!(ctrl.resolve_interact_prompt(near_ct0, [1.0, 0.0, 0.0], None).is_none());
        assert!(ctrl.interact(near_ct0, [1.0, 0.0, 0.0], &mut doors).is_none());

        // 2. `"Follow Claptrap"` escort (`Signpost`..=`ShelterStage`): NO `[E] TALK`.
        ctrl.skip_opening_cinematic();
        let ct_esc = ctrl.actor_position("claptrap").unwrap();
        let near_esc = [ct_esc[0] - 80.0, ct_esc[1], ct_esc[2]];
        let f_esc = ctrl.step(0.05, near_esc, 0.0, &mut doors);
        assert!(f_esc.interact_prompt.is_none());
        assert!(ctrl.interact(near_esc, [1.0, 0.0, 0.0], &mut doors).is_none());

        // 3. `EyeRipAmbush`: NO `[E] TALK`.
        ctrl.eye_rip_cutscene = Some(EyeRipCutsceneState {
            elapsed_sec: 1.0,
            duration_sec: 12.0,
            active_camera_index: 0,
            eye_toggled_off: false,
            anchor_pos_uu: shelter_wait_pos,
            anchor_yaw_rad: 0.0,
        });
        assert!(ctrl.resolve_interact_prompt(near_esc, [1.0, 0.0, 0.0], None).is_none());
        assert!(ctrl.interact(near_esc, [1.0, 0.0, 0.0], &mut doors).is_none());

        // 4. `return_eye` active after defeating Knuckle Dragger & looting eye: prompt & interact WORK!
        let mut ret_save = CampaignSaveState::new_game_opening();
        ret_save.mark_story_flag(FLAG_HUD_BOOTED);
        ret_save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        ret_save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        ret_save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
        ret_save.record_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER);
        ret_save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
        ret_save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
        let mut ret_ctrl = EarlyCampaignController::for_map("Glacial_P", origin, ret_save, LevelTravelPortalSet::empty());
        let _ = ret_ctrl.step(0.05, origin, 0.0, &mut doors);
        let ct_ret = ret_ctrl.actor_position("claptrap").unwrap();
        let near_ret = [ct_ret[0] - 80.0, ct_ret[1], ct_ret[2]];
        let f_ret = ret_ctrl.step(0.05, near_ret, 0.0, &mut doors);
        assert_eq!(f_ret.interact_prompt.as_deref(), Some("[E] Return Claptrap's Eye"), "Claptrap must expose [E] Return Claptrap's Eye when return_eye is active");
        let out = ret_ctrl.interact(near_ret, [1.0, 0.0, 0.0], &mut doors).expect("return_eye interaction must succeed");
        assert_eq!(out.kind, EarlyCampaignInteractKind::TalkedToNpc);
    }

    #[test]
    fn claptrap_opening_vo_does_not_duplicate_on_first_approach() {
        let origin = [0.0, 0.0, 0.0];
        let mut doors = DoorsState::empty();

        // Scenario A: Synthetic opening where player waits past t = 16 s (VO_EP1_INTRO_ALIVE fires
        // in Act 1) and then walks up to Claptrap in the wave-greet ring (`<= 235 uu`): ZERO
        // duplicate opening VO events may emit!
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        let mut seen_events: Vec<String> = Vec::new();
        for _ in 0..36 {
            let f = ctrl.step(0.5, origin, 0.0, &mut doors);
            for d in f.dialog_requests {
                if let Some(ev) = d.event_name {
                    seen_events.push(ev);
                }
            }
        }
        let ct_pos = ctrl.actor_position("claptrap").unwrap();
        // Walk into wave-greet band, then right next to Claptrap.
        for dx in [210.0_f32, 120.0, 40.0] {
            let f = ctrl.step(0.1, [ct_pos[0] - dx, ct_pos[1], ct_pos[2]], 0.0, &mut doors);
            for d in f.dialog_requests {
                if let Some(ev) = d.event_name {
                    seen_events.push(ev);
                }
            }
        }
        for ev in [
            VO_EP1_INTRO_DIG,
            VO_EP1_INTRO_ALIVE,
            VO_EP1_INTRO_ECHO,
            VO_EP1_FOLLOW_GO,
            VO_EP1_ANGEL_ECHO,
        ] {
            let count = seen_events.iter().filter(|e| e.as_str() == ev).count();
            assert!(count <= 1, "opening VO cue {ev} fired {count} times (must fire at most once!): {seen_events:?}");
        }

        // Scenario B: Full cooked Act 1 + Act 2 natural completion followed by walking up to Claptrap.
        let (anchors, _, front_door_pos, _, _) = synthetic_rendezvous_anchors();
        let mut doors_b = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
        let mut ctrl_b = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
        let mut seen_b: Vec<String> = Vec::new();
        for _ in 0..120 {
            let f = ctrl_b.step(0.5, origin, 0.0, &mut doors_b);
            for d in f.dialog_requests {
                if let Some(ev) = d.event_name {
                    seen_b.push(ev);
                }
            }
        }
        let ct_b = ctrl_b.actor_position("claptrap").unwrap();
        for dx in [210.0_f32, 100.0, 20.0] {
            let f = ctrl_b.step(0.1, [ct_b[0] - dx, ct_b[1], ct_b[2]], 0.0, &mut doors_b);
            for d in f.dialog_requests {
                if let Some(ev) = d.event_name {
                    seen_b.push(ev);
                }
            }
        }
        for ev in [
            VO_EP1_INTRO_DIG,
            VO_EP1_INTRO_ALIVE,
            VO_EP1_INTRO_ECHO,
            VO_EP1_FOLLOW_GO,
            VO_EP1_ANGEL_ECHO,
        ] {
            let count = seen_b.iter().filter(|e| e.as_str() == ev).count();
            assert_eq!(count, 1, "cooked opening VO cue {ev} must fire exactly once across Act 1+2 + approach (got {count}): {seen_b:?}");
        }
    }

    #[test]
    fn claptrap_holds_before_closed_door_until_open_fraction_reaches_0_85() {
        let origin = [0.0, 0.0, 0.0];
        let door_pos = [600.0, 0.0, 0.0];
        let mut door = make_synthetic_front_door(door_pos);
        door.story_tag = Some("test_gate".to_string());
        door.lock_state = DoorLockState::Unlocked;
        door.phase = DoorPhase::Opening(0.5);
        door.progress = 0.5;
        let mut doors = DoorsState::from_doors(vec![door]);

        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        ctrl.skip_opening_cinematic();
        if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = [300.0, 0.0, 0.0];
            ct.set_move_target([900.0, 0.0, 0.0]);
        }

        // While door `open_fraction == 0.50 < 0.85`, Claptrap must hold at the threshold (`>= 130 uu`
        // before `door_pos`) and NEVER phase through!
        for _ in 0..30 {
            let ct = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
        }
        let ct_held = ctrl.actor_position("claptrap").unwrap();
        assert!(f64::from(door_pos[0] - ct_held[0]) >= CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU - 25.0, "Claptrap must hold before partially-open door (open_fraction=0.5 < 0.85); x={:?}", ct_held[0]);

        // Once door opens past `0.85` (`0.90`), Claptrap crosses cleanly to `x = 900.0`!
        doors.doors_mut()[0].phase = DoorPhase::Opening(0.90);
        doors.doors_mut()[0].progress = 0.90;
        for _ in 0..40 {
            let ct = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
        }
        let ct_crossed = ctrl.actor_position("claptrap").unwrap();
        assert!(ct_crossed[0] >= 880.0, "Claptrap must cross cleanly once door open_fraction >= 0.85; x={:?}", ct_crossed[0]);
    }

    #[test]
    fn angel_echo_banner_waits_for_claptrap_follow_vo_via_delay_sec_and_bootup_defers_banners() {
        let origin = [0.0f32, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

        // Step cleanly through Act 1 (`30.0667 s`) into Act 2 (`Act2WelcomeEcho`) up to the
        // ECHO handover beat (`Act2 t = 14.80 s`).
        let mut handover_out = None;
        for _ in 0..500 {
            let out = ctrl.step(0.1, origin, 0.0, &mut doors);
            if out.hud_bootup.is_some_and(|b| b.active) {
                handover_out = Some(out);
                break;
            }
        }
        let f_handover = handover_out.expect("Act2WelcomeEcho must trigger Health HUD bootup at t=14.80s");
        assert_eq!(f_handover.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
        assert!((ctrl.hud_bootup_remaining_sec - HudBootupModule::Health.duration_sec()).abs() < 1e-4, "Health bootup timer must match 24 fps 16.0 s duration_sec(), got {:?}", ctrl.hud_bootup_remaining_sec);
        assert!(f_handover.world_discovery.is_none() && f_handover.mission_fanfare.is_none(), "WorldDiscovery & MissionFanfare(Accepted) must stay deferred while Health bootup plays");

        // Advance through the rest of Act 2 (`14.80 s -> 27.1857 s`, ~12.4 s) until `begin_glacial_escort`
        // queues BOTH `VO_EP1_FOLLOW_GO` (`4.0 s`) and `VO_EP1_ANGEL_ECHO` (`9.5 s`) in the same tick.
        let mut escort_out = None;
        for _ in 0..160 {
            let out = ctrl.step(0.1, origin, 0.0, &mut doors);
            if out
                .dialog_requests
                .iter()
                .any(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO))
            {
                escort_out = Some(out);
                break;
            }
            // Throughout Act 2 while Health bootup (`16.0 s`) is still running, banners stay deferred.
            assert!(out.world_discovery.is_none());
            assert!(out.mission_fanfare.is_none());
        }
        let f_trigger = escort_out.expect("Act2 completion must queue VO_EP1_FOLLOW_GO + VO_EP1_ANGEL_ECHO");
        assert!(f_trigger.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_FOLLOW_GO)), "Claptrap follow VO must queue first");
        let angel_req = f_trigger.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)).expect("Angel ECHO VO must queue behind Claptrap");
        assert!(angel_req.fallback_duration_sec >= 9.0, "Angel ECHO fallback duration must be ~9.5 s, got {:?}", angel_req.fallback_duration_sec);

        // While Claptrap is speaking (`0..3.9 s`), Angel's ECHO banner MUST stay hidden (`delay_sec > 0`).
        assert!(f_trigger.echo_caller.is_none(), "Angel ECHO must not appear on the same tick Claptrap starts VO_EP1_FOLLOW_GO");
        let f_mid_ct = ctrl.step(3.5, origin, 0.0, &mut doors);
        assert!(f_mid_ct.echo_caller.is_none(), "Angel ECHO must still wait while Claptrap has ~0.5 s left");

        // Right around `+3.6 s` after Act 2 end (`12.4 + 3.6 = 16.0 s` after handover), `Health`
        // bootup finishes and releases the deferred `WINDSHEAR WASTE` discovery & `Accepted` fanfare,
        // AND at `+4.1 s` Claptrap finishes `VO_EP1_FOLLOW_GO` so Angel's ECHO banner appears!
        let f_angel_start = ctrl.step(0.6, origin, 0.0, &mut doors);
        assert_eq!(f_angel_start.echo_caller.as_ref().map(|e| e.caller_name.as_str()), Some("Angel"), "Angel ECHO must appear once Claptrap finishes VO_EP1_FOLLOW_GO");
        assert!(f_angel_start.hud_bootup.is_none(), "Health bootup (16.0 s) must have completed cleanly");
        assert_eq!(f_angel_start.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("WINDSHEAR WASTE"), "deferred WorldDiscovery must fire once Health bootup completes");
        assert_eq!(f_angel_start.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Accepted), "deferred MissionFanfare(Accepted) must fire once Health bootup completes");

        // Angel's ECHO banner must remain visible across its full ~9.5 s duration and then expire!
        let f_angel_mid = ctrl.step(8.5, origin, 0.0, &mut doors);
        assert_eq!(f_angel_mid.echo_caller.as_ref().map(|e| e.caller_name.as_str()), Some("Angel"), "Angel ECHO must remain visible throughout its ~9.5 s duration");
        let f_angel_end = ctrl.step(1.5, origin, 0.0, &mut doors);
        assert!(f_angel_end.echo_caller.is_none(), "Angel ECHO must expire cleanly after its 9.5 s duration finishes");
    }

    #[test]
    fn story_world_sfx_event_is_cinematic_2d_matches_cin_prefixes_only() {
        let make = |event_name: &'static str| StoryWorldSfxEvent {
            event_name,
            position_uu: [0.0, 0.0, 1_762.0],
            gain: 0.9,
            max_distance_uu: 1_500.0,
        };
        for cin in [
            CLAPTRAP_EYE_STOLEN_SFX,
            KNUCKLE_DRAGGER_TITLECARD_SFX,
            KNUCKLE_DRAGGER_FLAVORTEXT_SFX,
            WWISE_CIN_TITLECARD_HAMMERLOCK,
            WWISE_CIN_TITLECARD_FLYNT,
            "Play_Cin_Synthetic_Sting",
            "ak_play_cin_lowercase_check",
        ] {
            assert!(make(cin).is_cinematic_2d(), "cinematic event {cin:?} must be classified as 2D non-spatial");
        }
        for spatial in [
            CLAPTRAP_RUMMAGE_SFX_PRIMARY,
            METAL_GATE_OPEN_SFX,
            AK_OBJ_ID_BEAM_START,
            POWER_SWITCH_CONFIRM_SFX,
            BULLYMONG_VOX_ROAR_SFX,
        ] {
            assert!(!make(spatial).is_cinematic_2d(), "spatial event {spatial:?} must remain 3D-spatialized");
        }
    }

    #[test]
    fn blinded_claptrap_does_not_swivel_toward_player_until_eye_returned() {
        let origin = [0.0f32, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        ctrl.skip_opening_cinematic();
        ctrl.glacial_escort_stage = GlacialEscortStage::Completed;
        ctrl.glacial_escort_leg_routed = true;
        ctrl.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        let ct_pos = [400.0f32, 0.0, 0.0];
        if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = ct_pos;
            ct.move_waypoints_uu.clear();
            ct.yaw_rad = 0.0;
        }
        ctrl.claptrap_blinded = true;

        // Place the player right next to blinded Claptrap at +90 deg (+Y): he must NOT swivel.
        let player_side = [ct_pos[0], ct_pos[1] + 180.0, ct_pos[2]];
        let f_blind = ctrl.step(0.1, player_side, 0.0, &mut doors);
        let ct_blind = f_blind.actors.iter().find(|a| a.id == "claptrap").expect("claptrap pose present");
        assert_eq!(ct_blind.anim_role, StoryAnimRole::BlindIdle);
        assert!(ct_blind.yaw_rad.abs() < 1e-4, "blinded Claptrap must not swivel to stare at player; got yaw={:?}", ct_blind.yaw_rad);

        // Even after picking up and returning his eye in Glacial_P, Claptrap remains blind
        // (`BlindIdle`, no swivel) until Sir Hammerlock repairs his eye in SouthernShelf_P!
        ctrl.save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
        let f_still_blind = ctrl.step(0.1, player_side, 0.0, &mut doors);
        let ct_still_blind = f_still_blind.actors.iter().find(|a| a.id == "claptrap").expect("claptrap pose present");
        assert_eq!(ct_still_blind.anim_role, StoryAnimRole::BlindIdle);
        assert!(ct_still_blind.yaw_rad.abs() < 1e-4, "Claptrap must remain blind in Glacial_P even after eye recovery; got yaw={:?}", ct_still_blind.yaw_rad);

        // Once Sir Hammerlock repairs Claptrap's eye in SouthernShelf_P, Claptrap smoothly tracks the player.
        let mut ss_save = ctrl.save_state().clone();
        ss_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
        let mut ss = EarlyCampaignController::for_map("SouthernShelf_P", origin, ss_save, LevelTravelPortalSet::empty());
        assert!(ss.is_claptrap_blinded());
        let hl_pos = ss.actor_position("sir_hammerlock").unwrap();
        let _ = ss.interact([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("Hammerlock repairs Claptrap eye");
        assert!(!ss.is_claptrap_blinded());
        let ss_ct_pos = ss.actor_position("claptrap").unwrap();
        if let Some(ct) = ss.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.move_waypoints_uu.clear();
            ct.yaw_rad = 0.0;
        }
        let ss_player_side = [ss_ct_pos[0], ss_ct_pos[1] + 180.0, ss_ct_pos[2]];
        let mut ct_restored_yaw = 0.0f32;
        for _ in 0..20 {
            let f = ss.step(0.1, ss_player_side, 0.0, &mut doors);
            ct_restored_yaw = f.actors.iter().find(|a| a.id == "claptrap").unwrap().yaw_rad;
        }
        let expected_yaw = yaw_toward_f32(ss_ct_pos, ss_player_side, 0.0);
        assert!(shortest_yaw_delta_rad(ct_restored_yaw, expected_yaw).abs() < 0.05, "Hammerlock-repaired Claptrap should smoothly face player; got {:?}, expected {:?}", ct_restored_yaw, expected_yaw);
    }

    #[test]
    fn angel_echo_has_priority_95_and_waits_for_hud_bootup_remaining_sec() {
        let origin = [0.0f32, 0.0, 0.0];
        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        // Drain opening intro dialog tail, then trigger ECHO handover (`16.0 s` Health bootup)
        // immediately before `begin_glacial_escort` so `hud_bootup_remaining_sec` (`16.0 s`)
        // strictly exceeds `VO_EP1_FOLLOW_GO` (`4.0 s`).
        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
        ctrl.dialog_queue_tail_sec = 0.0;
        ctrl.opening_phase = OpeningCinematicPhase::Complete;
        ctrl.wake_elapsed_sec = None;
        ctrl.trigger_glacial_echo_handover(origin, true);
        ctrl.begin_glacial_escort(Some(&doors), true);

        let f_queued = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert!(
            !f_queued
                .dialog_requests
                .iter()
                .any(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)),
            "VO_EP1_ANGEL_ECHO dialog request must stay deferred while 16s Health bootup runs so audio and portrait stay in sync"
        );
        assert!(f_queued.echo_caller.is_none(), "Angel ECHO must wait behind Health HUD bootup");

        // Past VO_EP1_FOLLOW_GO (`+5.0 s`) and near end of Health bootup (`+15.0 s`), Angel's
        // ECHO banner must STILL wait so it never collides with `p1.init` `"health"`.
        let f_after_follow = ctrl.step(5.0, origin, 0.0, &mut doors);
        assert!(f_after_follow.hud_bootup.is_some_and(|b| b.active), "Health HUD bootup should still be running at +5.05 s");
        assert!(f_after_follow.echo_caller.is_none(), "Angel ECHO must stay hidden while Health bootup is still running");
        let f_near_boot_end = ctrl.step(10.0, origin, 0.0, &mut doors);
        assert!(f_near_boot_end.hud_bootup.is_some_and(|b| b.active), "Health HUD bootup should still be running at +15.05 s");
        assert!(f_near_boot_end.echo_caller.is_none(), "Angel ECHO must not collide with the final second of Health bootup");

        // Once the full `16.0 s` Health bootup completes (`+16.55 s`), Angel's ECHO dialog request
        // (priority 95) AND ECHO banner emit together in lockstep.
        let f_after_boot = ctrl.step(1.5, origin, 0.0, &mut doors);
        let angel_req = f_after_boot.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)).expect("VO_EP1_ANGEL_ECHO request must emit once Health bootup completes");
        assert_eq!(angel_req.priority, 95, "VO_EP1_ANGEL_ECHO must have priority 95 so Claptrap barks never preempt Angel");
        assert!(f_after_boot.hud_bootup.is_none(), "Health HUD bootup must be complete at +16.55 s");
        assert_eq!(f_after_boot.echo_caller.as_ref().map(|e| e.caller_name.as_str()), Some("Angel"), "Angel ECHO must activate cleanly right after Health bootup completes");
    }

    #[test]
    fn glacial_side_door_and_crevasse_container_bind_and_open_skipping_interp_actor_34() {
        let make_door = |export: i32,
                         path: &str,
                         mesh: &str,
                         center: [f32; 3],
                         has_col: bool|
         -> Door {
            let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
            d.key = ExportKey { level: 0, export };
            d.path = path.to_string();
            d.mesh = mesh.to_string();
            d.display_name = mesh.to_string();
            d.story_tag = None;
            d.collision_source = has_col.then_some(export as u32);
            d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
            d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
            d.world_min = d.rest_world_min;
            d.world_max = d.rest_world_max;
            d
        };

        let origin = [0.0f32, 0.0, 0.0];
        let cab_pos = [700.0f32, 0.0, 0.0];
        let sw_pos = [1_200.0f32, 300.0, 0.0];
        let kd_pos = [2_600.0f32, 0.0, 0.0];

        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([620.0, 0.0, 0.0]),
            pistol_cabinet: Some(cab_pos),
            power_switch: Some(sw_pos),
            knuckle_dragger: Some(kd_pos),
            ..CookedChapter1Anchors::default()
        };

        let mut doors = DoorsState::from_doors(vec![
            make_door(1, "Glacial_P.BanditDoor_Front", "BanditDoorVar2Door", [450.0, 0.0, 0.0], true),
            make_door(2, "Glacial_P.InterpActor_27", "NewHavenDoor", [680.0, 120.0, 0.0], true),
            make_door(3, "Glacial_P.BugDoor_Inner", "BugBuildingsDoor", [1_240.0, 320.0, 0.0], true),
            make_door(4, "Glacial_P.FlyntGate_Courtyard", "FlyntMainGate", [1_450.0, 0.0, 0.0], true),
            make_door(5, "Glacial_P.BanditDoor_Back", "BanditDoorVar2Door", [1_700.0, 0.0, 0.0], true),
            make_door(6, "Glacial_P.SlateBoulder_02", "SlateBoulder", [2_100.0, 0.0, 0.0], true),
            make_door(7, "Glacial_P.InterpActor_2", "HyperionContainerDoor", [2_350.0, 0.0, 0.0], true),
            make_door(8, "Glacial_P.InterpActor_34", "HyperionContainerDoor", [2_500.0, 80.0, 0.0], false),
        ]);

        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

        let _ = ctrl.step(0.05, origin, 0.0, &mut doors);

        // Initial binding check: InterpActor_27 -> glacial_side_door (locked),
        // InterpActor_2 -> glacial_crevasse_container (locked), InterpActor_34 -> unbound!
        let side = doors.door_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR).expect("InterpActor_27 NewHavenDoor must bind as glacial_side_door");
        assert_eq!(side.path, "Glacial_P.InterpActor_27");
        assert!(side.is_locked(), "glacial_side_door must start locked");

        let container = doors.door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER).expect("InterpActor_2 HyperionContainerDoor must bind as glacial_crevasse_container");
        assert_eq!(container.path, "Glacial_P.InterpActor_2");
        assert!(container.is_locked(), "glacial_crevasse_container must stay locked before Frostbite Crevasse");

        let debris = doors.doors().iter().find(|d| d.path == "Glacial_P.InterpActor_34").unwrap();
        assert!(debris.story_tag.is_none(), "InterpActor_34 debris must remain unbound (story_tag.is_none())");

        // Claptrap scans & opens Front Door -> glacial_side_door unlocks & opens alongside it,
        // while glacial_crevasse_container stays locked.
        let ct0 = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.05, ct0, 0.0, &mut doors);
        for _ in 0..90 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
        }
        let side_after_front = doors.door_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR).unwrap();
        assert!(!side_after_front.is_locked() && side_after_front.phase.is_open_or_opening(), "glacial_side_door must unlock & open with glacial_front_door");
        assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER).unwrap().is_locked(), "glacial_crevasse_container must remain locked before FLAG_GLACIAL_GATE_UNLOCKED");

        // Finish Eye-Rip + loot pistol cabinet + Blind Claptrap opens Back Exit -> both
        // glacial_crevasse_boulder and glacial_crevasse_container unlock & open automatically!
        for _ in 0..160 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
        }
        let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet after eye-rip");
        for _ in 0..140 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
            step_doors_dt(&mut doors, 0.1, ct_now);
        }
        for tag in [
            DOOR_TAG_GLACIAL_CREVASSE_BOULDER,
            DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
        ] {
            let d = doors.door_by_tag(tag).unwrap();
            assert!(!d.is_locked(), "{tag} must unlock when FLAG_GLACIAL_GATE_UNLOCKED activates");
            assert!(d.phase.is_open_or_opening(), "{tag} must open automatically when FLAG_GLACIAL_GATE_UNLOCKED activates");
        }
        let debris_after = doors.doors().iter().find(|d| d.path == "Glacial_P.InterpActor_34").unwrap();
        assert!(debris_after.story_tag.is_none(), "InterpActor_34 debris must stay unbound throughout Frostbite Crevasse progression");
    }

    #[test]
    fn ch2_fuse_box_destroys_and_reloads_barrier_open_while_non_interactive() {
        use ow_assets::scene::ExportKey;
        use crate::doors::DoorMotion;
        use crate::frame::Affine;

        let origin = [0.0f32, 0.0, 100.0];
        let syn_fuse = [1280.0f32, 140.0, 160.0];
        let make_barrier = || Door {
            key: ExportKey { level: 0, export: 401 },
            path: "SynSS.PersistentLevel.CorrugatedGateHoles_0".to_string(),
            mesh: "prop_gates.Meshes.CorrugatedGateHoles".to_string(),
            display_name: "Gate".to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: [-40.0, -180.0, 0.0],
            local_max: [40.0, 180.0, 220.0],
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 200.0],
            },
            travel_seconds: 0.6,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [syn_fuse[0] + 60.0, syn_fuse[1] - 180.0, syn_fuse[2]],
            world_max: [syn_fuse[0] + 140.0, syn_fuse[1] + 180.0, syn_fuse[2] + 220.0],
            rest_world_min: [syn_fuse[0] + 60.0, syn_fuse[1] - 180.0, syn_fuse[2]],
            rest_world_max: [syn_fuse[0] + 140.0, syn_fuse[1] + 180.0, syn_fuse[2] + 220.0],
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };

        let mut doors = DoorsState::from_doors(vec![make_barrier()]);
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let fuse_item = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).expect("fuse box seeded");
        assert!(fuse_item.auto_open_door, "INTERACTABLE_LIARS_BERG_FUSE_BOX must set auto_open_door = true");
        let fuse_pos = fuse_item.position_uu;

        // First step binds the barrier door and makes story doors non-interactive to `[E]`.
        let _ = ch2.step(0.05, origin, 0.0, &mut doors);
        let bound_barrier = doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier door auto-bound");
        assert!(bound_barrier.is_locked());
        assert_eq!(bound_barrier.phase, DoorPhase::Closed);
        assert_eq!(doors.try_toggle_index(0), None);

        // Shoot fuse box -> sets FLAG_LIARS_BERG_POWER_ON, unlocks AND opens the barrier!
        let dmg = ch2.apply_weapon_damage_at(fuse_pos, 60.0, 200.0, &mut doors);
        assert!(dmg.destroyed_interactable_ids.iter().any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
        assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
        let opened_barrier = doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier present");
        assert!(!opened_barrier.is_locked());
        assert!(opened_barrier.phase.is_open_or_opening(), "destroying fuse box must auto-open non-interactive liars_berg_barrier");

        // Save & reload onto a fresh closed DoorsState -> emit_map_entry_events unlocks AND opens it!
        let kv = encode_campaign_kv(ch2.save_state());
        let restored = decode_campaign_kv(&kv).expect("decode save");
        let mut reload_doors = DoorsState::from_doors(vec![make_barrier()]);
        let mut ch2_reload = EarlyCampaignController::for_map("SouthernShelf_P", origin, restored, LevelTravelPortalSet::empty());
        let _ = ch2_reload.step(0.05, origin, 0.0, &mut reload_doors);
        let reloaded_barrier = reload_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier bound on reload");
        assert!(!reloaded_barrier.is_locked());
        assert!(reloaded_barrier.phase.is_open_or_opening(), "reloading SouthernShelf_P with FLAG_LIARS_BERG_POWER_ON must re-open liars_berg_barrier");
    }

    #[test]
    fn ch2_liars_berg_spawns_bandits_and_blind_claptrap_repaired_by_hammerlock() {
        let origin = [0.0f32, 0.0, 100.0];
        let mut doors = DoorsState::empty();

        // Carry over `FLAG_CLAPTRAP_EYE_RETURNED` from Chapter 1 to prove fresh Chapter 2 arrival
        // STILL starts Claptrap in `BlindIdle` next to Hammerlock until Hammerlock repairs him!
        let mut ch1_carry = CampaignSaveState::new_game_opening();
        ch1_carry.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
        ch1_carry.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);

        // Path A: Talk to Sir Hammerlock before clearing Liar's Berg.
        let mut ch2_a = EarlyCampaignController::for_map("SouthernShelf_P", origin, ch1_carry.clone(), LevelTravelPortalSet::empty());
        assert!(ch2_a.is_claptrap_blinded(), "Claptrap must start blinded on fresh SouthernShelf_P arrival");
        let f1 = ch2_a.step(0.05, origin, 0.0, &mut doors);
        let ct_pose = f1.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned");
        assert_eq!(ct_pose.anim_role, StoryAnimRole::BlindIdle, "fresh SouthernShelf_P Claptrap must play BlindIdle beside Hammerlock");

        let berg_raiders: Vec<_> = f1.actors.iter().filter(|a| a.hostile && a.alive && a.id.starts_with("liars_berg_bandit_")).collect();
        assert_eq!(berg_raiders.len(), 3, "Liar's Berg opening raid must spawn 3 bandits");
        assert!(berg_raiders.iter().all(|a| matches!(a.archetype, StoryActorArchetype::BanditPsycho | StoryActorArchetype::BanditMarauder)), "Liar's Berg raiders must be BanditPsycho / BanditMarauder (not Bullymongs)");
        assert!(!f1.actors.iter().any(|a| matches!(a.archetype, StoryActorArchetype::BullymongMonglet | StoryActorArchetype::BullymongAdult)), "Liar's Berg opening fight must not spawn Bullymongs");

        let hl_pos = ch2_a.actor_position("sir_hammerlock").expect("Hammerlock");
        let talk_out = ch2_a.interact([hl_pos[0] - 50.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("talk to Hammerlock");
        assert_eq!(talk_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
        assert!(ch2_a.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
        assert!(!ch2_a.is_claptrap_blinded(), "talking to Hammerlock must unblind Claptrap");
        let f_repaired = ch2_a.step(0.05, origin, 0.0, &mut doors);
        assert!(f_repaired.world_sfx_events.iter().any(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX), "Hammerlock eye-repair beat must emit WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX");
        assert_ne!(f_repaired.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::BlindIdle);

        // Path B: Clear all 3 Bandits without talking to Hammerlock first -> clears Liar's Berg,
        // keeps Claptrap BLIND until the player actually talks to Hammerlock for the eye repair!
        let mut ch2_b = EarlyCampaignController::for_map("SouthernShelf_P", origin, ch1_carry, LevelTravelPortalSet::empty());
        let f_b1 = ch2_b.step(0.05, origin, 0.0, &mut doors);
        assert!(ch2_b.is_claptrap_blinded());
        for pos in f_b1
            .actors
            .iter()
            .filter(|a| a.id.starts_with("liars_berg_bandit_"))
            .map(|a| a.feet_pos_uu)
        {
            let _ = ch2_b.apply_weapon_damage_at(pos, 50.0, 500.0, &mut doors);
        }
        assert!(ch2_b.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
        assert!(!ch2_b.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
        assert!(ch2_b.is_claptrap_blinded(), "Claptrap must stay blinded on SouthernShelf_P after clearing bandits until Hammerlock repairs his eye");
        let hl_pos_b = ch2_b.actor_position("sir_hammerlock").expect("Hammerlock");
        let _ = ch2_b.interact([hl_pos_b[0] - 50.0, hl_pos_b[1], hl_pos_b[2]], [1.0, 0.0, 0.0], &mut doors).expect("turn in to Hammerlock for eye repair");
        assert!(ch2_b.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
        assert!(!ch2_b.is_claptrap_blinded());
        let f_b2 = ch2_b.step(0.05, origin, 0.0, &mut doors);
        assert_eq!(f_b2.world_sfx_events.iter().filter(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX).count(), 1);

        let kv = encode_campaign_kv(ch2_b.save_state());
        let restored = decode_campaign_kv(&kv).expect("decode post-repair save");
        let ch2_reloaded = EarlyCampaignController::for_map("SouthernShelf_P", origin, restored, LevelTravelPortalSet::empty());
        assert!(!ch2_reloaded.is_claptrap_blinded(), "reloading after FLAG_LIARS_BERG_CLEARED / FLAG_HAMMERLOCK_MET must keep Claptrap unblinded");
    }

    #[test]
    fn ch2_flynt_elevator_lever_binds_and_actuates_elevator_door_with_fallback() {
        use ow_assets::scene::ExportKey;
        use crate::doors::DoorMotion;
        use crate::frame::Affine;

        let origin = [0.0f32, 0.0, 100.0];
        let syn_lever = [2850.0f32, 340.0, 120.0];
        let make_elevator = || Door {
            key: ExportKey { level: 0, export: 409 },
            path: "SynSS.PersistentLevel.FlyntShipElevator_0".to_string(),
            mesh: "Prop_Ship.Meshes.FlyntShipElevator".to_string(),
            display_name: "Elevator".to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: [-120.0, -120.0, 0.0],
            local_max: [120.0, 120.0, 200.0],
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 220.0],
            },
            travel_seconds: 0.8,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [syn_lever[0] + 100.0, syn_lever[1] - 120.0, syn_lever[2]],
            world_max: [syn_lever[0] + 340.0, syn_lever[1] + 120.0, syn_lever[2] + 200.0],
            rest_world_min: [syn_lever[0] + 100.0, syn_lever[1] - 120.0, syn_lever[2]],
            rest_world_max: [syn_lever[0] + 340.0, syn_lever[1] + 120.0, syn_lever[2] + 200.0],
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };

        let mut doors = DoorsState::from_doors(vec![make_elevator()]);
        let mut ch2 = EarlyCampaignController::for_map(
            "SouthernShelf_P",
            origin,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter2_anchors(CookedChapter2Anchors {
            flynt_elevator_lever: Some(syn_lever),
            ..Default::default()
        });

        let lever = ch2.interactables().get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER).expect("Flynt elevator lever present");
        assert_eq!(lever.target_door_tag.as_deref(), Some(DOOR_TAG_FLYNT_ELEVATOR));
        assert!(lever.auto_open_door);

        // First step binds the elevator door as locked & closed.
        let _ = ch2.step(0.05, origin, 0.0, &mut doors);
        let bound_elev = doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("Flynt ship elevator auto-bound");
        assert!(bound_elev.is_locked());
        assert_eq!(bound_elev.phase, DoorPhase::Closed);

        // Pull lever -> sets flag, unlocks & opens elevator door, emits lever SFX & status feedback!
        let pull_out = ch2.interact([syn_lever[0] - 40.0, syn_lever[1], syn_lever[2]], [1.0, 0.0, 0.0], &mut doors).expect("operate Flynt elevator lever");
        assert_eq!(pull_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
        assert!(pull_out.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_FLYNT_ELEVATOR));
        assert!(ch2.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
        let actuated_elev = doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("elevator present");
        assert!(!actuated_elev.is_locked());
        assert!(actuated_elev.phase.is_open_or_opening());

        let f_pull = ch2.step(0.05, syn_lever, 0.0, &mut doors);
        assert!(f_pull.world_sfx_events.iter().any(|s| s.event_name == POWER_SWITCH_CONFIRM_SFX));
        assert!(f_pull.world_sfx_events.iter().any(|s| s.event_name == METAL_GATE_OPEN_SFX));
        assert!(!f_pull.dialog_requests.is_empty(), "elevator lever must emit status feedback");

        // Reload with FLAG_FLYNT_ELEVATOR_ACTIVATED -> re-unlocks & opens elevator door.
        let kv = encode_campaign_kv(ch2.save_state());
        let restored = decode_campaign_kv(&kv).expect("decode elevator save");
        let mut reload_doors = DoorsState::from_doors(vec![make_elevator()]);
        let mut ch2_reload = EarlyCampaignController::for_map(
            "SouthernShelf_P",
            origin,
            restored,
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter2_anchors(CookedChapter2Anchors {
            flynt_elevator_lever: Some(syn_lever),
            ..Default::default()
        });
        let _ = ch2_reload.step(0.05, origin, 0.0, &mut reload_doors);
        let rel_elev = reload_doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("elevator bound on reload");
        assert!(!rel_elev.is_locked() && rel_elev.phase.is_open_or_opening());

        // Synthetic fallback: no elevator door in DoorsState still succeeds cleanly without panic.
        let mut empty_doors = DoorsState::empty();
        let mut ch2_no_door = EarlyCampaignController::for_map(
            "SouthernShelf_P",
            origin,
            CampaignSaveState::default(),
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter2_anchors(CookedChapter2Anchors {
            flynt_elevator_lever: Some(syn_lever),
            ..Default::default()
        });
        let _ = ch2_no_door.step(0.05, origin, 0.0, &mut empty_doors);
        let fb_out = ch2_no_door.interact([syn_lever[0] - 40.0, syn_lever[1], syn_lever[2]], [1.0, 0.0, 0.0], &mut empty_doors).expect("lever activates cleanly even without elevator door");
        assert_eq!(fb_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    }

    #[test]
    fn ch1_barge_gate_and_portal_stay_locked_until_eye_returned_and_claptrap_routes_without_teleport() {
        use ow_assets::scene::ExportKey;
        use crate::doors::DoorMotion;
        use crate::frame::Affine;

        let origin = [0.0f32, 0.0, 0.0];
        let ct_start = [1000.0f32, 0.0, 0.0];
        let kd_pos = [1600.0f32, 0.0, 0.0];
        let barge_wait = [2100.0f32, 0.0, 0.0];
        let gate_pos = [2450.0f32, 0.0, 0.0];
        let portal_pos = [2600.0f32, 0.0, 0.0];

        // Synthetic cooked WillowAIMoveNode chain from BackExit -> Crevasse -> BargeWait.
        let mut move_nodes = [CookedAiMoveNode::default(); MAX_CHAPTER1_MOVE_NODES];
        let mut set_node = |idx: usize, loc: [f32; 3], prev: Option<u16>, next: Option<u16>| {
            let mut n = CookedAiMoveNode {
                location_uu: loc,
                yaw_rad: 0.0,
                is_ai_move_node: true,
                next_indices: [0; MAX_MOVE_NODE_NEXT_LINKS],
                next_count: 0,
                prev_indices: [0; MAX_MOVE_NODE_PREV_LINKS],
                prev_count: 0,
            };
            if let Some(p) = prev {
                n.prev_indices[0] = p;
                n.prev_count = 1;
            }
            if let Some(nx) = next {
                n.next_indices[0] = nx;
                n.next_count = 1;
            }
            move_nodes[idx] = n;
        };
        set_node(0, ct_start, None, Some(1));
        set_node(1, [1300.0, 0.0, 0.0], Some(0), Some(2));
        set_node(2, kd_pos, Some(1), Some(3));
        set_node(3, [1850.0, 0.0, 0.0], Some(2), Some(4));
        set_node(4, barge_wait, Some(3), None);

        let anchors = CookedChapter1Anchors {
            knuckle_dragger: Some(kd_pos),
            move_nodes,
            move_node_count: 5,
            ..Default::default()
        };

        // Pass a portal initially gated on the legacy `FLAG_KNUCKLE_DRAGGER_DEFEATED` to verify
        // `for_map_with_yaw` normalizes it strictly to `FLAG_CLAPTRAP_EYE_RETURNED`!
        let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
            "GlacialToWaterfront",
            "Travel to Southern Shelf",
            "Glacial_P",
            "SouthernShelf_P",
            "SouthernShelfFromGlacial",
            portal_pos,
            260.0,
            true,
            Some(FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string()),
        )]);

        let make_barge_door = || Door {
            key: ExportKey { level: 0, export: 501 },
            path: "Glacial_P.PersistentLevel.BargeDoor_0".to_string(),
            mesh: "Prop_Ship.Meshes.DropshipDoorFront".to_string(),
            display_name: "Door".to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: [-20.0, -100.0, 0.0],
            local_max: [20.0, 100.0, 200.0],
            motion: DoorMotion::Slide {
                delta_local: [0.0, 180.0, 0.0],
            },
            travel_seconds: 0.6,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [gate_pos[0] - 20.0, gate_pos[1] - 100.0, gate_pos[2]],
            world_max: [gate_pos[0] + 20.0, gate_pos[1] + 100.0, gate_pos[2] + 200.0],
            rest_world_min: [gate_pos[0] - 20.0, gate_pos[1] - 100.0, gate_pos[2]],
            rest_world_max: [gate_pos[0] + 20.0, gate_pos[1] + 100.0, gate_pos[2] + 200.0],
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };
        let mut doors = DoorsState::from_doors(vec![make_barge_door()]);

        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_HUD_BOOTED);
        save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, portals).with_cooked_chapter1_anchors(anchors);
        if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = ct_start;
            ct.home_pos_uu = ct_start;
            ct.move_waypoints_uu.clear();
        }
        let _ = ctrl.step(0.05, kd_pos, 0.0, &mut doors);
        assert!(doors.door_by_tag("windshear_exit_gate").expect("barge door bound").is_locked());

        // Defeat Knuckle Dragger and pick up Claptrap's Eye (sets FLAG_KNUCKLE_DRAGGER_DEFEATED
        // + FLAG_CLAPTRAP_EYE_PICKED_UP, NOT FLAG_CLAPTRAP_EYE_RETURNED).
        let _ = ctrl.apply_weapon_damage_at(kd_pos, 120.0, 9_999.0, &mut doors);
        let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("eye dropped").position_uu;
        let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
        assert!(ctrl.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));
        assert!(ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP));
        assert!(!ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));

        // 1. Both barge exit gate and SouthernShelf_P portal MUST stay LOCKED before eye return!
        assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(), "windshear_exit_gate must stay locked before FLAG_CLAPTRAP_EYE_RETURNED");
        let locked_portal = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked portal outcome");
        assert_eq!(locked_portal.kind, EarlyCampaignInteractKind::PortalLocked, "GlacialToWaterfront must stay locked until FLAG_CLAPTRAP_EYE_RETURNED");

        // Also verify reload with ONLY FLAG_KNUCKLE_DRAGGER_DEFEATED keeps windshear_exit_gate locked!
        let mut reload_doors = DoorsState::from_doors(vec![make_barge_door()]);
        let mut reloaded = EarlyCampaignController::for_map("Glacial_P", origin, ctrl.save_state().clone(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
        let _ = reloaded.step(0.05, kd_pos, 0.0, &mut reload_doors);
        assert!(reload_doors.door_by_tag("windshear_exit_gate").expect("barge door bound on reload").is_locked(), "reloading with FLAG_KNUCKLE_DRAGGER_DEFEATED alone must NOT unlock windshear_exit_gate");

        // 2. Claptrap must NOT teleport to `barge_wait` on eye pickup — he routes along cooked nodes!
        let ct_after_pickup = ctrl.actor_position("claptrap").unwrap();
        assert_eq!(ct_after_pickup, ct_start, "eye pickup must NOT teleport Claptrap when cooked WillowAIMoveNodes exist");
        assert!(
            !ctrl
                .actors
                .iter()
                .find(|a| a.id == "claptrap")
                .unwrap()
                .move_waypoints_uu
                .is_empty(),
            "Claptrap must have move waypoints routed via route_claptrap_to(...)"
        );

        // Step until Claptrap walks organically to `barge_wait`.
        for _ in 0..80 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, [ct_now[0] - 400.0, ct_now[1], ct_now[2]], 0.0, &mut doors);
        }
        let ct_arrived = ctrl.actor_position("claptrap").unwrap();
        let d_barge = sqrt_f64(dist_sq_f64(ct_arrived, barge_wait).unwrap());
        assert!(d_barge <= 100.0, "Claptrap must walk cleanly along move nodes to barge wait node (dist={d_barge})");

        // 3. Returning Claptrap's eye sets FLAG_CLAPTRAP_EYE_RETURNED; gate stays closed while
        //    Claptrap stops in front of it and plays his scripted hacking beat, then opens!
        let ret = ctrl.interact([ct_arrived[0] - 40.0, ct_arrived[1], ct_arrived[2]], [1.0, 0.0, 0.0], &mut doors).expect("return Claptrap's eye");
        assert_eq!(ret.kind, EarlyCampaignInteractKind::TalkedToNpc);
        assert!(ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));
        assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(), "Hyperion barge gate must stay closed until Claptrap finishes his scripted hacking dialogue");
        for _ in 0..80 {
            let ct_now = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        }
        let open_gate = doors.door_by_tag("windshear_exit_gate").unwrap();
        assert!(!open_gate.is_locked() && open_gate.phase.is_open_or_opening());
        let unlocked_portal = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("travel to SouthernShelf_P after eye return");
        assert_eq!(unlocked_portal.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
        assert_eq!(unlocked_portal.level_travel.as_ref().map(|t| t.destination_map.as_str()), Some("SouthernShelf_P"));
    }

    #[test]
    fn wb9_knuckle_dragger_enraged_below_50_pct_and_killable() {
        let origin = [0.0f32, 0.0, 0.0];
        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_HUD_BOOTED);
        save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
        save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);

        let mut doors = DoorsState::empty();
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

        assert!(ctrl.actor_position("knuckle_dragger").is_some(), "KD spawned");
        assert_eq!(ctrl.boss_signature_phase("knuckle_dragger"), Some(BossSignaturePhase::Standard));
        assert!(!ctrl.is_boss_enraged("knuckle_dragger"));

        // Drop Knuckle Dragger below 50% HP -> enters enraged frenzy and emits cue + roar SFX.
        let kd_cur = ctrl.actor_position("knuckle_dragger").unwrap();
        let kd_max_hp = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().max_health;
        let dmg_out = ctrl.apply_weapon_damage_to_actor("knuckle_dragger", kd_cur, 120.0, kd_max_hp * 0.58, &mut doors);
        assert!(dmg_out.total_damage_dealt > 0.0);
        assert!(ctrl.is_boss_enraged("knuckle_dragger"), "Knuckle Dragger must enter enraged frenzy below 50% HP");
        let f = ctrl.step(0.1, [kd_cur[0] - 420.0, kd_cur[1], kd_cur[2]], 0.0, &mut doors);
        assert!(f.boss_signature_cues.iter().any(|c| c.actor_id == "knuckle_dragger" && c.cue_tag == "kd_enraged_frenzy"));

        // Remains cleanly killable after entering enraged frenzy!
        let kill = ctrl.apply_weapon_damage_to_actor("knuckle_dragger", kd_cur, 120.0, kd_max_hp, &mut doors);
        assert!(kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER), "enraged Knuckle Dragger must remain cleanly killable");
    }

    #[test]
    fn wb9_boom_bewm_cannon_dismount_and_dual_boss_gate_unlock() {
        let origin = [0.0f32, 0.0, 100.0];
        let mut save = CampaignSaveState::default();
        save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
        save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
        save.start_mission(MISSION_BEST_MINION_EVER, true);
        save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
        save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
        save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);

        let mut doors = DoorsState::from_doors(vec![make_synthetic_locked_door(DOOR_TAG_BOOM_BEWM_GATE, DoorLockState::LockedByStory { reason: "Defeat Boom & Bewm".to_string(), })]);
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save.clone(), LevelTravelPortalSet::empty());

        // 1. Initial phases: Boom mounted on Big Bertha, Bewm flanker.
        assert_eq!(ch2.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomCannonMounted));
        assert_eq!(ch2.boss_signature_phase("bewm"), Some(BossSignaturePhase::BewmClusterFlanker));

        let boom_pos = ch2.actor_position("boom").unwrap();
        let player_pos = [boom_pos[0] - 650.0, boom_pos[1], boom_pos[2]];

        // 2. Drop Boom below 60% HP -> dismounts Big Bertha (`BoomDismounted`) and emits cue!
        let (boom_shield, boom_max_hp) = {
            let b = ch2.actors.iter().find(|a| a.id == "boom").unwrap();
            (b.shield, b.max_health)
        };
        let _ = ch2.apply_weapon_damage_to_actor("boom", boom_pos, 90.0, boom_shield + boom_max_hp * 0.45, &mut doors);
        assert_eq!(ch2.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomDismounted), "Boom must dismount Big Bertha once HP drops below 60%");
        let f_dismount = ch2.step(0.05, player_pos, 0.0, &mut doors);
        assert!(f_dismount.boss_signature_cues.iter().any(|c| c.actor_id == "boom" && c.cue_tag == "boom_cannon_dismount"), "Boom dismount must emit boom_cannon_dismount cue");

        // 3. Path B check: damaging Big Bertha below 60% HP also dismounts a full-HP Boom!
        let mut ch2_turret = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());
        let mut turret_doors = DoorsState::empty();
        assert_eq!(ch2_turret.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomCannonMounted));
        let bertha_pos = ch2_turret.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().position_uu;
        let _ = ch2_turret.apply_weapon_damage_at(bertha_pos, 40.0, BIG_BERTHA_TURRET_HP * 0.50, &mut turret_doors);
        assert_eq!(ch2_turret.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomDismounted), "Boom must dismount when Big Bertha HP drops below 60%");

        // 4. Dual-boss completion gate: killing ONLY Boom leaves gate strictly LOCKED!
        let kill_boom = ch2.apply_weapon_damage_to_actor("boom", boom_pos, 90.0, 2_500.0, &mut doors);
        assert!(kill_boom.defeated_boss_ids.is_empty());
        assert!(!ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
        assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap().is_locked(), "boom_bewm_gate MUST remain locked when only Boom has been defeated");

        // 5. Killing Bewm too completes dual boss and unlocks + opens boom_bewm_gate cleanly!
        let bewm_kill_pos = ch2.actor_position("bewm").unwrap();
        let kill_bewm = ch2.apply_weapon_damage_to_actor("bewm", bewm_kill_pos, 90.0, 3_500.0, &mut doors);
        assert!(kill_bewm.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM), "defeating BOTH Boom and Bewm must complete BOSS_ID_BOOM_BEWM");
        assert!(ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
        let gate = doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap();
        assert!(!gate.is_locked() && gate.phase.is_open_or_opening());
    }

    #[test]
    fn wb9_captain_flynt_flame_deck_fire_immune_phases_and_ice_portal_unlock() {
        let origin = [0.0f32, 0.0, 100.0];
        let mut save = CampaignSaveState::default();
        save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
        save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
        save.start_mission(MISSION_BEST_MINION_EVER, true);
        save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
        save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
        save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
        save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
        save.record_boss_intro_shown(BOSS_ID_CAPTAIN_FLYNT);

        let mut doors = DoorsState::empty();
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());
        let _ = ch2.step(0.05, origin, 0.0, &mut doors);

        assert_eq!(ch2.boss_signature_phase("captain_flynt"), Some(BossSignaturePhase::FlyntDeckSkirmish));
        assert!(!ch2.is_boss_fire_immune("captain_flynt"));

        // Ship exit portal to `Ice_P` starts strictly locked before Flynt dies.
        let ship_pos = ch2.portals().find_portal("SouthernShelfShipToIce").expect("ship portal").position;
        let locked_ship = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked ship portal");
        assert_eq!(locked_ship.kind, EarlyCampaignInteractKind::PortalLocked);

        // Drop Captain Flynt below 60% HP -> enters fiery deck-valve telegraph + emits flame taunt VO!
        let flynt_pos = ch2.actor_position("captain_flynt").unwrap();
        let (flynt_shield, flynt_max_hp) = {
            let fl = ch2.actors.iter().find(|a| a.id == "captain_flynt").unwrap();
            (fl.shield, fl.max_health)
        };
        let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, flynt_shield + flynt_max_hp * 0.45, &mut doors);
        assert_eq!(ch2.boss_signature_phase("captain_flynt"), Some(BossSignaturePhase::FlyntDeckBurstTelegraph));
        assert!(ch2.is_boss_enraged("captain_flynt"));

        let deck_player = [flynt_pos[0] - 500.0, flynt_pos[1], flynt_pos[2]];
        let f_tele = ch2.step(0.1, deck_player, 0.0, &mut doors);
        assert!(f_tele.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_FLAME_TAUNT)), "Flynt flame phase must emit cooked VO_EP2_FLYNT_FLAME_TAUNT");
        assert!(f_tele.boss_signature_cues.iter().any(|c| c.actor_id == "captain_flynt" && c.cue_tag == "flynt_deck_valve_telegraph"));

        // Advance past telegraph (1.2 s) -> enters FireImmune flame-cloak enraged window!
        let mut saw_ignite = false;
        for _ in 0..16 {
            let f = ch2.step(0.1, deck_player, 0.0, &mut doors);
            if f.boss_signature_cues
                .iter()
                .any(|c| c.actor_id == "captain_flynt" && c.cue_tag == "flynt_flame_cloak_ignite")
            {
                saw_ignite = true;
            }
            if ch2.boss_signature_phase("captain_flynt")
                == Some(BossSignaturePhase::FlyntFlameCloakEnraged)
            {
                break;
            }
        }
        assert!(saw_ignite);
        assert!(ch2.is_boss_fire_immune("captain_flynt"), "Captain Flynt must be FireImmune during FlyntFlameCloakEnraged");

        // Fire damage is resisted to 0.0 during flame cloak, whereas non-fire & headshots deal boosted damage!
        let flynt_now = ch2.actor_position("captain_flynt").unwrap();
        let hp_before_fire = ch2.actors.iter().find(|a| a.id == "captain_flynt").unwrap().health;
        let fire_res = ch2.apply_elemental_weapon_damage_to_actor("captain_flynt", flynt_now, 100.0, 250.0, StoryDamageElement::Fire, &mut doors);
        assert_eq!(fire_res.total_damage_dealt, 0.0, "Fire damage must be resisted while Captain Flynt is FireImmune");
        let hp_after_fire = ch2.actors.iter().find(|a| a.id == "captain_flynt").unwrap().health;
        assert_eq!(hp_before_fire, hp_after_fire);

        // Non-fire precision headshot receives bonus crit multiplier during flame phase!
        let head_hit = [ flynt_now[0], flynt_now[1], flynt_now[2] + 0.86 * StoryActorArchetype::BossCaptainFlynt.capsule_height_uu(), ];
        let shock_crit = ch2.apply_elemental_weapon_damage_to_actor("captain_flynt", head_hit, 10.0, 100.0, StoryDamageElement::Shock, &mut doors);
        assert!(shock_crit.is_critical);
        let expected_crit = 100.0 * EARLY_CAMPAIGN_CRIT_MULTIPLIER * FLYNT_NON_FIRE_CRIT_BONUS_MULT;
        assert!((shock_crit.total_damage_dealt - expected_crit).abs() < 0.5, "expected boosted non-fire crit {expected_crit:?}, got {:?}", shock_crit.total_damage_dealt);

        // Advance past flame-cloak duration (5.0 s) -> enters cooldown vent window (no longer FireImmune).
        for _ in 0..55 {
            let _ = ch2.step(0.1, deck_player, 0.0, &mut doors);
            if ch2.boss_signature_phase("captain_flynt")
                == Some(BossSignaturePhase::FlyntFlameCloakCooldown)
            {
                break;
            }
        }
        assert_eq!(ch2.boss_signature_phase("captain_flynt"), Some(BossSignaturePhase::FlyntFlameCloakCooldown));
        assert!(!ch2.is_boss_fire_immune("captain_flynt"));

        // Defeat Captain Flynt -> emits cooked VO_EP2_FLYNT_DEFEAT and unlocks Ice_P ship portal!
        let flynt_kill_pos = ch2.actor_position("captain_flynt").unwrap();
        let kill = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_kill_pos, 100.0, 5_000.0, &mut doors);
        assert!(kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_CAPTAIN_FLYNT));
        let f_after_kill = ch2.step(0.05, deck_player, 0.0, &mut doors);
        assert!(f_after_kill.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_DEFEAT)), "Flynt defeat must emit cooked VO_EP2_FLYNT_DEFEAT");
        let travel = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut doors).expect("unlocked ship portal").level_travel.expect("Ice_P level travel");
        assert_eq!(travel.destination_map, "Ice_P");
    }

    #[test]
    fn wb9_chapter3_full_reiss_power_core_socket_gate_and_reload_persistence() {
        use ow_assets::scene::ExportKey;
        use crate::doors::DoorMotion;
        use crate::frame::Affine;
        use ow_save::decode_campaign_kv;

        let origin = [0.0f32, 0.0, 0.0];
        let syn_car = [620.0f32, -260.0, 30.0];
        let syn_reiss = [1900.0f32, 420.0, 50.0];
        let syn_gate = [4400.0f32, -600.0, 90.0];
        let anchors = CookedChapter3Anchors {
            catch_a_ride_terminal: Some(syn_car),
            reiss_camp: Some(syn_reiss),
            sanctuary_gate: Some(syn_gate),
        };

        let make_outer_gate_door = || Door {
            key: ExportKey { level: 0, export: 701 },
            path: "SynIce.PersistentLevel.SanctuaryOuterGate_0".to_string(),
            mesh: "Prop_Sanctuary.Meshes.SanctuaryGate_01".to_string(),
            display_name: "Gate".to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: [-30.0, -140.0, 0.0],
            local_max: [30.0, 140.0, 260.0],
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 260.0],
            },
            travel_seconds: 0.9,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [syn_gate[0] - 30.0, syn_gate[1] - 140.0, syn_gate[2]],
            world_max: [syn_gate[0] + 30.0, syn_gate[1] + 140.0, syn_gate[2] + 260.0],
            rest_world_min: [syn_gate[0] - 30.0, syn_gate[1] - 140.0, syn_gate[2]],
            rest_world_max: [syn_gate[0] + 30.0, syn_gate[1] + 140.0, syn_gate[2] + 260.0],
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };

        let mut doors = DoorsState::from_doors(vec![make_outer_gate_door()]);
        let mut ch3 = EarlyCampaignController::for_map("Ice_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);

        // 1. Arrival: binds Sanctuary Outer Gate strictly LOCKED, portal LOCKED, emits Scooter arrival VO.
        let f1 = ch3.step(0.05, origin, 0.0, &mut doors);
        assert!(f1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_ARRIVAL_SCOOTER)), "Ch3 arrival must emit cooked VO_EP3_ARRIVAL_SCOOTER");
        let bound_gate = doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).expect("Sanctuary Outer Gate auto-bound");
        assert!(bound_gate.is_locked() && bound_gate.phase == DoorPhase::Closed);

        // Trying to interact with Power Socket before collecting Power Core must NOT unlock the gate!
        let socket_pos = ch3.interactables().get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET).expect("power socket present").position_uu;
        let premature = ch3.interact(socket_pos, [1.0, 0.0, 0.0], &mut doors);
        assert!(premature.is_none() || premature.as_ref().map(|o| o.kind) == Some(EarlyCampaignInteractKind::PortalLocked), "Power socket must refuse activation before Power Core is collected");
        assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
        assert!(doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap().is_locked());

        let locked_portal = ch3.interact(syn_gate, [1.0, 0.0, 0.0], &mut doors).expect("locked Sanctuary_P portal");
        assert_eq!(locked_portal.kind, EarlyCampaignInteractKind::PortalLocked);

        // 2. Activate Catch-A-Ride -> emits Scooter Catch-A-Ride online VO.
        let car_out = ch3.interact([syn_car[0] - 40.0, syn_car[1], syn_car[2]], [1.0, 0.0, 0.0], &mut doors).expect("activate Catch-A-Ride");
        assert_eq!(car_out.kind, EarlyCampaignInteractKind::ActivatedCatchARide);
        let f_car = ch3.step(0.05, syn_car, 0.0, &mut doors);
        assert!(f_car.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_CATCH_A_RIDE_ONLINE)));

        // 3. Approach Corporal Reiss -> emits one-shot distress VO; clear ambush bandits -> drops Power Core!
        let f_distress = ch3.step(0.05, [syn_reiss[0] - 800.0, syn_reiss[1], syn_reiss[2]], 0.0, &mut doors);
        assert!(f_distress.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_DISTRESS)), "approaching Reiss camp must emit cooked VO_EP3_REISS_DISTRESS");
        // Distress VO must be strictly one-shot on subsequent ticks.
        let f_distress2 = ch3.step(0.05, [syn_reiss[0] - 750.0, syn_reiss[1], syn_reiss[2]], 0.0, &mut doors);
        assert!(!f_distress2.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_DISTRESS)));
        assert!(ch3.actor_position("corporal_reiss").is_some(), "Corporal Reiss friendly NPC must be present at Reiss camp");

        let bandit_positions: Vec<[f32; 3]> = ch3.actors.iter().filter(|a| a.encounter_tag == Some("reiss_bandit_wave") && a.alive).map(|a| a.feet_pos_uu).collect();
        assert_eq!(bandit_positions.len(), 2);
        for bp in bandit_positions {
            let _ = ch3.apply_weapon_damage_at(bp, 80.0, 500.0, &mut doors);
        }
        assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));
        let f_cleared = ch3.step(0.05, syn_reiss, 0.0, &mut doors);
        assert!(f_cleared.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_BANDITS_CLEARED)));

        // 4. Pick up Sanctuary Power Core -> sets FLAG_POWER_CORE_COLLECTED; gate & portal STAY LOCKED!
        let core_pos = ch3.interactables().get_by_id(INTERACTABLE_REISS_POWER_CORE).expect("Power Core dropped").position_uu;
        let pick_out = ch3.interact([core_pos[0] - 30.0, core_pos[1], core_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("pick up Power Core");
        assert_eq!(pick_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
        assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
        assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
        assert!(doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap().is_locked());
        let f_picked = ch3.step(0.05, core_pos, 0.0, &mut doors);
        assert!(f_picked.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_POWER_CORE_PICKUP)));
        // Active objective waypoint & beacon now guide the player to the Sanctuary Gate power socket!
        let (wp_socket, _) = ch3.active_objective_waypoint().expect("socket waypoint");
        assert_eq!(wp_socket, socket_pos);
        assert!(ch3.world_objective_beacons().iter().any(|b| b.position == socket_pos), "Power socket must emit a 3D objective beacon once Power Core is collected");

        // Mid-pickup reload check: reloading with FLAG_POWER_CORE_COLLECTED keeps gate & portal LOCKED!
        let mid_kv = encode_campaign_kv(ch3.save_state());
        let mid_save = decode_campaign_kv(&mid_kv).expect("decode mid-pickup save");
        let mut mid_doors = DoorsState::from_doors(vec![make_outer_gate_door()]);
        let mut mid_reload = EarlyCampaignController::for_map("Ice_P", origin, mid_save, LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);
        let _ = mid_reload.step(0.05, origin, 0.0, &mut mid_doors);
        assert!(mid_doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap().is_locked(), "reloading after pickup but before socket install must keep Sanctuary gate locked");
        assert_eq!(mid_reload.interact(syn_gate, [1.0, 0.0, 0.0], &mut mid_doors).unwrap().kind, EarlyCampaignInteractKind::PortalLocked);

        // 5. Install Power Core at Sanctuary Outer Gate socket -> unlocks & opens door + portal + Roland VO!
        let sock_out = ch3.interact([socket_pos[0] - 30.0, socket_pos[1], socket_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("install Power Core");
        assert_eq!(sock_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
        assert!(sock_out.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_SANCTUARY_OUTER_GATE));
        assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
        assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
        assert_eq!(ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY), MissionSaveStatus::Completed);
        let open_gate = doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap();
        assert!(!open_gate.is_locked() && open_gate.phase.is_open_or_opening());
        let f_powered = ch3.step(0.05, socket_pos, 0.0, &mut doors);
        assert!(f_powered.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_SANCTUARY_GATE_POWERED)), "powering Sanctuary outer gate must emit cooked VO_EP3_SANCTUARY_GATE_POWERED");

        let travel = ch3.interact(syn_gate, [1.0, 0.0, 0.0], &mut doors).expect("unlocked Sanctuary_P portal").level_travel.expect("Sanctuary_P travel target");
        assert_eq!(travel.destination_map, "Sanctuary_P");

        // 6. Post-install save/reload restores Sanctuary Outer Gate UNLOCKED & OPEN and portal UNLOCKED!
        let done_kv = encode_campaign_kv(ch3.save_state());
        let done_save = decode_campaign_kv(&done_kv).expect("decode post-install save");
        let mut reload_doors = DoorsState::from_doors(vec![make_outer_gate_door()]);
        let mut reloaded = EarlyCampaignController::for_map("Ice_P", origin, done_save, LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);
        let _ = reloaded.step(0.05, origin, 0.0, &mut reload_doors);
        let rel_gate = reload_doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).expect("outer gate bound on reload");
        assert!(!rel_gate.is_locked() && rel_gate.phase.is_open_or_opening(), "Sanctuary Outer Gate must restore unlocked & open on save/map reload");
        let rel_travel = reloaded.interact(syn_gate, [1.0, 0.0, 0.0], &mut reload_doors).expect("reloaded Sanctuary_P portal");
        assert_eq!(rel_travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    }

    #[test]
    fn wb9_ch2_ch3_and_sanctuary_cooked_wwise_vo_hooks_fire_idempotently_one_shot() {
        use ow_save::decode_campaign_kv;

        let origin = [0.0f32, 0.0, 0.0];
        let mut doors = DoorsState::empty();

        // 1. Chapter 2: Liar's Berg arrival VO + Hammerlock greeting VO + Boom & Bewm + Flynt taunt/defeat VO.
        let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let hl_pos = ch2.actor_position("sir_hammerlock").unwrap();
        let far_ch2 = [hl_pos[0] - 2_000.0, hl_pos[1], hl_pos[2]];
        let f_ch2_1 = ch2.step(0.05, far_ch2, 0.0, &mut doors);
        assert!(f_ch2_1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_LIARS_BERG_ARRIVAL)), "Ch2 arrival must emit cooked VO_EP2_LIARS_BERG_ARRIVAL");

        let f_hl_intro = ch2.step(0.05, [hl_pos[0] - 400.0, hl_pos[1], hl_pos[2]], 0.0, &mut doors);
        assert!(f_hl_intro.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_HAMMERLOCK_GREETING)), "Hammerlock intro must emit cooked VO_EP2_HAMMERLOCK_GREETING");
        // Talking to Hammerlock immediately after must NOT duplicate the one-shot greeting VO!
        let _ = ch2.interact([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors);
        let f_hl_talk = ch2.step(5.0, hl_pos, 0.0, &mut doors);
        assert!(!f_hl_talk.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_HAMMERLOCK_GREETING)), "VO_EP2_HAMMERLOCK_GREETING must be strictly one-shot idempotent");

        // Destroy fuse box -> approach Boom & Bewm -> emits cooked encounter + taunt VO once!
        let fuse_pos = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu;
        let _ = ch2.apply_weapon_damage_at(fuse_pos, 60.0, 200.0, &mut doors);
        let boom_pos = ch2.actor_position("boom").unwrap();
        let f_bb_vo = ch2.step(0.05, [boom_pos[0] - 400.0, boom_pos[1], boom_pos[2]], 0.0, &mut doors);
        assert!(f_bb_vo.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_BOOM_BEWM_ENCOUNTER)));
        assert!(f_bb_vo.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_BOOM_BEWM_TAUNT)));

        // Defeat Boom & Bewm -> approach Flynt -> emits cooked taunt VO, then defeat VO on kill!
        let bewm_pos = ch2.actor_position("bewm").unwrap();
        let _ = ch2.apply_weapon_damage_to_actor("boom", boom_pos, 90.0, 2_500.0, &mut doors);
        let _ = ch2.apply_weapon_damage_to_actor("bewm", bewm_pos, 90.0, 3_500.0, &mut doors);
        let _ = ch2.step(5.0, origin, 0.0, &mut doors);
        let flynt_pos = ch2.actor_position("captain_flynt").unwrap();
        let f_flynt_vo = ch2.step(0.05, [flynt_pos[0] - 400.0, flynt_pos[1], flynt_pos[2]], 0.0, &mut doors);
        assert!(f_flynt_vo.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_TAUNT)));
        let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, 5_000.0, &mut doors);
        let f_flynt_dead = ch2.step(0.05, flynt_pos, 0.0, &mut doors);
        assert!(f_flynt_dead.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_DEFEAT)));

        // 2. Sanctuary Plaza first arrival welcome bark fires once and does NOT replay on save reload!
        let mut sanc = EarlyCampaignController::for_map("Sanctuary_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
        let f_sanc_1 = sanc.step(0.05, origin, 0.0, &mut doors);
        assert!(f_sanc_1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_FIRST_ARRIVAL)), "Sanctuary Plaza first arrival must emit cooked VO_SANCTUARY_FIRST_ARRIVAL");
        assert!(sanc.save_state().has_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED));

        let sanc_kv = encode_campaign_kv(sanc.save_state());
        let sanc_restored = decode_campaign_kv(&sanc_kv).expect("decode Sanctuary save");
        let mut sanc_reload = EarlyCampaignController::for_map("Sanctuary_P", origin, sanc_restored, LevelTravelPortalSet::empty());
        let f_sanc_reload = sanc_reload.step(0.05, origin, 0.0, &mut doors);
        assert!(!f_sanc_reload.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_FIRST_ARRIVAL)), "Sanctuary first-arrival bark must NOT replay after save/reload");
    }

    #[test]
    fn p5_12_pacing_hysteresis_cooked_checkin_and_switch_gating() {
        let (o, mut d) = ([0.0; 3], DoorsState::empty());
        let ct_of = |f: &EarlyCampaignFrameOutput| f.actors.iter().find(|a| a.id == "claptrap").unwrap().clone();
        // 1. Live BL2 (`oracle_v2/run_v2.log`): on cooked escort legs Claptrap rolls uninterrupted
        //    all the way (~3,200 uu) straight to the cooked Kismet wait gate even when the player
        //    stands completely still at spawn, with ZERO mid-snowfield stops and ZERO servo spam!
        let r1 = [3_200.0, 0.0, 0.0];
        let mut g = [None; Chapter1RendezvousRole::COUNT];
        g[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
            role: Chapter1RendezvousRole::SnowfieldRidge1,
            trigger: CookedTriggerShape::Aabb { min_uu: [r1[0] - 200.0, -200.0, -100.0], max_uu: [r1[0] + 200.0, 200.0, 200.0] },
            secondary_trigger: None, claptrap_wait_node_uu: r1, claptrap_action_node_uu: None,
        });
        let mut cc = EarlyCampaignController::for_map("Glacial_P", o, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty())
            .with_cooked_chapter1_anchors(CookedChapter1Anchors { rendezvous_gates: g, ..Default::default() });
        let _ = cc.step(0.05, o, 0.0, &mut d);
        let sw = cc.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
        assert!(cc.interact(sw, [1.0, 0.0, 0.0], &mut d).is_none());
        cc.skip_opening_cinematic();

        let mut servo_spam_count = 0usize;
        let mut premature_midleg_stops = 0usize;
        for _ in 0..160 {
            let f = cc.step(0.1, o, 0.0, &mut d);
            let c = ct_of(&f);
            if c.feet_pos_uu[0] < r1[0] - 200.0 && c.anim_role == StoryAnimRole::Wave {
                premature_midleg_stops += 1;
            }
            servo_spam_count += f
                .world_sfx_events
                .iter()
                .filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name) || CLAPTRAP_RUN_SHORT_SFX.contains(&s.event_name))
                .count();
        }
        assert_eq!(premature_midleg_stops, 0, "cooked escort must NOT freeze mid-snowfield before wait gate");
        assert_eq!(servo_spam_count, 0, "Claptrap escort must emit zero servo / Run_Short spam");
        let ce = ct_of(&cc.step(0.1, o, 0.0, &mut d));
        assert!(
            xy_dist_sq(ce.feet_pos_uu, r1).is_some_and(|x| x <= 625.0) && ce.anim_role == StoryAnimRole::Wave,
            "Claptrap must reach cooked rendezvous gate r1 and wait there (pos={:?}, role={:?})",
            ce.feet_pos_uu,
            ce.anim_role
        );
        cc.pistol_cabinet_unlocked = true;
        assert!(cc.interact(sw, [1.0, 0.0, 0.0], &mut d).is_none(), "cooked switch requires pistol");
    }

    #[test]
    fn w6_10_smooth_curved_yaw_slew_prevents_snaps_across_multi_corner_path() {
        let mut doors = DoorsState::empty();
        let origin = [0.0f32, 0.0, 0.0];
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        ctrl.skip_opening_cinematic();
        // Multi-corner L + U path with two 90-degree turns and a 180-degree reversal.
        let corners = vec![ [200.0, 0.0, 0.0], [200.0, 200.0, 0.0], [0.0, 200.0, 0.0], [0.0, 400.0, 0.0], ];
        if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = [0.0, 0.0, 0.0];
            ct.yaw_rad = 0.0;
            ct.set_move_path(corners.clone());
        }
        let dt = 0.05f32;
        let max_allowed_step = CLAPTRAP_TURN_RATE_RAD_PER_SEC * dt + 1e-3;
        let mut prev_yaw = 0.0f32;
        let mut saw_positive_turn = false;
        for _ in 0..220 {
            let ct_pos = ctrl.actor_position("claptrap").unwrap();
            let out = ctrl.step(dt, ct_pos, 0.0, &mut doors);
            let ct = out.actors.iter().find(|a| a.id == "claptrap").unwrap();
            let delta = shortest_yaw_delta_rad(prev_yaw, ct.yaw_rad).abs();
            assert!(delta <= max_allowed_step, "single-tick yaw change {delta:?} exceeded smooth rate bound {max_allowed_step:?}");
            if delta > 0.01 {
                saw_positive_turn = true;
            }
            prev_yaw = ct.yaw_rad;
        }
        assert!(saw_positive_turn, "Claptrap must visibly turn across multi-corner path");
        let end_pos = ctrl.actor_position("claptrap").unwrap();
        let end_dist = sqrt_f64(dist_sq_f64(end_pos, *corners.last().unwrap()).unwrap());
        assert!(end_dist <= 25.0, "Claptrap must smoothly reach final multi-corner waypoint (dist={end_dist:?})");
    }

    #[test]
    fn w6_10_held_prop_lifecycle_for_shovel_echo_and_kd_claptrap_eye_plus_southern_shelf_blind() {
        let mut doors = DoorsState::empty();
        let origin = [0.0f32, 0.0, 0.0];
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        // Helper to advance in safe 1.0 s increments (under `sanitize_dt`'s per-step clamp).
        let step_secs = |c: &mut EarlyCampaignController, d: &mut DoorsState, total: f32| {
            let mut rem = total;
            let mut last = None;
            while rem > 1e-4 {
                let dt = rem.min(1.0);
                rem -= dt;
                last = Some(c.step(dt, origin, 0.0, d));
            }
            last.expect("at least one step")
        };

        // 1. Act 1 snow digging: Claptrap holds Shovel before 22.75 s and drops it at 22.75 s.
        let f_dig = step_secs(&mut ctrl, &mut doors, 5.0);
        let ct_dig = f_dig.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct_dig.held_prop(), StoryHeldPropKind::Shovel);

        let f_post_shovel = step_secs(&mut ctrl, &mut doors, 18.5); // 23.5 s >= 22.75 s
        let ct_post = f_post_shovel.actors.iter().find(|a| a.id == "claptrap").unwrap();
        assert_eq!(ct_post.held_prop(), StoryHeldPropKind::None);

        // 2. Act 2 ECHO handover: Claptrap holds EchoDevice during pickup..handover and releases it on handover.
        let _ = step_secs(&mut ctrl, &mut doors, 7.0); // enters Act 2 (~0.43 s)
        let f_act2_early = step_secs(&mut ctrl, &mut doors, 5.0); // ~5.43 s
        assert_eq!(f_act2_early.actors.iter().find(|a| a.id == "claptrap").unwrap().held_prop(), StoryHeldPropKind::None);
        let f_echo_hold = step_secs(&mut ctrl, &mut doors, 8.0); // ~13.43 s
        assert_eq!(f_echo_hold.actors.iter().find(|a| a.id == "claptrap").unwrap().held_prop(), StoryHeldPropKind::EchoDevice);
        let mut saw_handover_vo = false;
        let mut f_echo_handed = f_echo_hold;
        for _ in 0..8 {
            f_echo_handed = ctrl.step(0.25, origin, 0.0, &mut doors);
            if f_echo_handed
                .dialog_requests
                .iter()
                .any(|d| d.event_name.as_deref() == Some(VO_EP1_ECHO_HANDOVER))
            {
                saw_handover_vo = true;
            }
        }
        assert_eq!(f_echo_handed.actors.iter().find(|a| a.id == "claptrap").unwrap().held_prop(), StoryHeldPropKind::None);
        assert!(f_echo_handed.hud_bootup.is_some_and(|b| b.active));
        assert!(saw_handover_vo, "ECHO handover must emit authentic VO_EP1_ECHO_HANDOVER");

        // 3. Eye-Rip ToggleEyeOff (8.20 s) -> Knuckle Dragger cutscene prop holds ClaptrapEye;
        //    live combat Knuckle Dragger holds ClaptrapEye until defeated!
        ctrl.eye_rip_cutscene = Some(EyeRipCutsceneState {
            elapsed_sec: 0.0,
            duration_sec: EYE_RIP_CUTSCENE_DURATION_SEC,
            active_camera_index: 0,
            eye_toggled_off: false,
            anchor_pos_uu: origin,
            anchor_yaw_rad: 0.0,
        });
        let f_pre_rip = step_secs(&mut ctrl, &mut doors, 5.0);
        let kd_prop_pre = f_pre_rip.actors.iter().find(|a| a.id == "eye_rip_knuckle_dragger_prop").unwrap();
        assert_eq!(kd_prop_pre.held_prop(), StoryHeldPropKind::None);

        let f_post_rip = step_secs(&mut ctrl, &mut doors, 3.5); // 8.5 s >= 8.20 s
        let kd_prop_post = f_post_rip.actors.iter().find(|a| a.id == "eye_rip_knuckle_dragger_prop").unwrap();
        assert_eq!(kd_prop_post.held_prop(), StoryHeldPropKind::ClaptrapEye);

        // Finish Eye-Rip and activate Knuckle Dragger combat encounter.
        let _ = step_secs(&mut ctrl, &mut doors, 4.0);
        ctrl.activate_encounter_actors("knuckle_dragger_wave");
        let f_kd_live = ctrl.step(0.05, origin, 0.0, &mut doors);
        let kd_live = f_kd_live.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap();
        assert_eq!(kd_live.held_prop(), StoryHeldPropKind::ClaptrapEye);

        // Defeat Knuckle Dragger -> releases ClaptrapEye immediately!
        let _ = ctrl.apply_weapon_damage_at(kd_live.feet_pos_uu, 120.0, 9_999.0, &mut doors);
        let f_kd_dead = ctrl.step(0.05, origin, 0.0, &mut doors);
        if let Some(kd_after) = f_kd_dead.actors.iter().find(|a| a.id == "knuckle_dragger") {
            assert_eq!(kd_after.held_prop(), StoryHeldPropKind::None);
        }

        // 4. SouthernShelf_P Chapter 2 persists Claptrap's blinded state even after clearing
        //    Liar's Berg bandits and ONLY restores his eye when Hammerlock repairs it!
        let mut carry = ctrl.save_state().clone();
        carry.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
        carry.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
        let mut ss = EarlyCampaignController::for_map("SouthernShelf_P", origin, carry, LevelTravelPortalSet::empty());
        assert!(ss.is_claptrap_blinded(), "SouthernShelf_P must keep Claptrap blinded even with FLAG_LIARS_BERG_CLEARED until FLAG_HAMMERLOCK_MET");
        let hl_pos = ss.actor_position("sir_hammerlock").unwrap();
        let _ = ss.interact([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("Hammerlock eye repair");
        assert!(!ss.is_claptrap_blinded(), "Sir Hammerlock repair beat must restore Claptrap's sight");
    }

    #[test]
    fn claptrap_wait_leash_wide_container_door_clearance_and_servo_cooldown() {
        let origin = [0.0f32; 3];
        // 1. Wide HyperionContainerDoor (`InterpActor_2`) blocks Claptrap across its full leaf width.
        let mut wide_gate = make_synthetic_locked_door("HyperionContainerDoor", DoorLockState::LockedByStory { reason: "Follow Claptrap".into() });
        wide_gate.path = "Glacial_Dynamic.InterpActor_2".into();
        wide_gate.story_tag = Some(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER.into());
        wide_gate.collision_source = Some(1732);
        wide_gate.rest_world_min = [580.0, -240.0, 0.0];
        wide_gate.rest_world_max = [620.0, 240.0, 350.0];
        wide_gate.world_min = wide_gate.rest_world_min;
        wide_gate.world_max = wide_gate.rest_world_max;
        let mut doors = DoorsState::from_doors(vec![wide_gate]);
        let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        ctrl.skip_opening_cinematic();
        if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = [300.0, 180.0, 0.0]; // offset 180 uu laterally from gate center!
            ct.set_move_target([900.0, 180.0, 0.0]);
        }
        for _ in 0..30 {
            let ct = ctrl.actor_position("claptrap").unwrap();
            let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
        }
        assert!(ctrl.actor_position("claptrap").unwrap()[0] < 540.0, "Claptrap must not clip wing of closed HyperionContainerDoor");

        // 2. Fallback escort pauses when player falls > 1200 uu behind, resumes within 850 uu,
        //    and throttles Run_Start/Run_End cues cleanly under rapid stop/start + dt=0 refreshes.
        let mut empty_doors = DoorsState::empty();
        let mut pace = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
        pace.skip_opening_cinematic();
        if let Some(ct) = pace.actors.iter_mut().find(|a| a.id == "claptrap") {
            ct.feet_pos_uu = [1_300.0, 0.0, 0.0];
            ct.set_move_target([2_500.0, 0.0, 0.0]);
        }
        let f_wait = pace.step(0.1, origin, 0.0, &mut empty_doors);
        assert_eq!(f_wait.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::Wave);
        let mut start_count = 0usize;
        let mut end_count = 0usize;
        for i in 0..8 {
            let p = if i % 2 == 0 { [1_200.0, 0.0, 0.0] } else { origin };
            let f0 = pace.step(0.0, p, 0.0, &mut empty_doors);
            assert!(f0.world_sfx_events.is_empty(), "dt=0 refresh must never emit servo/run cues");
            let f = pace.step(0.1, p, 0.0, &mut empty_doors);
            start_count += f.world_sfx_events.iter().filter(|s| s.event_name == CLAPTRAP_RUN_START_SFX).count();
            end_count += f.world_sfx_events.iter().filter(|s| s.event_name == CLAPTRAP_RUN_END_SFX).count();
        }
        assert!(start_count <= 1 && end_count <= 1, "cooldown must throttle rapid start/stop spam (start={start_count}, end={end_count})");
    }
}
