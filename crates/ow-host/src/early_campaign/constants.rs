//! Opening Campaign shared constants, flags, tags, and timings.
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use ow_assets::story_cast::StoryActorArchetype;
use ow_core::num::pow_f64;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;

// ------------------------------------------------------------------------------------------------
// Canonical early-campaign identifiers & UNVERIFIED host tuning constants
// ------------------------------------------------------------------------------------------------

/// Chapter 1 mission ID (*My First Gun*; `UNVERIFIED` host stand-in).
pub const MISSION_MY_FIRST_GUN: &str = "my_first_gun";
/// Unified XP reward for completing *My First Gun* (`Ep1_WeaponLocker` turn-in; matches modal & grant).
pub const MY_FIRST_GUN_REWARD_XP: u32 = 65;
/// Unified Cash reward for completing *My First Gun* (`Ep1_WeaponLocker` turn-in; matches modal & grant).
pub const MY_FIRST_GUN_REWARD_CASH: u32 = 0;
/// Chapter 1 second mission ID (*Blindsided*, `GD_Episode02.M_Ep2_Henchman`; `UNVERIFIED` host stand-in).
pub const MISSION_BLINDSIDED: &str = "blindsided";
/// Unified XP reward for completing *Blindsided* (Eye Return turn-in; matches modal & grant).
pub const BLINDSIDED_REWARD_XP: u32 = 200;
/// Unified Cash reward for completing *Blindsided* (Eye Return turn-in; matches modal & grant).
pub const BLINDSIDED_REWARD_CASH: u32 = 65;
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
pub(super) const CLAPTRAP_WAVE_GREET_RANGE_UU: f32 = 235.0;
/// UNVERIFIED host wake window shared with the first voice cue, not the entire source take.
pub(super) const WAKE_DURATION_SEC: f32 = 5.5;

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
pub(super) const CLAPTRAP_FOLLOW_PROXIMITY_UU: f32 = 185.0;
/// Standard UE3 player collision capsule radius (uu) for cooked trigger overlap checks
/// (`UNVERIFIED` host overlap parity).
pub(super) const PLAYER_CAPSULE_RADIUS_UU: f64 = 34.0;
/// Standard UE3 player collision capsule half-height (uu) for cooked trigger overlap checks
/// (`feet_z + 88.0 = capsule_center_z`; `UNVERIFIED` host overlap parity).
pub(super) const PLAYER_CAPSULE_HALF_HEIGHT_UU: f64 = 88.0;
/// Default UE3 `Engine.Default__Trigger.CollisionCylinder` radius (uu) when omitted on a
/// `WillowTrigger`'s `CylinderComponent`.
pub(super) const DEFAULT_TRIGGER_CYLINDER_RADIUS_UU: f32 = 40.0;
/// Default UE3 `Engine.Default__Trigger.CollisionCylinder` half-height (uu) when omitted on a
/// `WillowTrigger`'s `CylinderComponent`.
pub(super) const DEFAULT_TRIGGER_CYLINDER_HALF_HEIGHT_UU: f32 = 40.0;
/// Horizontal arrival tolerance (uu) for Claptrap reaching a cooked rendezvous wait node
/// (`UNVERIFIED` host choreography).
pub(super) const CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU: f64 = 160.0;
/// Synthetic/headless shelter trigger fallback radius (uu) when no cooked `ShelterStage`
/// `WillowTrigger` is loaded (`UNVERIFIED`, matched to `WillowTrigger_18` radius).
pub(super) const SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU: f64 = 658.75;
/// Verified BL2 Wwise Episode 1 story VO events confirmed live in `oracle_v2/opening_vo_and_sfx_truth.json`,
/// `Glacial_Dynamic.upk` (`Main_Sequence` `GearboxSeqAct_TriggerDialog*`), and `Ake_VO_Episode_02.int`
/// (exact host trigger pacing for post-opening beats remains **UNVERIFIED**).
pub const VO_EP1_INTRO_DIG: &str = "Ak_Play_VO_Ep2_Pt1_01a_live_Claptrap";
pub(super) const VO_EP1_INTRO_ALIVE: &str = "Ak_Play_VO_Ep2_Pt1_02_live_Claptrap";
pub(super) const VO_EP1_INTRO_ECHO: &str = "Ak_Play_VO_Ep2_Pt1_04_Live_Claptrap";
pub(super) const VO_EP1_ECHO_HANDOVER: &str = "Ak_Play_VO_Ep2_Pt1_07b_Live_Claptrap";
pub(super) const VO_EP1_FOLLOW_GO: &str = "Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap";
pub(super) const VO_EP1_ANGEL_ECHO: &str = "Ak_Play_VO_Ep2_Pt1_01_echo_Angel";
pub(super) const VO_EP1_IGLOO_CABINET: &str = "Ak_Play_VO_Ep2_Pt1_07d_Live_Claptrap";
pub(super) const VO_EP1_POWER_SWITCH: &str = "Ak_Play_VO_Ep2_Pt1_21_EchoX_Claptrap";
pub(super) const VO_EP1_KNUCKLE_DRAGGER: &str = "Ak_Play_VO_Ep2_Pt1_29_EchoX_Claptrap";
pub const VO_EP1_EYE_RECOVERED: &str = "Ak_Play_VO_Ep2_Pt1_38_EchoX_Claptrap";
pub(super) const VO_EP1_EYE_RETURNED: &str = "Ak_Play_VO_Ep2_Pt1_39_EchoX_Claptrap";
/// Hyperion Barge Gate (`Glacial_Dynamic.upk` `Main_Sequence` `TriggerDialog_8/6/9/18/12/10` +
/// `SeqAct_Interp_6` / `SeqAct_Interp_7`) door-hacking VO chain (**UNVERIFIED** live timing).
pub(super) const VO_EP1_BARGE_APPROACH: &str = "Ak_Play_VO_Ep2_Pt1_40_EchoX_Claptrap";
pub(super) const VO_EP1_BARGE_LOCKED: &str = "Ak_Play_VO_Ep2_Pt1_41_EchoX_HyperionFemale";
pub(super) const VO_EP1_BARGE_HACKING: &str = "Ak_Play_VO_Ep2_Pt1_42_EchoX_Claptrap";
pub(super) const VO_EP1_BARGE_ANGEL_HELP: &str = "Ak_Play_VO_Ep2_Pt1_45_Echo_Angel";
pub(super) const VO_EP1_BARGE_GRANTED: &str = "Ak_Play_VO_Ep2_Pt1_45a_Echo_HyperionFemale";
pub(super) const VO_EP1_BARGE_OPENED: &str = "Ak_Play_VO_Ep2_Pt1_46_EchoX_Claptrap";
/// Verified BL2 Wwise Episode 1 non-notify foley cues confirmed in `Glacial_Dynamic.upk` and
/// `Audio_Banks.pck` (Claptrap shovel/intro servo foley is now driven directly by cooked
/// `AnimNotify_AkEvent` on `StoryActorLayer`; fallback timing is **UNVERIFIED**).
pub(super) const CLAPTRAP_ECHO_PICKUP_SFX: &str = "Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo";
pub(super) const WEAPON_LOCKER_OPEN_SFX: &str = "Ak_Play_Hyperion_WeaponsLocker_open";
pub(super) const CLAPTRAP_EYE_PICKUP_SFX: &str = "Ak_Play_Obj_Pickup_Claptraps_Eye";
/// Verified BL2 Wwise Knuckle Dragger boss titlecard & eye-stolen stings confirmed in
/// `Glacial_Dynamic.upk` and `Audio_Banks.pck` (UNVERIFIED live timing).
pub(super) const KNUCKLE_DRAGGER_TITLECARD_SFX: &str = "Ak_Play_Cin_Titlecard_Knuckledragger";
pub(super) const KNUCKLE_DRAGGER_FLAVORTEXT_SFX: &str = "Ak_Play_Cin_Titlecard_Knuckledragger_FLAVORTEXT";
pub(super) const CLAPTRAP_EYE_STOLEN_SFX: &str = "Ak_Play_Cin_Claptrap_Eye_Stolen";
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
pub(super) const VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME: &str = "Ak_Play_VO_Ep2_Pt1_48_EchoX_Claptrap";
pub(super) const VO_EP2_CLAPTRAP_EYE_REPAIRED: &str = "Ak_Play_VO_Ep2_Pt1_51b_EchoX_Claptrap";
pub(super) const VO_EP2_HAMMERLOCK_BERG_CLEARED: &str = "Ak_Play_VO_Ep2_Pt1_51q_EchoX_Hammerlock";
pub(super) const VO_EP2_HAMMERLOCK_SHIELD_GIFT: &str = "Ak_Play_VO_Ep2_Pt1_51t_EchoX_Hammerlock";
pub(super) const VO_EP2_CLAPTRAP_FUSE_BOX: &str = "Ak_Play_VO_Ep2_Pt2_38_EchoX_Claptrap";
pub(super) const VO_EP2_BOOM_BEWM_DEFEAT: &str = "Ak_Play_VO_Ep2_Pt3_06_EchoX_Claptrap";
pub(super) const VO_EP2_FLYNT_SHIP_ELEVATOR: &str = "Ak_Play_VO_Ep2_Pt2_35_EchoX_Claptrap";
pub(super) const VO_EP2_BOARD_CLAPTRAP_BOAT: &str = "Ak_Play_VO_Ep2_Pt4_01_EchoX_Claptrap";

pub(super) const CHAPTER2_COOKED_VO_EVENTS: &[&str] = &[
    VO_EP2_LIARS_BERG_ARRIVAL,
    VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME,
    VO_EP2_HAMMERLOCK_GREETING,
    VO_EP2_HAMMERLOCK_EYE_REPAIR,
    VO_EP2_CLAPTRAP_EYE_REPAIRED,
    VO_EP2_HAMMERLOCK_BERG_CLEARED,
    VO_EP2_HAMMERLOCK_SHIELD_GIFT,
    VO_EP2_HAMMERLOCK_BEST_MINION,
    VO_EP2_CLAPTRAP_FUSE_BOX,
    VO_EP2_BOOM_BEWM_ENCOUNTER,
    VO_EP2_BOOM_BEWM_TAUNT,
    VO_EP2_BOOM_BEWM_DEFEAT,
    VO_EP2_FLYNT_SHIP_ELEVATOR,
    VO_EP2_FLYNT_TAUNT,
    VO_EP2_FLYNT_FLAME_TAUNT,
    VO_EP2_FLYNT_DEFEAT,
    VO_EP2_BOARD_CLAPTRAP_BOAT,
];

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
pub(super) const VO_EP3_ARRIVAL_ANGEL: &str = "Ak_Play_VO_Ep3_Pt1_07_Echo_Angel";
pub(super) const VO_EP3_BRIDGE_COLLAPSE: &str = "Ak_Play_VO_Ep3_Pt1_15_Echo_Angel";
pub(super) const VO_EP3_SANCTUARY_GATE_DAVIS: &str = "Ak_Play_VO_Ep3_Pt4_06_Echo_LtDavis";

pub(super) const CHAPTER3_COOKED_VO_EVENTS: &[&str] = &[
    VO_EP3_ARRIVAL_ANGEL,
    VO_EP3_ARRIVAL_SCOOTER,
    VO_EP3_CATCH_A_RIDE_ONLINE,
    VO_EP3_BRIDGE_COLLAPSE,
    VO_EP3_REISS_DISTRESS,
    VO_EP3_REISS_BANDITS_CLEARED,
    VO_EP3_REISS_BANDITS_CLEARED_SCOOTER,
    VO_EP3_POWER_CORE_PICKUP,
    VO_EP3_SANCTUARY_GATE_DAVIS,
    VO_EP3_SANCTUARY_GATE_POWERED,
];

/// Verified BL2 Wwise Episode 4 / contextual Sanctuary Plaza VO events confirmed in
/// `Ake_VO_Episode_04.int`, `Ake_VOCT_Contextual.int`, and `English(US)/Audio_Banks.pck`
/// (exact live-game trigger timing and beat pairing remain **UNVERIFIED**).
pub const VO_SANCTUARY_FIRST_ARRIVAL: &str = "Ak_Play_VO_Ep4_Pt1_02_Echo_Angel";
pub const VO_SANCTUARY_MARCUS_GREET: &str = "Ak_Play_VOCT_Marcus_Quest_New";
pub const VO_SANCTUARY_SCOOTER_GREET: &str = "Ak_Play_VO_Ep4_Pt4_10_Live_Scooter";
pub const VO_SANCTUARY_HAMMERLOCK_GREET: &str = "Ak_Play_VOCT_Hammerlock_Quest_New";
pub const VO_SANCTUARY_CLAPTRAP_GREET: &str = "Ak_Play_VOCT_Claptrap_Quest_New";
pub(super) const VO_SANCTUARY_ARRIVAL_ANGEL: &str = "Ak_Play_VO_Ep4_Pt1_01_Echo_Angel";
pub(super) const VO_SANCTUARY_DAVIS_MOONSHOTS: &str = "Ak_Play_VO_Ep4_Pt4_08_EchoX_LtDavis";
pub(super) const VO_SANCTUARY_DAVIS_OPEN_GATE: &str = "Ak_Play_VO_Ep4_Pt4_03_EchoX_LtDavis";
pub(super) const VO_SANCTUARY_JACK_BROADCAST: &str = "Ak_Play_VO_Ep4_Pt1_02a_Echo_Jack";
pub(super) const VO_SANCTUARY_SCOOTER_PLAN_B: &str = "Ak_Play_VO_Ep4_Pt4_13_EchoX_Scooter";
pub(super) const VO_SANCTUARY_ROLAND_HQ: &str = "Ak_Play_VO_Ep4_Pt4_17_Echo_Roland";
pub(super) const VO_SANCTUARY_ZED_GREET: &str = "Ak_Play_VOCT_Zed_Quest_New";
pub(super) const VO_SANCTUARY_TANNIS_GREET: &str = "Ak_Play_VOCT_Tannis_Quest_New";
pub(super) const VO_SANCTUARY_MARCUS_INTRO: &str = "Ak_Play_VO_Ep4_Pt2_26_Live_Marcus";
pub(super) const VO_SANCTUARY_EARL_GREET: &str = "Ak_Play_VO_Ep4_Pt3_08_EchoX_CrazyEarl";
pub(super) const VO_SANCTUARY_MOXXI_GREET: &str = "Ak_Play_VOCT_Moxxi_Quest_New";
pub(super) const VO_SANCTUARY_LILITH_GREET: &str = "Ak_Play_VOCT_Lilith_Quest_New";

pub(super) const SANCTUARY_COOKED_VO_EVENTS: &[&str] = &[
    VO_SANCTUARY_ARRIVAL_ANGEL,
    VO_SANCTUARY_FIRST_ARRIVAL,
    VO_SANCTUARY_DAVIS_MOONSHOTS,
    VO_SANCTUARY_DAVIS_OPEN_GATE,
    VO_SANCTUARY_JACK_BROADCAST,
    VO_SANCTUARY_SCOOTER_GREET,
    VO_SANCTUARY_SCOOTER_PLAN_B,
    VO_SANCTUARY_ROLAND_HQ,
    VO_SANCTUARY_ZED_GREET,
    VO_SANCTUARY_TANNIS_GREET,
    VO_SANCTUARY_MARCUS_INTRO,
    VO_SANCTUARY_MARCUS_GREET,
    VO_SANCTUARY_EARL_GREET,
    VO_SANCTUARY_MOXXI_GREET,
    VO_SANCTUARY_LILITH_GREET,
    VO_SANCTUARY_HAMMERLOCK_GREET,
    VO_SANCTUARY_CLAPTRAP_GREET,
];
/// Verified BL2 Wwise Claptrap locomotion and servo/foley cues confirmed `SFX=True` in
/// `Audio_Banks.pck` (cadence & cooldowns are **UNVERIFIED** host heuristics).
pub(super) const CLAPTRAP_RUN_START_SFX: &str = "Ak_Play_Claptrap_Run_Start_V2";
#[cfg(test)]
pub(super) const CLAPTRAP_RUN_SHORT_SFX: [&str; 3] = [
    "Ak_Play_Claptrap_Run_Short_1a",
    "Ak_Play_Claptrap_Run_Short_point7",
    "Ak_Play_Claptrap_Run_Short_point5",
];
pub(super) const CLAPTRAP_RUN_END_SFX: &str = "Ak_Play_Claptrap_Run_End_V2";
#[cfg(test)]
pub(super) const CLAPTRAP_SERVO_POOL: [&str; 5] = [
    "Ak_Play_CT_ServoHeavy_Single_01",
    "Ak_Play_CT_ServoLight_SingleShort",
    "Ak_Play_CT_Shoulder",
    "Ak_Play_Claptrap_Flaps",
    CLAPTRAP_TYPING_SFX,
];
pub(super) const CLAPTRAP_TYPING_SFX: &str = "Ak_Play_Fol_Claptrap_Typing";
/// Verified BL2 Wwise power-switch, blast-door, and Bullymong/Knuckle Dragger combat audio events
/// confirmed in `Glacial_Dynamic.upk` (`UNVERIFIED` live-game attenuation & trigger timing).
pub(super) const POWER_SWITCH_CONFIRM_SFX: &str = "Ak_Play_Obj_Button_Success";
pub(super) const QUICK_DOOR_OPEN_SFX: &str = "Ak_Play_Obj_Door_Open_Quick";
pub(super) const METAL_GATE_OPEN_SFX: &str = "Ak_Play_Obj_Door_Open_Metal_Big";
pub(super) const BULLYMONG_VOX_ROAR_SFX: &str = "Ak_Play_Mon_BMong_Vox_Roar";
pub(super) const BULLYMONG_VOX_PAIN_SFX: &str = "Ak_Play_Mon_BMong_Vox_Pain";
pub(super) const BULLYMONG_VOX_DEATH_SFX: &str = "Ak_Play_Mon_BMong_Vox_Death";
/// Duration (seconds) for the 3D pistol cabinet doors to swing open after looting (`UNVERIFIED`).
pub(super) const PISTOL_CABINET_DOOR_OPEN_DURATION_SEC: f32 = 0.55;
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
pub(super) const BARGE_GATE_HACK_DURATION_SEC: f32 = 5.5;
/// Scripted Frostbite Crevasse `HyperionContainerDoor` stop-and-open beat duration (**UNVERIFIED**).
pub(super) const CREVASSE_CONTAINER_GATE_OPEN_SEC: f32 = 2.2;
/// Maximum angular yaw slew rate (rad/s) for Claptrap's smooth curved wheel turning
/// (live `oracle_v2` `RotationRate.Yaw = 40000` -> `219.73 deg/s = 3.835 rad/s`; exact host damping
/// curve & jitter deadband **UNVERIFIED**).
pub const CLAPTRAP_TURN_RATE_RAD_PER_SEC: f32 = 3.835;
/// Exponential yaw smoothing time constant (seconds; **UNVERIFIED** host polish).
pub(super) const CLAPTRAP_YAW_SMOOTH_TAU_SEC: f64 = 0.23;
/// Tiny yaw jitter deadband (`1.0 deg <= 2 deg`) for player-facing look-at tracking (**UNVERIFIED**).
pub(super) const CLAPTRAP_LOOK_AT_DEADBAND_RAD: f32 = 0.0175;
/// Maximum horizontal distance (uu) at which sighted Claptrap smoothly faces the player (**UNVERIFIED**).
pub(super) const CLAPTRAP_LOOK_AT_RANGE_UU: f32 = 2_400.0;
/// Maximum angular yaw slew rate (rad/s) for non-Claptrap NPC turning (**UNVERIFIED**).
pub(super) const NPC_TURN_RATE_RAD_PER_SEC: f32 = 6.0;
/// Cooked WEM-matched fallback VO durations (seconds) for Chapter 1 opening & shelter beats
/// (`Audio_Banks.pck` / `English(US)/Audio_Banks.pck` WEM lengths rounded up cleanly; host
/// pacing alignment remains **UNVERIFIED** live).
pub(super) const VO_EP1_INTRO_DIG_DURATION_SEC: f32 = 4.7;
pub(super) const VO_EP1_INTRO_ALIVE_DURATION_SEC: f32 = 9.2;
pub(super) const VO_EP1_INTRO_ECHO_DURATION_SEC: f32 = 13.4;
pub(super) const VO_EP1_ECHO_HANDOVER_DURATION_SEC: f32 = 12.0;
pub(super) const VO_EP1_FOLLOW_GO_DURATION_SEC: f32 = 14.7;
pub(super) const VO_EP1_ANGEL_ECHO_DURATION_SEC: f32 = 7.1;
pub(super) const VO_EP1_ADDED_SECURITY_DURATION_SEC: f32 = 5.2;
pub(super) const VO_EP1_EYE_RIP_ECHO_DURATION_SEC: f32 = 1.5;
pub(super) const VO_EP1_EYE_RIP_BLIND_DURATION_SEC: f32 = 1.5;

/// Minimum and maximum bounds (seconds) enforced on measured fallback VO durations so localized
/// subtitles and ECHO caller portraits stay legible without stalling indefinitely
/// (`measured from local Audio_Banks.pck WEM headers; host subtitle hold pacing UNVERIFIED`;
/// AI-assisted (Antigravity / remote zuhuPC worker)).
pub const COOKED_VO_DURATION_MIN_SEC: f32 = 1.5;
pub const COOKED_VO_DURATION_MAX_SEC: f32 = 25.0;

/// Measured Wwise WEM fallback VO durations (seconds) for Chapter 2 (`SouthernShelf_P`) story
/// beats (`measured from local Audio_Banks.pck WEM headers; host subtitle hold pacing UNVERIFIED`;
/// AI-assisted (Antigravity / remote zuhuPC worker)).
pub(super) const VO_EP2_LIARS_BERG_ARRIVAL_DURATION_SEC: f32 = 12.8;
pub(super) const VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME_DURATION_SEC: f32 = 13.4;
pub(super) const VO_EP2_HAMMERLOCK_GREETING_DURATION_SEC: f32 = 3.2;
pub(super) const VO_EP2_HAMMERLOCK_EYE_REPAIR_DURATION_SEC: f32 = 2.3;
pub(super) const VO_EP2_CLAPTRAP_EYE_REPAIRED_DURATION_SEC: f32 = 7.2;
pub(super) const VO_EP2_HAMMERLOCK_BERG_CLEARED_DURATION_SEC: f32 = 8.1;
pub(super) const VO_EP2_HAMMERLOCK_SHIELD_GIFT_DURATION_SEC: f32 = 3.1;
pub(super) const VO_EP2_HAMMERLOCK_BEST_MINION_DURATION_SEC: f32 = 18.1;
pub(super) const VO_EP2_CLAPTRAP_FUSE_BOX_DURATION_SEC: f32 = 7.4;
pub(super) const VO_EP2_BOOM_BEWM_ENCOUNTER_DURATION_SEC: f32 = 8.8;
pub(super) const VO_EP2_BOOM_BEWM_TAUNT_DURATION_SEC: f32 = 2.2;
pub(super) const VO_EP2_BOOM_BEWM_DEFEAT_DURATION_SEC: f32 = 5.6;
pub(super) const VO_EP2_FLYNT_SHIP_ELEVATOR_DURATION_SEC: f32 = 6.0;
pub(super) const VO_EP2_FLYNT_TAUNT_DURATION_SEC: f32 = 13.2;
pub(super) const VO_EP2_FLYNT_FLAME_TAUNT_DURATION_SEC: f32 = 12.8;
pub(super) const VO_EP2_FLYNT_DEFEAT_DURATION_SEC: f32 = 3.3;
pub(super) const VO_EP2_BOARD_CLAPTRAP_BOAT_DURATION_SEC: f32 = 6.6;

/// Measured Wwise WEM fallback VO durations (seconds) for Chapter 3 (`Ice_P`) story beats
/// (`measured from local Audio_Banks.pck WEM headers; host subtitle hold pacing UNVERIFIED`;
/// `VO_EP3_SANCTUARY_GATE_POWERED` uses its primary/longest simultaneous action layer;
/// AI-assisted (Antigravity / remote zuhuPC worker)).
pub(super) const VO_EP3_ARRIVAL_ANGEL_DURATION_SEC: f32 = 9.9;
pub(super) const VO_EP3_ARRIVAL_SCOOTER_DURATION_SEC: f32 = 9.8;
pub(super) const VO_EP3_CATCH_A_RIDE_ONLINE_DURATION_SEC: f32 = 4.0;
pub(super) const VO_EP3_BRIDGE_COLLAPSE_DURATION_SEC: f32 = 7.6;
pub(super) const VO_EP3_REISS_DISTRESS_DURATION_SEC: f32 = 6.2;
pub(super) const VO_EP3_REISS_BANDITS_CLEARED_DURATION_SEC: f32 = 10.9;
pub(super) const VO_EP3_REISS_BANDITS_CLEARED_SCOOTER_DURATION_SEC: f32 = 8.4;
pub(super) const VO_EP3_POWER_CORE_PICKUP_DURATION_SEC: f32 = 12.3;
pub(super) const VO_EP3_SANCTUARY_GATE_DAVIS_DURATION_SEC: f32 = 4.2;
pub(super) const VO_EP3_SANCTUARY_GATE_POWERED_DURATION_SEC: f32 = 12.8;

/// Measured Wwise WEM fallback VO durations (seconds) for Chapter 4 (`Sanctuary_P`) arrival and
/// hub NPC beats (`measured from local Audio_Banks.pck WEM headers; host subtitle hold pacing
/// UNVERIFIED`; `RanSeqCntr` contextual greetings hold near the upper variant take, floored at
/// `1.5 s`; AI-assisted (Antigravity / remote zuhuPC worker)).
pub(super) const VO_SANCTUARY_ARRIVAL_ANGEL_DURATION_SEC: f32 = 11.3;
pub(super) const VO_SANCTUARY_FIRST_ARRIVAL_DURATION_SEC: f32 = 10.8;
pub(super) const VO_SANCTUARY_DAVIS_MOONSHOTS_DURATION_SEC: f32 = 6.0;
pub(super) const VO_SANCTUARY_DAVIS_OPEN_GATE_DURATION_SEC: f32 = 10.3;
pub(super) const VO_SANCTUARY_JACK_BROADCAST_DURATION_SEC: f32 = 7.2;
pub(super) const VO_SANCTUARY_SCOOTER_GREET_DURATION_SEC: f32 = 15.0;
pub(super) const VO_SANCTUARY_SCOOTER_PLAN_B_DURATION_SEC: f32 = 21.8;
pub(super) const VO_SANCTUARY_ROLAND_HQ_DURATION_SEC: f32 = 18.1;
pub(super) const VO_SANCTUARY_ZED_GREET_DURATION_SEC: f32 = 6.1;
pub(super) const VO_SANCTUARY_TANNIS_GREET_DURATION_SEC: f32 = 3.2;
pub(super) const VO_SANCTUARY_MARCUS_INTRO_DURATION_SEC: f32 = 1.9;
pub(super) const VO_SANCTUARY_MARCUS_GREET_DURATION_SEC: f32 = 2.5;
pub(super) const VO_SANCTUARY_EARL_GREET_DURATION_SEC: f32 = 11.5;
pub(super) const VO_SANCTUARY_MOXXI_GREET_DURATION_SEC: f32 = 2.6;
pub(super) const VO_SANCTUARY_LILITH_GREET_DURATION_SEC: f32 = 1.5;
pub(super) const VO_SANCTUARY_HAMMERLOCK_GREET_DURATION_SEC: f32 = 4.6;
pub(super) const VO_SANCTUARY_CLAPTRAP_GREET_DURATION_SEC: f32 = 3.4;

const COOKED_VO_FALLBACK_DURATIONS: &[(&str, f32)] = &[
    // Chapter 1 (`Glacial_P`)
    (VO_EP1_INTRO_DIG, VO_EP1_INTRO_DIG_DURATION_SEC),
    (VO_EP1_INTRO_ALIVE, VO_EP1_INTRO_ALIVE_DURATION_SEC),
    (VO_EP1_INTRO_ECHO, VO_EP1_INTRO_ECHO_DURATION_SEC),
    (VO_EP1_ECHO_HANDOVER, VO_EP1_ECHO_HANDOVER_DURATION_SEC),
    (VO_EP1_FOLLOW_GO, VO_EP1_FOLLOW_GO_DURATION_SEC),
    (VO_EP1_ANGEL_ECHO, VO_EP1_ANGEL_ECHO_DURATION_SEC),
    (VO_EP1_ADDED_SECURITY, VO_EP1_ADDED_SECURITY_DURATION_SEC),
    (VO_EP1_EYE_RIP_ECHO, VO_EP1_EYE_RIP_ECHO_DURATION_SEC),
    (VO_EP1_EYE_RIP_BLIND, VO_EP1_EYE_RIP_BLIND_DURATION_SEC),
    // Chapter 2 (`SouthernShelf_P`)
    (VO_EP2_LIARS_BERG_ARRIVAL, VO_EP2_LIARS_BERG_ARRIVAL_DURATION_SEC),
    (VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME, VO_EP2_CLAPTRAP_LIARS_BERG_WELCOME_DURATION_SEC),
    (VO_EP2_HAMMERLOCK_GREETING, VO_EP2_HAMMERLOCK_GREETING_DURATION_SEC),
    (VO_EP2_HAMMERLOCK_EYE_REPAIR, VO_EP2_HAMMERLOCK_EYE_REPAIR_DURATION_SEC),
    (VO_EP2_CLAPTRAP_EYE_REPAIRED, VO_EP2_CLAPTRAP_EYE_REPAIRED_DURATION_SEC),
    (VO_EP2_HAMMERLOCK_BERG_CLEARED, VO_EP2_HAMMERLOCK_BERG_CLEARED_DURATION_SEC),
    (VO_EP2_HAMMERLOCK_SHIELD_GIFT, VO_EP2_HAMMERLOCK_SHIELD_GIFT_DURATION_SEC),
    (VO_EP2_HAMMERLOCK_BEST_MINION, VO_EP2_HAMMERLOCK_BEST_MINION_DURATION_SEC),
    (VO_EP2_CLAPTRAP_FUSE_BOX, VO_EP2_CLAPTRAP_FUSE_BOX_DURATION_SEC),
    (VO_EP2_BOOM_BEWM_ENCOUNTER, VO_EP2_BOOM_BEWM_ENCOUNTER_DURATION_SEC),
    (VO_EP2_BOOM_BEWM_TAUNT, VO_EP2_BOOM_BEWM_TAUNT_DURATION_SEC),
    (VO_EP2_BOOM_BEWM_DEFEAT, VO_EP2_BOOM_BEWM_DEFEAT_DURATION_SEC),
    (VO_EP2_FLYNT_SHIP_ELEVATOR, VO_EP2_FLYNT_SHIP_ELEVATOR_DURATION_SEC),
    (VO_EP2_FLYNT_TAUNT, VO_EP2_FLYNT_TAUNT_DURATION_SEC),
    (VO_EP2_FLYNT_FLAME_TAUNT, VO_EP2_FLYNT_FLAME_TAUNT_DURATION_SEC),
    (VO_EP2_FLYNT_DEFEAT, VO_EP2_FLYNT_DEFEAT_DURATION_SEC),
    (VO_EP2_BOARD_CLAPTRAP_BOAT, VO_EP2_BOARD_CLAPTRAP_BOAT_DURATION_SEC),
    // Chapter 3 (`Ice_P`)
    (VO_EP3_ARRIVAL_ANGEL, VO_EP3_ARRIVAL_ANGEL_DURATION_SEC),
    (VO_EP3_ARRIVAL_SCOOTER, VO_EP3_ARRIVAL_SCOOTER_DURATION_SEC),
    (VO_EP3_CATCH_A_RIDE_ONLINE, VO_EP3_CATCH_A_RIDE_ONLINE_DURATION_SEC),
    (VO_EP3_BRIDGE_COLLAPSE, VO_EP3_BRIDGE_COLLAPSE_DURATION_SEC),
    (VO_EP3_REISS_DISTRESS, VO_EP3_REISS_DISTRESS_DURATION_SEC),
    (VO_EP3_REISS_BANDITS_CLEARED, VO_EP3_REISS_BANDITS_CLEARED_DURATION_SEC),
    (VO_EP3_REISS_BANDITS_CLEARED_SCOOTER, VO_EP3_REISS_BANDITS_CLEARED_SCOOTER_DURATION_SEC),
    (VO_EP3_POWER_CORE_PICKUP, VO_EP3_POWER_CORE_PICKUP_DURATION_SEC),
    (VO_EP3_SANCTUARY_GATE_DAVIS, VO_EP3_SANCTUARY_GATE_DAVIS_DURATION_SEC),
    (VO_EP3_SANCTUARY_GATE_POWERED, VO_EP3_SANCTUARY_GATE_POWERED_DURATION_SEC),
    // Chapter 4 (`Sanctuary_P`)
    (VO_SANCTUARY_ARRIVAL_ANGEL, VO_SANCTUARY_ARRIVAL_ANGEL_DURATION_SEC),
    (VO_SANCTUARY_FIRST_ARRIVAL, VO_SANCTUARY_FIRST_ARRIVAL_DURATION_SEC),
    (VO_SANCTUARY_DAVIS_MOONSHOTS, VO_SANCTUARY_DAVIS_MOONSHOTS_DURATION_SEC),
    (VO_SANCTUARY_DAVIS_OPEN_GATE, VO_SANCTUARY_DAVIS_OPEN_GATE_DURATION_SEC),
    (VO_SANCTUARY_JACK_BROADCAST, VO_SANCTUARY_JACK_BROADCAST_DURATION_SEC),
    (VO_SANCTUARY_SCOOTER_GREET, VO_SANCTUARY_SCOOTER_GREET_DURATION_SEC),
    (VO_SANCTUARY_SCOOTER_PLAN_B, VO_SANCTUARY_SCOOTER_PLAN_B_DURATION_SEC),
    (VO_SANCTUARY_ROLAND_HQ, VO_SANCTUARY_ROLAND_HQ_DURATION_SEC),
    (VO_SANCTUARY_ZED_GREET, VO_SANCTUARY_ZED_GREET_DURATION_SEC),
    (VO_SANCTUARY_TANNIS_GREET, VO_SANCTUARY_TANNIS_GREET_DURATION_SEC),
    (VO_SANCTUARY_MARCUS_INTRO, VO_SANCTUARY_MARCUS_INTRO_DURATION_SEC),
    (VO_SANCTUARY_MARCUS_GREET, VO_SANCTUARY_MARCUS_GREET_DURATION_SEC),
    (VO_SANCTUARY_EARL_GREET, VO_SANCTUARY_EARL_GREET_DURATION_SEC),
    (VO_SANCTUARY_MOXXI_GREET, VO_SANCTUARY_MOXXI_GREET_DURATION_SEC),
    (VO_SANCTUARY_LILITH_GREET, VO_SANCTUARY_LILITH_GREET_DURATION_SEC),
    (VO_SANCTUARY_HAMMERLOCK_GREET, VO_SANCTUARY_HAMMERLOCK_GREET_DURATION_SEC),
    (VO_SANCTUARY_CLAPTRAP_GREET, VO_SANCTUARY_CLAPTRAP_GREET_DURATION_SEC),
];

fn vo_event_name_matches(candidate: &str, canonical: &str) -> bool {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.eq_ignore_ascii_case(canonical) {
        return true;
    }
    let cand_no_ak = trimmed
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("ak_"))
        .map_or(trimmed, |_| &trimmed[3..]);
    let canon_no_ak = canonical
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("ak_"))
        .map_or(canonical, |_| &canonical[3..]);
    cand_no_ak.eq_ignore_ascii_case(canon_no_ak)
}

/// Looks up the measured Wwise WEM fallback duration (seconds, bounded finite `1.5..=25.0 s`) for
/// a wired Chapter 1–4 VO event name (ASCII case-insensitive, accepting optional `Ak_` prefix),
/// returning `None` for unknown or empty event names.
///
/// Provenance: `measured from local Audio_Banks.pck WEM headers; host subtitle hold pacing
/// UNVERIFIED` (AI-assisted (Antigravity / remote zuhuPC worker)).
pub fn cooked_vo_fallback_duration_sec(event_name: &str) -> Option<f32> {
    let trimmed = event_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    for &(canonical, duration_sec) in COOKED_VO_FALLBACK_DURATIONS {
        if vo_event_name_matches(trimmed, canonical) {
            return duration_sec
                .is_finite()
                .then(|| duration_sec.clamp(COOKED_VO_DURATION_MIN_SEC, COOKED_VO_DURATION_MAX_SEC));
        }
    }
    None
}
/// Host `HudBootupModule::Health` duration (`12.0 s`) so `44.87 + 12.0 = 56.87 s <= 57.25 s`,
/// letting `"WINDSHEAR WASTE"` discovery and `"MY FIRST GUN"` accepted fanfare fire cleanly
/// BEFORE Act 2 finishes and Claptrap starts escort (**UNVERIFIED** host pacing).
pub(super) const HEALTH_HUD_BOOTUP_DURATION_SEC: f32 = 12.0;
/// Brief beckon pause (seconds) before Claptrap accelerates down the snowfield at the natural
/// Act 2 -> Escort transition so he does not bolt away mid-sentence (**UNVERIFIED** host pacing).
pub(super) const CLAPTRAP_ESCORT_START_BECKON_PAUSE_SEC: f32 = 1.5;
/// Minimum horizontal distance (uu) from spawn at which the player starting up the first ridge
/// triggers Angel's Beat 4 ECHO cleanly after `VO_EP1_FOLLOW_GO` was queued (**UNVERIFIED**).
pub(super) const ANGEL_ECHO_RIDGE_ADVANCE_DIST_UU: f64 = 350.0;
/// Cooked Front Door scanner/open Matinee duration (`InterpData_2 = 3.51 s`; **UNVERIFIED**).
pub(super) const FRONT_DOOR_SCAN_DURATION_SEC: f32 = 3.51;
/// Total hold duration (seconds) at Claptrap's Place Front Door so Claptrap finishes
/// `VO_EP1_ADDED_SECURITY` (`1.52 + 5.223 = 6.743 s`) before rolling into `ShelterStage`
/// (**UNVERIFIED** host pacing).
pub(super) const FRONT_DOOR_HOLD_DURATION_SEC: f32 = 6.75;
/// Cooked Front Door unlock/open event timestamp (`InterpData_2` `Open` at `3.20 s`; **UNVERIFIED**).
pub(super) const FRONT_DOOR_OPEN_AT_SEC: f32 = 3.20;
/// Rendezvous range (uu) within which the player must approach the locked Front Door for Claptrap
/// to scan and open it (`UNVERIFIED` host choreography).
pub(super) const FRONT_DOOR_RENDEZVOUS_RANGE_UU: f64 = 600.0;
/// Cooked Knuckle Dragger Eye-Rip ambush duration inside Claptrap's Place (`InterpData_11`,
/// `12.0 s`; live runtime parity **UNVERIFIED**).
pub const EYE_RIP_CUTSCENE_DURATION_SEC: f32 = 12.0;
/// Cooked `ToggleEyeOff` event timestamp inside `InterpData_11` (`8.20 s`; **UNVERIFIED**).
pub const EYE_RIP_TOGGLE_EYE_OFF_SEC: f32 = 8.20;
/// Committed final Claptrap world pose at the end of `Glacial_Dynamic.upk` `InterpData_11`
/// (`t >= 10.5 s` visibility handoff from Matinee Claptrap back to live gameplay `"claptrap"`; **UNVERIFIED**).
pub const EYE_RIP_CLAPTRAP_FINAL_POS_UU: [f32; 3] = [28_487.0, 18_666.0, 7_458.0];
/// Recommended upward floor-probe distance (uu) for Claptrap indoors (`FrontDoor` / `ShelterStage` /
/// courtyard doors) so he never snaps up onto doorway lintels (**UNVERIFIED**).
pub const CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU: f64 = 32.0;
/// Recommended upward floor-probe distance (uu) for Claptrap outdoors across Windshear snowdrifts (**UNVERIFIED**).
pub const CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU: f64 = 64.0;
/// Maximum horizontal chord length (uu) kept between consecutive Beat 5 escort waypoints before
/// subdividing into tighter sub-segments for collision steering (**UNVERIFIED**).
pub const CLAPTRAP_ESCORT_MAX_SEGMENT_UU: f64 = 350.0;

/// Verified BL2 Wwise opening hand-in-snow, front-door beam, eye-rip VO, and cabinet foley cues
/// confirmed in `Glacial_Dynamic.upk` (exact live-game trigger timing **UNVERIFIED**).
pub(super) const AK_PLAYER_HAND_SNOW_01: &str = "Ak_Play_Seq_Ep01_Player_Hand_Snow_01";
pub(super) const AK_PLAYER_HAND_SNOW_02: &str = "Ak_Play_Seq_Ep01_Player_Hand_Snow_02";
pub(super) const AK_PLAYER_SNOW_RISE: &str = "Ak_Play_Seq_Ep01_Player_Snow_Rise";
pub(super) const AK_OBJ_ID_BEAM_START: &str = "Ak_Play_Obj_ID_Beam_Start";
pub(super) const AK_OBJ_ID_BEAM_END: &str = "Ak_Play_Obj_ID_Beam_End";
pub(super) const AK_METAL_CRATE_OPEN: &str = "Ak_Play_Metal_Crate_Open";
pub(super) const VO_EP1_ADDED_SECURITY: &str = "Ak_Play_VO_Ep2_Pt1_06_Live_Claptrap";
pub(super) const VO_EP1_YOU_MADE_IT: &str = "Ak_Play_VO_Ep2_Pt1_12_Live_Claptrap";
pub(super) const VO_EP1_EYE_RIP_ECHO: &str = "Ak_Play_VO_Ep17_Pt1_09g_EchoX_Claptrap_01";
pub(super) const VO_EP1_EYE_RIP_BLIND: &str = "Ak_Play_VO_Ep2_Pt1_16_live_Claptrap";
/// Throttled Beat 5 wait-beckon VO event emitted when Claptrap waits long at a rendezvous gate
/// (confirmed `Play_VO_Ep2_Pt1_05a_Live_Claptrap` in `English(US)/Audio_Banks.pck`; **UNVERIFIED** live timing).
pub const VO_EP1_WAIT_BECKON: &str = "Ak_Play_VO_Ep2_Pt1_05a_Live_Claptrap";

/// Maximum number of `NextNodes` forward links retained per cooked AI move node.
pub const MAX_MOVE_NODE_NEXT_LINKS: usize = 4;
/// Maximum horizontal/3D edge length (uu) admitted for `PreviousNodes` links in
/// [`reconstruct_move_node_path`], retaining authored corridor hops such as `_1 -> _3`
/// (`1,923.1 uu`) while rejecting multi-thousand-uu designer catch-up overrides such as the
/// `11,560 uu` `WillowAIMoveNode_72 -> _71` frozen-pond air-bridge (`UNVERIFIED` host bound).
pub const MAX_LINK_HOP_DIST_UU: f64 = 2_100.0;
/// Minimum door `open_fraction` (`0.0..=1.0`) required before Claptrap may cross through a doorway
/// without phasing through the closing/opening leaf (`UNVERIFIED` host clearance).
pub(super) const CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC: f32 = 0.85;
/// Horizontal XY standoff radius (uu) around any non-open door center that holds Claptrap at the
/// approach threshold (`CLAPTRAP_CYLINDER_RADIUS_UU + 90.0 = 130.0 uu`; `UNVERIFIED`).
pub(super) const CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU: f64 = (CLAPTRAP_CYLINDER_RADIUS_UU as f64) + 90.0;
/// Maximum number of `PreviousNodes` links retained per cooked AI move node.
pub const MAX_MOVE_NODE_PREV_LINKS: usize = 4;
/// Claptrap locomotion & follow-along pacing (uu/s, uu, s; live `oracle_v2/claptrap_props_and_path.json`
/// confirms `GroundSpeed = 450 uu/s`, `Run_Start_V2`/`Run_End_V2` only on start/stop transitions, and
/// uninterrupted ~2,760 uu roll straight to the next cooked Kismet wait gate even when the player
/// stands completely still at spawn; host fallback speeds/leashes remain **UNVERIFIED**).
pub(super) const CLAPTRAP_MOVE_SPEED_UU_PER_SEC: f64 = 240.0;
pub(super) const CLAPTRAP_ESCORT_CLOSE_SPEED_UU_PER_SEC: f64 = 380.0;
pub(super) const CLAPTRAP_ESCORT_TRAILING_SPEED_UU_PER_SEC: f64 = 260.0;
pub(super) const CLAPTRAP_ESCORT_ADVANCE_SPEED_UU_PER_SEC: f64 = 450.0;
pub(super) const CLAPTRAP_ESCORT_SLOWDOWN_DIST_UU: f64 = 750.0;
/// Gentle mid-snowfield wait-for-player leash (uu) used on escort legs and Blind Claptrap's
/// shack-exit escort so Claptrap slows down past `750 uu` and pauses/beckons past `1,100 uu`
/// instead of abandoning the player into the snowstorm mid-sentence (**UNVERIFIED** host pacing).
pub(super) const CLAPTRAP_WAIT_PLAYER_DIST_UU: f64 = 1_100.0;
pub(super) const CLAPTRAP_RESUME_PLAYER_DIST_UU: f64 = 750.0;
/// Minimum cooldown (seconds) between Claptrap servo/foley gesture cues so cues never stack
/// (**UNVERIFIED**).
pub(super) const CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC: f32 = 1.6;
/// Distance (uu) at which Claptrap auto-opens Claptrap's Place front entrance door (**UNVERIFIED**).
pub(super) const CLAPTRAP_FRONT_DOOR_OPEN_RANGE_UU: f64 = 320.0;
/// UNVERIFIED host timing shared with the overlay's delayed `*_FLAVORTEXT` sting (`0.301`).
pub(super) const BOSS_INTRO_FLAVORTEXT_PROGRESS: f32 = crate::overlay::BOSS_INTRO_FLAVOR_START;
/// Flanking Bullymong minion spawn offsets relative to Knuckle Dragger (`>= 240 uu` lateral
/// separation so the right-hand minion never clips Knuckle Dragger's arm; **UNVERIFIED**).
pub(super) const KD_FLANK_MONGLET_FORWARD_OFFSET_UU: f32 = -140.0;
pub(super) const KD_FLANK_MONGLET_LATERAL_OFFSET_UU: f32 = 260.0;
/// Sight/aggro trigger distance (uu) for one-shot boss intro cards (`UNVERIFIED`).
pub(super) const BOSS_INTRO_TRIGGER_RANGE_UU: f32 = 1_200.0;
/// Distance (uu) within which hostile story actors orient and engage the player (`UNVERIFIED`).
pub(super) const ENEMY_AGGRO_RANGE_UU: f32 = 1_500.0;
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
pub(super) const NPC_LOOK_AT_RANGE_UU: f32 = 900.0;
/// Maximum single-tick `dt_sec` accepted before clamping (`UNVERIFIED` safety bound).
pub(super) const MAX_STEP_DT_SEC: f32 = 10.0;
/// Active display duration (seconds) for world discovery banners (`UNVERIFIED`).
pub(super) const WORLD_DISCOVERY_DISPLAY_SEC: f32 = 4.0;
/// Active display duration (seconds) for mission acceptance/completion fanfares (`UNVERIFIED`).
pub(super) const MISSION_FANFARE_DISPLAY_SEC: f32 = 3.0;
/// Friendly NPC talk-gesture animation duration (seconds) after interaction (`UNVERIFIED`).
pub(super) const NPC_TALK_ANIM_SEC: f32 = 2.5;
/// Minimum cosine alignment for directional aim preference during `[E]` interact (`UNVERIFIED`).
pub(super) const INTERACT_AIM_DOT_MIN: f64 = 0.25;
/// Close-range proximity distance (uu) allowing `[E]` interact regardless of exact pitch (`UNVERIFIED`).
pub(super) const INTERACT_CLOSE_PROXIMITY_UU: f64 = 180.0;
/// Number of Bandits in Chapter 2's Liar's Berg opening raid wave (`UNVERIFIED`).
pub(super) const LIARS_BERG_BANDIT_WAVE_COUNT: u32 = 3;
/// Destructible HP for Chapter 2's Liar's Berg electric fence fuse box (`UNVERIFIED`).
pub(super) const LIARS_BERG_FUSE_BOX_HP: f32 = 100.0;
/// Destructible HP for Chapter 2's hostile Big Bertha cannon turret (`UNVERIFIED`).
pub(super) const BIG_BERTHA_TURRET_HP: f32 = 350.0;
/// Trigger radius (uu) for Southern Shelf ship exit portal (`UNVERIFIED`).
pub(super) const SHIP_PORTAL_TRIGGER_RADIUS_UU: f32 = 320.0;
/// Trigger radius (uu) for Three Horns Divide Sanctuary gate portal (`UNVERIFIED`).
pub(super) const SANCTUARY_PORTAL_TRIGGER_RADIUS_UU: f32 = 300.0;
/// Proximity distance (uu) in Chapter 3 (`Ice_P`) at which Corporal Reiss broadcasts his distress
/// ECHO call near the bandit ambush camp (`UNVERIFIED` host stand-in).
pub(super) const REISS_DISTRESS_TRIGGER_RANGE_UU: f32 = 1_100.0;
/// Health ratio below which Knuckle Dragger enters enraged frenzy (`50%`; `UNVERIFIED` host stand-in).
pub const KNUCKLE_DRAGGER_ENRAGE_HP_FRAC: f32 = 0.50;
/// Health ratio below which Boom dismounts Big Bertha onto the arena floor (`60%`; `UNVERIFIED`).
pub const BOOM_DISMOUNT_HP_FRAC: f32 = 0.60;
/// Health ratio below which Captain Flynt ignites his incendiary deck-valve flame phases (`60%`;
/// `UNVERIFIED` host stand-in).
pub const FLYNT_FLAME_PHASE_HP_FRAC: f32 = 0.60;
/// Duration (seconds) of Captain Flynt's fiery deck-valve burst telegraph (`UNVERIFIED`).
pub(super) const FLYNT_DECK_TELEGRAPH_SEC: f32 = 1.2;
/// Duration (seconds) of Captain Flynt's `FireImmune` flame-cloak enraged window (`UNVERIFIED`).
pub(super) const FLYNT_FLAME_CLOAK_DURATION_SEC: f32 = 5.0;
/// Duration (seconds) of Captain Flynt's post-cloak vent/cooldown window (`UNVERIFIED`).
pub(super) const FLYNT_FLAME_COOLDOWN_SEC: f32 = 4.0;
/// Extra precision crit bonus multiplier on non-fire headshots against Captain Flynt during his
/// flame-cloak / vent phases (`UNVERIFIED` host stand-in).
pub(super) const FLYNT_NON_FIRE_CRIT_BONUS_MULT: f32 = 1.25;

