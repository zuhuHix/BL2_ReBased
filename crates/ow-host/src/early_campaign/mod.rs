//! Opening Campaign Controller — Chapters 1–3 (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` ->
//! `Sanctuary_P`) clean-room stand-in state machine. AI-assisted (Antigravity / Gemini 4 Neon).
//! All offsets, pools, radii, timings, and own-words stand-in captions are **`UNVERIFIED`**
//! host stand-ins (`AGENTS.md` rules 1 and 7); zero game payloads or verbatim dialogue appear here.


mod constants;
mod controller;
mod glacial;
mod helpers;
mod sanctuary;
mod southern_shelf;
mod three_horns;
#[cfg(test)]
mod tests;

pub use self::constants::{MISSION_MY_FIRST_GUN, MY_FIRST_GUN_REWARD_XP, MY_FIRST_GUN_REWARD_CASH, MISSION_BLINDSIDED, BLINDSIDED_REWARD_XP, BLINDSIDED_REWARD_CASH, MISSION_CLEANING_UP_THE_BERG, MISSION_BEST_MINION_EVER, MISSION_ROAD_TO_SANCTUARY, FLAG_EYE_RIP_COMPLETED, FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_GOT_FIRST_GUN, FLAG_GLACIAL_GATE_UNLOCKED, FLAG_KNUCKLE_DRAGGER_DEFEATED_ALIAS, FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_LIARS_BERG_CLEARED, FLAG_HAMMERLOCK_MET, FLAG_FLYNT_ELEVATOR_ACTIVATED, FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS, FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED, FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_REISS_BANDITS_DEFEATED, FLAG_POWER_CORE_COLLECTED, FLAG_POWER_CORE_RECOVERED, FLAG_SANCTUARY_GATE_POWERED, FLAG_ICE_SANCTUARY_GATE_UNLOCKED, FLAG_SANCTUARY_ARRIVAL_VO_PLAYED, BOSS_ID_KNUCKLE_DRAGGER, BOSS_ID_SIR_HAMMERLOCK, BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, INTERACTABLE_PISTOL_CABINET, STARTER_PISTOL_BALANCE_PATH, STARTER_PISTOL_CABINET_AMMO_BONUS, INTERACTABLE_CLAPTRAP_POWER_SWITCH, INTERACTABLE_CLAPTRAP_EYE, INTERACTABLE_LIARS_BERG_FUSE_BOX, INTERACTABLE_BIG_BERTHA_TURRET, INTERACTABLE_FLYNT_ELEVATOR_LEVER, INTERACTABLE_THREE_HORNS_CATCH_A_RIDE, INTERACTABLE_REISS_POWER_CORE, INTERACTABLE_SANCTUARY_POWER_SOCKET, DOOR_TAG_GLACIAL_GATE, DOOR_TAG_GLACIAL_DOGGY_DOOR, DOOR_TAG_GLACIAL_COURTYARD_GATE, DOOR_TAG_GLACIAL_BACK_EXIT, DOOR_TAG_GLACIAL_CREVASSE_BOULDER, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, DOOR_TAG_GLACIAL_EXIT_DOOR, DOOR_TAG_GLACIAL_FRONT_DOOR, DOOR_TAG_GLACIAL_SIDE_DOOR, DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_BOOM_BEWM_GATE, DOOR_TAG_FLYNT_ELEVATOR, DOOR_TAG_SANCTUARY_OUTER_GATE, STORY_INTERACT_RANGE_UU, VO_EP1_INTRO_DIG, VO_EP1_EYE_RECOVERED, WWISE_CIN_TITLECARD_HAMMERLOCK, WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT, WWISE_CIN_TITLECARD_BOOM_BOOM, WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT, WWISE_CIN_TITLECARD_FLYNT, WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT, WWISE_SEQ_EP02_LIARSBERG_GEN_ON, WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN, WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX, WWISE_SEQ_EP02_BOOM_BOOM_CANNON_FIRE, WWISE_SEQ_EP02_FIRE_DECK_ON, WWISE_SEQ_EP02_GATEFALL, VO_EP2_LIARS_BERG_ARRIVAL, VO_EP2_HAMMERLOCK_GREETING, VO_EP2_HAMMERLOCK_EYE_REPAIR, VO_EP2_HAMMERLOCK_BEST_MINION, VO_EP2_BOOM_BEWM_ENCOUNTER, VO_EP2_BOOM_BEWM_TAUNT, VO_EP2_FLYNT_TAUNT, VO_EP2_FLYNT_FLAME_TAUNT, VO_EP2_FLYNT_DEFEAT, VO_EP3_ARRIVAL_SCOOTER, VO_EP3_CATCH_A_RIDE_ONLINE, VO_EP3_REISS_DISTRESS, VO_EP3_REISS_BANDITS_CLEARED, VO_EP3_REISS_BANDITS_CLEARED_SCOOTER, VO_EP3_POWER_CORE_PICKUP, VO_EP3_SANCTUARY_GATE_POWERED, VO_SANCTUARY_FIRST_ARRIVAL, VO_SANCTUARY_MARCUS_GREET, VO_SANCTUARY_SCOOTER_GREET, VO_SANCTUARY_HAMMERLOCK_GREET, VO_SANCTUARY_CLAPTRAP_GREET, MAX_CHAPTER1_BULLYMONG_DENS, MAX_CHAPTER1_MOVE_NODES, OPENING_ACT1_DURATION_SEC, OPENING_ACT1_FADE_DURATION_SEC, OPENING_ACT1_SHOVEL_DETACH_SEC, OPENING_ACT1_LOOK_UNLOCK_SEC, OPENING_ACT2_DURATION_SEC, OPENING_ACT2_ECHO_PICKUP_SEC, OPENING_ACT2_ECHO_PICKUP_VISIBLE_SEC, OPENING_ACT2_ECHO_HANDOVER_SEC, CLAPTRAP_TURN_RATE_RAD_PER_SEC, EYE_RIP_CUTSCENE_DURATION_SEC, EYE_RIP_TOGGLE_EYE_OFF_SEC, EYE_RIP_CLAPTRAP_FINAL_POS_UU, CLAPTRAP_INDOOR_FLOOR_PROBE_UP_UU, CLAPTRAP_OUTDOOR_FLOOR_PROBE_UP_UU, CLAPTRAP_ESCORT_MAX_SEGMENT_UU, VO_EP1_WAIT_BECKON, MAX_MOVE_NODE_NEXT_LINKS, MAX_LINK_HOP_DIST_UU, MAX_MOVE_NODE_PREV_LINKS, EARLY_CAMPAIGN_CRIT_MULTIPLIER, BULLYMONG_MONGLET_HEALTH_MULT, BULLYMONG_BRAT_HEALTH_MULT, BULLYMONG_ADULT_HEALTH_MULT, KNUCKLE_DRAGGER_HEALTH_MULT, BOSS_BOOM_HEALTH_MULT, BOSS_BEWM_HEALTH_MULT, BOSS_CAPTAIN_FLYNT_HEALTH_MULT, BANDIT_PSYCHO_HEALTH_MULT, BANDIT_MARAUDER_HEALTH_MULT, BULLYMONG_MONGLET_MELEE_MULT, KNUCKLE_DRAGGER_MELEE_MULT, BULLYMONG_ADULT_MELEE_MULT, BULLYMONG_MONGLET_CYLINDER_RADIUS_UU, KNUCKLE_DRAGGER_CYLINDER_RADIUS_UU, BULLYMONG_ADULT_CYLINDER_RADIUS_UU, BOSS_BOOM_CYLINDER_RADIUS_UU, BOSS_BEWM_CYLINDER_RADIUS_UU, BOSS_CAPTAIN_FLYNT_CYLINDER_RADIUS_UU, BANDIT_MARAUDER_CYLINDER_RADIUS_UU, BANDIT_PSYCHO_CYLINDER_RADIUS_UU, CLAPTRAP_CYLINDER_RADIUS_UU, SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC, PRIMAL_BEAST_HEAD_CRIT_RADIUS_UU, PRIMAL_BEAST_NECK_CRIT_RADIUS_UU, bl2_p1_enemy_max_health, bl2_p1_enemy_applied_melee_damage, actor_cylinder_radius_uu, KNUCKLE_DRAGGER_ENRAGE_HP_FRAC, BOOM_DISMOUNT_HP_FRAC, FLYNT_FLAME_PHASE_HP_FRAC};
use self::constants::{CLAPTRAP_WAVE_GREET_RANGE_UU, CLAPTRAP_FOLLOW_PROXIMITY_UU, PLAYER_CAPSULE_RADIUS_UU, PLAYER_CAPSULE_HALF_HEIGHT_UU, DEFAULT_TRIGGER_CYLINDER_RADIUS_UU, DEFAULT_TRIGGER_CYLINDER_HALF_HEIGHT_UU, CLAPTRAP_RENDEZVOUS_ARRIVE_TOLERANCE_UU, SYNTHETIC_SHELTER_TRIGGER_RADIUS_UU, VO_EP1_INTRO_ALIVE, VO_EP1_INTRO_ECHO, VO_EP1_ECHO_HANDOVER, VO_EP1_FOLLOW_GO, VO_EP1_ANGEL_ECHO, VO_EP1_IGLOO_CABINET, VO_EP1_POWER_SWITCH, VO_EP1_KNUCKLE_DRAGGER, VO_EP1_EYE_RETURNED, VO_EP1_BARGE_APPROACH, VO_EP1_BARGE_LOCKED, VO_EP1_BARGE_HACKING, VO_EP1_BARGE_ANGEL_HELP, VO_EP1_BARGE_GRANTED, VO_EP1_BARGE_OPENED, CLAPTRAP_ECHO_PICKUP_SFX, WEAPON_LOCKER_OPEN_SFX, CLAPTRAP_EYE_PICKUP_SFX, KNUCKLE_DRAGGER_TITLECARD_SFX, KNUCKLE_DRAGGER_FLAVORTEXT_SFX, CLAPTRAP_EYE_STOLEN_SFX, CLAPTRAP_RUN_START_SFX, CLAPTRAP_RUN_END_SFX, CLAPTRAP_TYPING_SFX, POWER_SWITCH_CONFIRM_SFX, QUICK_DOOR_OPEN_SFX, METAL_GATE_OPEN_SFX, BULLYMONG_VOX_ROAR_SFX, BULLYMONG_VOX_PAIN_SFX, BULLYMONG_VOX_DEATH_SFX, PISTOL_CABINET_DOOR_OPEN_DURATION_SEC, BARGE_GATE_HACK_DURATION_SEC, CREVASSE_CONTAINER_GATE_OPEN_SEC, CLAPTRAP_YAW_SMOOTH_TAU_SEC, CLAPTRAP_LOOK_AT_DEADBAND_RAD, CLAPTRAP_LOOK_AT_RANGE_UU, NPC_TURN_RATE_RAD_PER_SEC, FRONT_DOOR_SCAN_DURATION_SEC, FRONT_DOOR_OPEN_AT_SEC, FRONT_DOOR_RENDEZVOUS_RANGE_UU, AK_PLAYER_HAND_SNOW_01, AK_PLAYER_HAND_SNOW_02, AK_PLAYER_SNOW_RISE, AK_OBJ_ID_BEAM_START, AK_OBJ_ID_BEAM_END, AK_METAL_CRATE_OPEN, VO_EP1_ADDED_SECURITY, VO_EP1_YOU_MADE_IT, VO_EP1_EYE_RIP_ECHO, VO_EP1_EYE_RIP_BLIND, CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC, CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU, CLAPTRAP_MOVE_SPEED_UU_PER_SEC, CLAPTRAP_ESCORT_CLOSE_SPEED_UU_PER_SEC, CLAPTRAP_ESCORT_TRAILING_SPEED_UU_PER_SEC, CLAPTRAP_ESCORT_ADVANCE_SPEED_UU_PER_SEC, CLAPTRAP_ESCORT_SLOWDOWN_DIST_UU, CLAPTRAP_WAIT_PLAYER_DIST_UU, CLAPTRAP_RESUME_PLAYER_DIST_UU, CLAPTRAP_SERVO_AUDIO_COOLDOWN_SEC, CLAPTRAP_FRONT_DOOR_OPEN_RANGE_UU, BOSS_INTRO_FLAVORTEXT_PROGRESS, KD_FLANK_MONGLET_FORWARD_OFFSET_UU, KD_FLANK_MONGLET_LATERAL_OFFSET_UU, BOSS_INTRO_TRIGGER_RANGE_UU, ENEMY_AGGRO_RANGE_UU, NPC_LOOK_AT_RANGE_UU, MAX_STEP_DT_SEC, WORLD_DISCOVERY_DISPLAY_SEC, MISSION_FANFARE_DISPLAY_SEC, NPC_TALK_ANIM_SEC, INTERACT_AIM_DOT_MIN, INTERACT_CLOSE_PROXIMITY_UU, LIARS_BERG_BANDIT_WAVE_COUNT, LIARS_BERG_FUSE_BOX_HP, BIG_BERTHA_TURRET_HP, SHIP_PORTAL_TRIGGER_RADIUS_UU, SANCTUARY_PORTAL_TRIGGER_RADIUS_UU, REISS_DISTRESS_TRIGGER_RANGE_UU, FLYNT_DECK_TELEGRAPH_SEC, FLYNT_FLAME_CLOAK_DURATION_SEC, FLYNT_FLAME_COOLDOWN_SEC, FLYNT_NON_FIRE_CRIT_BONUS_MULT};
#[cfg(test)]
use self::constants::{CLAPTRAP_RUN_SHORT_SFX, CLAPTRAP_SERVO_POOL, WAKE_DURATION_SEC};
pub use self::glacial::{CookedAiMoveNode, CookedTriggerShape, Chapter1RendezvousRole, CookedRendezvousGate, CookedChapter1Anchors, reconstruct_move_node_path, discover_cooked_chapter1_anchors_in_packages, discover_cooked_chapter1_anchors, CookedMatineeCameraGroup, CookedMatineeActorGroup, CookedEyeRipMatinee, discover_cooked_chapter1_eye_rip_matinee_in_packages, discover_cooked_chapter1_eye_rip_matinee, subdivide_escort_waypoints, steer_escort_step_with_obstacle_avoidance};
use self::glacial::{read_move_node_props, anchor_prop_rotator_yaw_rad, anchor_prop_object_refs, is_default_subobject_path, read_placed_actor_props, anchor_prop_vec3, anchor_prop_object, collect_object_ref_paths, visit_scene_level_packages, matinee_camera_sentinel_obj_ref, init_chapter1_glacial, door_blocks_claptrap, find_blocking_door_for_step, is_one_shot_ep1_opening_vo, stamp_claptrap_blind_idle};
#[cfg(test)]
use self::glacial::door_matches_mesh_hint;
pub use self::southern_shelf::{
    CookedChapter2Anchors, FLYNT_DECK_GRATE_FIRE_DPS, FLYNT_DECK_GRATE_FLOOR_BAND_Z_UU,
    FLYNT_DECK_GRATE_HALF_EXTENTS_XY_UU, FLYNT_DECK_GRATE_TICK_INTERVAL_SEC,
    FlyntDeckGrateHazardEval, FlyntDeckGrateHazardState, FlyntDeckGratePhase,
    discover_cooked_chapter2_anchors, discover_cooked_chapter2_anchors_in_packages,
    evaluate_flynt_deck_grate_hazard,
};
use self::southern_shelf::init_chapter2_southern_shelf;
pub use self::three_horns::{CookedChapter3Anchors, discover_cooked_chapter3_anchors};
use self::three_horns::init_chapter3_three_horns;
pub use self::sanctuary::{CookedAnchorPose, CookedSanctuaryAnchors, discover_cooked_sanctuary_anchors_in_packages, discover_cooked_sanctuary_anchors_from_scene};
use self::sanctuary::init_sanctuary_hub;
pub use self::helpers::{is_headshot_hit, shortest_yaw_delta_rad, slew_yaw_rad};
use self::helpers::{build_spawn_anchored_portals, story_archetype_to_world_enemy_kind, apply_boss_hp_threshold_transitions, is_finite_vec3, sanitize_pos, sanitize_dt, sanitize_map_label, anchor_yaw, dist_sq_f64, xy_dist_sq, normalize_vec3, yaw_to_forward_vec3, yaw_toward_f32, wrap_anim_time, score_interact_target};
pub(crate) use self::constants::wake_camera_offset;

use std::collections::VecDeque;
use std::path::Path;
use std::sync::OnceLock;

use ow_assets::localization::GameTextCatalog;
use ow_assets::scene::Scene;
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole, StoryHeldPropKind};
use ow_assets::swf_movie::resolve_echo_portrait_url;
use ow_core::{DetMap, DetSet};
use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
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
    /// Optional `.bik` movie stem (e.g. `"VO_Ep2_Pt1_01_echo_Angel"`) for the active VoG ECHO call.
    pub echo_vog_movie: Option<String>,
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
    /// `true` while Claptrap's Front Door ID-scan Matinee (`InterpData_2`, `3.51 s`) is active.
    pub front_door_id_scan_active: bool,
    /// `true` once `InterpData_11`'s `HideRotatingFan` event has fired during Eye-Rip.
    pub hide_rotating_fan: bool,
    /// `true` while `FX_EyeSparks` is active on Claptrap's damaged eye socket (`ToggleEyeOff`+).
    pub eye_sparks_active: bool,
    /// Active `InterpTrackColorScale` RGB tint evaluated during Eye-Rip, if present.
    pub eye_rip_color_scale: Option<[f32; 3]>,
}


// ------------------------------------------------------------------------------------------------
// Internal Chapter & Actor State
// ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MapMode {
    Chapter1Glacial,
    Chapter2SouthernShelf,
    Chapter3ThreeHornsDivide,
    SanctuaryHub,
    Unknown,
}

impl MapMode {
    pub(super) fn from_map_name(map_name: &str) -> Self {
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

    pub(super) fn zone_banner_title(self, map_name: &str) -> Option<String> {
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

    pub(super) fn canonical_chapter(self) -> Option<CampaignChapter> {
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
pub(super) struct ManagedStoryActor {
    pub(super) id: String,
    pub(super) archetype: StoryActorArchetype,
    pub(super) display_name: String,
    pub(super) feet_pos_uu: [f32; 3],
    pub(super) yaw_rad: f32,
    pub(super) anim_role: StoryAnimRole,
    pub(super) anim_time_sec: f32,
    pub(super) hostile: bool,
    pub(super) is_boss: bool,
    pub(super) boss_key: Option<&'static str>,
    pub(super) encounter_tag: Option<&'static str>,
    pub(super) level: u32,
    pub(super) health: f32,
    pub(super) max_health: f32,
    pub(super) shield: f32,
    pub(super) max_shield: f32,
    pub(super) alive: bool,
    pub(super) visible: bool,
    pub(super) talk_timer_sec: f32,
    pub(super) wave_timer_sec: f32,
    /// Ordered world-space waypoints for smooth friendly NPC locomotion (`StoryAnimRole::Move`)
    /// so Claptrap rolls cleanly along discovered `WillowAIMoveNode` corridors instead of
    /// teleporting (**UNVERIFIED** host movement).
    pub(super) move_waypoints_uu: VecDeque<[f32; 3]>,
    /// Previous tick movement state for start/stop rolling Wwise SFX transitions (**UNVERIFIED**).
    pub(super) was_moving: bool,
    /// Remaining seconds before Claptrap emits the next `Run_Start_V2` rolling cue (**UNVERIFIED**).
    pub(super) move_audio_cooldown_sec: f32,
    /// Remaining seconds before Claptrap emits the next `Run_End_V2` stop cue (**UNVERIFIED**).
    pub(super) servo_audio_cooldown_sec: f32,
    /// Waiting/beckon state for Claptrap escort pacing (**UNVERIFIED**).
    pub(super) waiting_for_player: bool,
    /// Remaining seconds before this actor may emit another pain vocal SFX (prevents multi-pellet
    /// shotgun blasts from stacking simultaneous pain voices; **UNVERIFIED** host anti-stacking).
    pub(super) pain_sfx_cooldown_sec: f32,
    /// Optional repeating ambient patrol waypoint loop (e.g. `Sanctuary_Combat` `WillowAIMoveNode`
    /// loop; **UNVERIFIED** host ambient locomotion).
    pub(super) patrol_loop_uu: Vec<[f32; 3]>,
    /// Optional patrol walk speed override in uu/s (defaults to [`SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC`]
    /// for Sanctuary ambient loops; **UNVERIFIED**).
    pub(super) patrol_speed_uu_per_sec: Option<f64>,
    /// Active boss signature combat phase (**UNVERIFIED** host stand-in).
    pub(super) boss_signature_phase: BossSignaturePhase,
    /// `true` once this boss crossed its enraged threshold (Knuckle Dragger `<50%` HP, Captain
    /// Flynt `<60%` HP; **UNVERIFIED**).
    pub(super) boss_enraged: bool,
    /// Remaining seconds in the current timed boss signature phase window (**UNVERIFIED**).
    pub(super) boss_phase_timer_sec: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ActorVitals {
    pub(super) level: u32,
    pub(super) max_health: f32,
    pub(super) max_shield: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DialogDelivery {
    pub(super) is_echo: bool,
    pub(super) priority: u8,
    pub(super) duration_sec: f32,
}

impl ManagedStoryActor {
    pub(super) fn friendly(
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
            servo_audio_cooldown_sec: 0.0,
            waiting_for_player: false,
            pain_sfx_cooldown_sec: 0.0,
            patrol_loop_uu: Vec::new(),
            patrol_speed_uu_per_sec: None,
            boss_signature_phase: BossSignaturePhase::Standard,
            boss_enraged: false,
            boss_phase_timer_sec: 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn hostile(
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
            servo_audio_cooldown_sec: 0.0,
            waiting_for_player: false,
            pain_sfx_cooldown_sec: 0.0,
            patrol_loop_uu: Vec::new(),
            patrol_speed_uu_per_sec: None,
            boss_signature_phase: initial_phase,
            boss_enraged: false,
            boss_phase_timer_sec: 0.0,
        }
    }

    pub(super) fn set_move_target(&mut self, target_uu: [f32; 3]) {
        self.move_waypoints_uu.clear();
        if is_finite_vec3(target_uu) {
            self.move_waypoints_uu.push_back(target_uu);
        }
    }

    pub(super) fn set_move_path(&mut self, waypoints: impl IntoIterator<Item = [f32; 3]>) {
        self.move_waypoints_uu.clear();
        for wp in waypoints {
            if is_finite_vec3(wp) {
                self.move_waypoints_uu.push_back(wp);
            }
        }
    }

    pub(super) fn set_patrol_loop(&mut self, waypoints: Vec<[f32; 3]>, speed_uu_per_sec: f64) {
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

    pub(super) fn hit_center_uu(&self) -> [f32; 3] {
        [
            self.feet_pos_uu[0],
            self.feet_pos_uu[1],
            self.feet_pos_uu[2] + 0.5 * self.archetype.capsule_height_uu(),
        ]
    }

    pub(super) fn hit_radius_uu(&self) -> f32 {
        actor_cylinder_radius_uu(self.archetype)
    }

    pub(super) fn to_pose(&self, marker: Option<StoryNpcMarker>) -> EarlyCampaignActorPose {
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
pub(super) struct ActiveEchoBanner {
    pub(super) state: EchoCallerHudState,
    pub(super) vog_movie_stem: Option<String>,
    /// Remaining wait (seconds) for preceding queued VO lines (e.g., Claptrap's `VO_EP1_FOLLOW_GO`)
    /// to finish before this ECHO banner becomes visible and begins counting down `remaining_sec`
    /// (**UNVERIFIED** headless/fallback synchronization).
    pub(super) delay_sec: f32,
    pub(super) remaining_sec: f32,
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
    /// Matinee track elapsed time within `0.0..=EYE_RIP_CUTSCENE_DURATION_SEC` (`12.0 s`, slomo-scaled).
    pub elapsed_sec: f32,
    /// Unscaled wall-clock elapsed time since Eye-Rip started (stays aligned with Wwise audio during `0.15x` slomo).
    pub wall_elapsed_sec: f32,
    /// Active `InterpTrackSlomo` playback scale (`1.0` normal, `0.15` during eye-rip slow-motion).
    pub slomo_scale: f32,
    /// Total duration (`12.0 s`, matching `InterpData_11.InterpLength`).
    pub duration_sec: f32,
    /// Active Matinee director camera cut (`0`: `0..3.5 s`, `1`: `3.5..5.5 s`, `2`: `5.5..12.0 s`).
    pub active_camera_index: u8,
    /// `true` once `t >= EYE_RIP_TOGGLE_EYE_OFF_SEC` (`8.20 s`), hiding Claptrap's eye glow and
    /// transitioning Claptrap to `BlindIdle` / `BlindMove`.
    pub eye_toggled_off: bool,
    /// `true` when `CookedEyeRipMatinee`'s `InterpTrackAkEvent` is the sole audio authority
    /// (callers must NOT layer synthetic `BullymongIceSmash`/`GrabTear`/`Sparks` cues over it).
    pub cooked_audio_authority: bool,
    /// `true` once `HideRotatingFan` event has triggered on `InterpData_11`.
    pub hide_rotating_fan: bool,
    /// `true` once `ToggleEyeOff` activates `FX_EyeSparks` on Claptrap's eye socket.
    pub eye_sparks_active: bool,
    /// Active `InterpTrackColorScale` RGB multiplier, if authored on `InterpData_11`.
    pub color_scale: Option<[f32; 3]>,
    /// Current Claptrap pitch/roll (degrees) from `InterpData_11` `MoveTrack`.
    pub claptrap_pitch_deg: f32,
    pub claptrap_roll_deg: f32,
    /// Current Knuckle Dragger pitch/roll (degrees) from `InterpData_11` `MoveTrack`.
    pub bullymong_pitch_deg: f32,
    pub bullymong_roll_deg: f32,
    /// `true` once cinematic Claptrap hid (`t >= 10.5 s`) and live `"claptrap"` took over at the committed pose.
    pub live_claptrap_handed_off: bool,
    /// Shared world-space anchor where Claptrap and Knuckle Dragger perform the synced ambush.
    pub anchor_pos_uu: [f32; 3],
    /// Shared world-space facing yaw (radians).
    pub anchor_yaw_rad: f32,
}

impl EyeRipCutsceneState {
    pub fn new(
        elapsed_sec: f32,
        duration_sec: f32,
        active_camera_index: u8,
        eye_toggled_off: bool,
        anchor_pos_uu: [f32; 3],
        anchor_yaw_rad: f32,
        cooked_audio_authority: bool,
    ) -> Self {
        Self {
            elapsed_sec,
            wall_elapsed_sec: elapsed_sec,
            slomo_scale: 1.0,
            duration_sec,
            active_camera_index,
            eye_toggled_off,
            cooked_audio_authority,
            hide_rotating_fan: false,
            eye_sparks_active: eye_toggled_off,
            color_scale: None,
            claptrap_pitch_deg: 0.0,
            claptrap_roll_deg: 0.0,
            bullymong_pitch_deg: 0.0,
            bullymong_roll_deg: 0.0,
            live_claptrap_handed_off: false,
            anchor_pos_uu,
            anchor_yaw_rad,
        }
    }
}

/// Multi-leg Chapter 1 (`Glacial_P`) cooked rendezvous escort progression (`Opening` ->
/// `SnowfieldRidge1` -> `SnowfieldRidge2` -> `Signpost` -> `FrontDoor` -> `ShelterStage` ->
/// `Completed`; live-game runtime parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GlacialEscortStage {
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
pub(super) enum BlindExitStage {
    /// Post-cabinet exit has not started yet.
    Inactive,
    /// Stage 1a: Approach DoggyDoor before opening it.
    ToDoggyDoor,
    /// Stage 1b: Wait for DoggyDoor to clear before walking to CourtyardGate.
    WaitingDoggyDoorOpen,
    /// Stage 1c: Approach CourtyardGate (`Perch_29`) after DoggyDoor cleared.
    ToCourtyardGate,
    /// Waiting for CourtyardGate to unlock and open (`open_fraction >= 0.85`).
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
pub(super) enum BargeGateHackState {
    Inactive,
    ApproachingGate,
    Hacking { elapsed_sec: f32, cue_flags: u8 },
    Opened,
}

/// Authoritative opening-campaign state machine unifying Chapters 1, 2, 3, and the Sanctuary hub
/// hand-off (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone)]
pub struct EarlyCampaignController {
    pub(super) map_name: String,
    pub(super) mode: MapMode,
    pub(super) spawn_origin_uu: [f32; 3],
    pub(super) spawn_yaw_rad: f32,
    pub(super) cooked_ch1_anchors: CookedChapter1Anchors,
    pub(super) cooked_eye_rip_matinee: Option<CookedEyeRipMatinee>,
    pub(super) cooked_ch2_anchors: CookedChapter2Anchors,
    pub(super) cooked_ch3_anchors: CookedChapter3Anchors,
    pub(super) cooked_sanctuary_anchors: CookedSanctuaryAnchors,
    pub(super) text_catalog: GameTextCatalog,
    pub(super) discovered_area_names: Vec<String>,
    pub(super) pistol_cabinet_open_frac: f32,
    pub(super) pistol_cabinet_doors_opened: bool,
    pub(super) save: CampaignSaveState,
    pub(super) kismet: StoryKismetRunner,
    pub(super) interactables: StoryInteractablesState,
    pub(super) portals: LevelTravelPortalSet,
    pub(super) boss_intro: BossIntroCardRuntime,
    /// Some only during Act 1 snow wake-up (`0..OPENING_ACT1_DURATION_SEC`). None is terminal.
    pub(super) wake_elapsed_sec: Option<f32>,
    /// Cooked 2-act opening cinematic phase (`Act1SnowWake` -> `Act2WelcomeEcho` -> `Complete`).
    pub(super) opening_phase: OpeningCinematicPhase,
    /// Bitmask deduplicating timed Act 1 & Act 2 `AnimNotify_AkEvent` and VO cues.
    pub(super) opening_cue_flags: u16,
    /// Optional cooked stage yaw from `WillowAIMoveNode_18` preserved during the opening acts.
    pub(super) claptrap_intro_stage_yaw_rad: Option<f32>,
    /// Elapsed timer (`0..FRONT_DOOR_SCAN_DURATION_SEC`) while Claptrap scans/opens Front Door.
    pub(super) front_door_anim_elapsed_sec: Option<f32>,
    /// Bitmask deduplicating timed Front Door scanner/open cues (`Beam_Start`, `Beam_End`, `Open`).
    pub(super) front_door_cue_flags: u8,
    /// `true` once Claptrap has begun walking inside Claptrap's Place toward the shelter stage.
    pub(super) claptrap_shelter_route_started: bool,
    /// Active multi-leg Chapter 1 rendezvous escort stage.
    pub(super) glacial_escort_stage: GlacialEscortStage,
    /// `true` once Claptrap's waypoint route has been dispatched for [`Self::glacial_escort_stage`].
    pub(super) glacial_escort_leg_routed: bool,
    /// `true` once opening escort VO (`VO_EP1_FOLLOW_GO` + `VO_EP1_ANGEL_ECHO`) has been queued.
    pub(super) glacial_escort_vo_started: bool,
    /// Latched player overlap for `SnowfieldRidge1` (`TriggerVolume_1`, starts `bEnabled=True`).
    pub(super) glacial_player_latched_ridge1: bool,
    /// Latched player overlap for `SnowfieldRidge2` (`TriggerVolume_0`, starts `bEnabled=True`).
    pub(super) glacial_player_latched_ridge2: bool,
    /// Latched player overlap for `ShelterStage` (`WillowTrigger_18`, starts `bEnabled=True`).
    pub(super) glacial_player_entered_shelter_trigger: bool,
    /// `true` once `FrontDoor` rendezvous has stepped Claptrap toward the door-facing action node.
    pub(super) glacial_front_door_action_stepped: bool,
    /// `true` once `ShelterStage` rendezvous has stepped Claptrap toward the stage-edge action node.
    pub(super) glacial_shelter_action_stepped: bool,
    /// `true` while Claptrap has arrived at the active leg's wait node and is waiting (`Wave`)
    /// for the player to enter that gate's cooked trigger volume.
    pub(super) glacial_waiting_at_rendezvous: bool,
    /// `true` once Blind Claptrap has begun walking the shelter exit path during `BLINDSIDED`.
    pub(super) claptrap_exit_route_started: bool,
    /// When `true` (on mid-chapter `Continue` reload at `BLINDSIDED: Follow Claptrap`), Blind
    /// Claptrap waits inside Claptrap's Place until the player is within escort range (`<= 1200 uu`)
    /// before starting `BlindExitStage::ToDoggyDoor` (`UNVERIFIED` host reload pacing).
    pub(super) blind_exit_waiting_for_player: bool,
    /// Door-gated sub-leg state for Blind Claptrap's post-cabinet exit (`BLINDSIDED`).
    pub(super) blind_exit_stage: BlindExitStage,
    /// Elapsed timer while Claptrap stops in front of Frostbite Crevasse `HyperionContainerDoor`.
    pub(super) crevasse_container_hack_elapsed_sec: Option<f32>,
    /// Scripted Hyperion Barge Gate (`windshear_exit_gate`) stop-and-hack sequence state.
    pub(super) barge_gate_hack_state: BargeGateHackState,
    /// `true` after `ToggleEyeOff` (`8.20 s` in `EyeRipAmbush`) until Sir Hammerlock repairs
    /// Claptrap's optics in `SouthernShelf_P` (`FLAG_HAMMERLOCK_MET`).
    pub(super) claptrap_blinded: bool,
    /// `false` on fresh Chapter 1 start until `EyeRipAmbush` completes (`t >= 12.0 s`).
    pub(super) pistol_cabinet_unlocked: bool,
    /// Active `InterpData_11` (`12.0 s`) Knuckle Dragger Eye-Rip ambush inside Claptrap's Place.
    pub(super) eye_rip_cutscene: Option<EyeRipCutsceneState>,
    /// Bitmask deduplicating timed Eye-Rip audio/VO/blind cues.
    pub(super) eye_rip_cue_flags: u8,
    /// Latched `HideRotatingFan` state from `InterpData_11` (persists across Eye-Rip).
    pub(super) rotating_fan_hidden: bool,
    /// Accumulated wait time (s) while Claptrap waits at a Beat 5 rendezvous gate for beckon VO.
    pub(super) claptrap_wait_beckon_timer_sec: f32,
    pub(super) claptrap_wait_beckon_count: u8,
    /// Preferred horizontal obstacle deflection sign (`+1.0` or `-1.0`) for hysteresis steering.
    pub(super) claptrap_obstacle_avoid_sign: f64,
    pub(super) actors: Vec<ManagedStoryActor>,
    pub(super) entry_events_emitted: bool,

    // Timed HUD states
    pub(super) world_discovery: Option<WorldDiscoveryHudState>,
    pub(super) world_discovery_remaining_sec: f32,
    pub(super) mission_fanfare: Option<MissionFanfareHudState>,
    pub(super) mission_fanfare_remaining_sec: f32,
    pub(super) hud_bootup: Option<HudBootupHudState>,
    pub(super) hud_bootup_remaining_sec: f32,
    /// Deferred Chapter 1 `WorldDiscovery("WINDSHEAR WASTE")` `(area_name, is_first_discovery)`
    /// held until `p1.init` `"health"` bootup completes so `"BOOT SEQUENCE INITIATED"` ->
    /// `"READY..."` renders cleanly unobstructed (**UNVERIFIED** choreography polish).
    pub(super) deferred_glacial_discovery: Option<(String, bool)>,
    /// Deferred Chapter 1 `MissionFanfare(Accepted, "MY FIRST GUN")` held until `p1.init` `"health"`
    /// bootup completes (**UNVERIFIED** choreography polish).
    pub(super) deferred_glacial_mission_accepted: bool,
    /// Deferred ECHO dialog requests (e.g. `VO_EP1_ANGEL_ECHO` when `hud_bootup_remaining_sec`
    /// exceeds `prior_dialog_tail_sec`) emitted when `p1.init` bootup finishes so live audio and
    /// the ECHO portrait never desync (**UNVERIFIED**).
    pub(super) deferred_post_bootup_dialogs: Vec<DialogLineRequest>,
    pub(super) active_echo: Option<ActiveEchoBanner>,
    pub(super) pending_echo_queue: VecDeque<ActiveEchoBanner>,
    /// Estimated remaining duration (seconds) of all queued VO lines ahead of any newly queued
    /// dialog so headless/fallback `ActiveEchoBanner` entries wait behind preceding in-person VO
    /// lines before activating (**UNVERIFIED** fallback queue tracker).
    pub(super) dialog_queue_tail_sec: f32,

    // Per-step outbound queues & monotonic IDs
    pub(super) pending_dialogs: Vec<DialogLineRequest>,
    pub(super) pending_world_sfx: Vec<StoryWorldSfxEvent>,
    pub(super) pending_boss_cues: Vec<BossSignatureCue>,
    pub(super) pending_kismet_signals: Vec<StoryKismetSignal>,
    pub(super) pending_level_travel: Option<EarlyCampaignTravelTarget>,
    pub(super) pending_grant_starter_pistol: bool,
    pub(super) claptrap_greeted_player: bool,
    pub(super) claptrap_opened_front_door: bool,
    /// One-shot guard preventing Chapter 1 opening / escort Wwise VO cues from firing twice
    /// across overlapping Act 1 / Act 2 / proximity / escort transitions (`UNVERIFIED`).
    pub(super) emitted_one_shot_vo_events: DetSet<&'static str>,
    pub(super) prev_boss_progress: f32,
    pub(super) active_boss_intro_key: Option<&'static str>,
    pub(super) boss_flavortext_sfx_emitted: bool,
    pub(super) last_player_pos_uu: Option<[f32; 3]>,
    /// When `true` (set by `PlayWorld`), ALL hostile combat actors run inside the ONE unified
    /// [`crate::ai::WorldEncounterDirector`] instead of duplicating ungrounded copies here.
    pub(super) hostiles_delegated_to_world_director: bool,
    /// When `true` (set by `PlayWorld` when a live non-halted VM `KismetRuntime` is executing
    /// `Main_Sequence`), redundant hardcoded stand-in opening dialogs, fade timers, and stand-in
    /// `StoryKismetRunner` steps are suppressed (`Phase 4A`; **UNVERIFIED**).
    pub(super) kismet_live_authority: bool,
    /// Normalized lowercase event names / `"id:<short_id>"` strings actually fired by live Kismet
    /// for bidirectional per-event opening VO deduplication (**UNVERIFIED**).
    pub(super) live_kismet_fired_vo_events: DetSet<String>,
    /// Bidirectional caller-supplied Wwise ShortId <-> event-name correlation maps for opening VO dedup.
    pub(super) vo_short_id_to_event: DetMap<u32, String>,
    pub(super) vo_event_to_short_id: DetMap<String, u32>,
    /// Brief startup grace timer (s) giving live Kismet's `LevelLoaded` tick first claim on `VO_EP1_INTRO_DIG`.
    pub(super) opening_intro_dig_grace_sec: f32,
    /// `true` when `VO_EP1_INTRO_DIG` was held during startup grace waiting for live Kismet.
    pub(super) deferred_intro_dig_pending: bool,
    pub(super) suppressed_opening_vo_count: u64,
    pub(super) next_dialog_line_id: u64,
    pub(super) next_discovery_seq: u64,
    pub(super) next_fanfare_seq: u64,
    pub(super) next_bootup_seq: u64,
}


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InteractCandidate {
    StoryProp(usize),
    Npc(usize),
}

