//! Mega Wave 21C–25C Live World Integration Glue (`PlayWorld` & UI layer).
//!
//! AI-assisted (Antigravity / swarm worker w21c-glue-world).
//!
//! Wires all landed Wave 21–25B world, combat, vehicle, AI/nav, feel/FFYL, Chapter 2–4 beats,
//! doors/interact/Fast Travel, boss loot/vacuum/vendors/Quick-Change, Wave 24 HUD, ECHO tabs,
//! Front-End shell, Wave 25B Inventory/Stats/Angel VoG, and atomic `.owsv.bak` + `OWPF` profile
//! sync systems cleanly into live `--play` using a bounded, ABA-safe, `Weak`-liveness-pruned
//! per-world side table (`UNVERIFIED` host stand-in tunings unless backed by recorded real-game
//! ground truth):
//! - **#1430 Vehicles**: `VehicleSuspensionFeelInput` / `step_with_feel` / `apply_landing_shock`,
//!   `VehicleDriftState` / `VehicleSurfaceGrip`, `VehicleBoostFeelState` / `VehicleBoostFeel`.
//! - **#1428 AI & Nav**: `BullymongProjectileCounterplay` (boulder spawn + mid-air shoot-down),
//!   `SkagPackCoordinator`, `SquadCoverFlankPlanner`, `CompanionUnstuckWatchdog`.
//! - **#1442 Feel & FFYL**: `EyeHeightSpring` (replaces `crouch_eye_blend` smoothly without
//!   double-dropping), `CritConfirmCameraPulse`, `FfylCameraPose`, `FfylDiminishingReturns`
//!   (mirrored cleanly with `HostPlayDownRuntime.recent_downs` — zero double-subtraction),
//!   `SecondWindRecoveryPulse`, `ReviveProgressState`.
//! - **#1445 Ch2–4 Beats**: `EarlyCampaignController` Chapter 2 ship ascent checkpoints + fur
//!   optional quest / Midgemong, Chapter 3 power-core sequence + Savage Lee / Boll minibosses,
//!   Chapter 4 Sanctuary hub onboarding tour (`complete_sanctuary_hub_tour_beat`).
//! - **#1438 Doors / Interact / FT**: `DoorAudioPhaseTracker`, `DoorPassageHoldGuard`
//!   (anti-crush hold-open), `InteractPromptMode` / `select_best_interact_target`,
//!   `StationProximityAnimator`, `NewUCheckpointPulse`.
//! - **#1439 Boss Loot / Vacuum / Vendors & #1402 Quick-Change**: `BossLootFountainPlan`,
//!   `AutoPickupVacuumSweep` (Hold-`[E]`), `LootChimePriority`, `VendorBuybackStack`,
//!   `VendorStatCompareSummary`, `QuickChangeSession` save/customization wiring.
//! - **#1448 / #1436 / #1440 / #1451 HUD, ECHO, Shell, Inv/Stats/VoG**: `DamageArcEntry`,
//!   `FormattedDamagePopup`, `HudVitalsAlertState`, `MilestoneBannerQueue`, `MapViewportState` /
//!   `MapCustomWaypoint` / `MapZonePortalMarker`, `MissionChapterGroup` / `FormattedObjectiveLine`,
//!   `PhaselockSummaryCard`, `ChallengeTierProgress`, `CharSelectTurntable`, `DeleteConfirmState`,
//!   `ChapterScopedHintDeck`, `AudioMixerSliders`, `GameplayAccessibilityOptions`,
//!   `IntroSkipHoldRing` / `IntroSkipHoldOutcome`, `BackpackFilterCategory`,
//!   `total_trash_sell_value`, `confirm_action_for_level`, `PlayerCombatStatsBreakdown`,
//!   `AngelTransmissionPacingGuard`.
//! - **#1426 Atomic Save `.bak` & Profile Sync**: write `.owsv` first via
//!   `write_host_session_file` (`.bak` rotation), load with
//!   `read_host_session_file_with_backup_fallback`, then reconcile/write `OWPF` profile
//!   (`ProfileSyncReport`).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::rc::Rc;

use ow_assets::scene::ExportKey;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;

use super::{MissionTurnInHandle, PlayWorld};
use crate::ai::{
    BoulderMaterial, BoulderShatterEvent, BoulderSpawnSpec, BoulderStepReport,
    BullymongProjectileCounterplay, CoverPoint, CoverSurfaceKind, EnemyProjectileShot,
    FlankAssignment, SkagLungeGrant, SkagPackCoordinator, SkagTier, SquadCoverFlankPlanner,
    SquadRole, WorldEnemyKind,
};
use crate::angel_vog::{
    AngelMediaMode, AngelTransmissionPacingGuard, AngelTransmissionPhase,
    TransmissionTriggerResult,
};
use crate::audio::FootstepSurface;
use crate::audio::cues::PlayAudioCue;
use crate::camera::{
    CritConfirmCameraPulse, CritConfirmSample, EYE_HEIGHT_SPRING_STANDING_UU, EyeHeightSpring,
    FfylCameraPose,
};
use crate::challenges_movie::ChallengeTierProgress;
use crate::char_select_movie::CharSelectTurntable;
use crate::doors::{
    DoorAudioPhase, DoorAudioPhaseTracker, DoorPassageHoldDecision, DoorPassageHoldGuard,
    DoorPassageOccupant, DoorPhase,
};
use crate::down::{
    DownPhase, FfylDiminishingReturns, ReviveProgressState, ReviveTickOutcome,
    SecondWindRecoveryPulse,
};
use crate::fast_travel_station::{
    FastTravelWarpState, NewUCheckpointActivationEvent, NewUCheckpointPulse,
    StationProximityAnimator, StationVisualFrame,
};
use crate::frame::rotator_axes;
use crate::hud_movie::combat_feedback::DirectionalDamageArcState as Wave24DamageArcState;
use crate::hud_movie::{
    DAMAGE_POPUP_DEFAULT_LIFETIME_SEC, DamageArcEntry, DamageNumberElement, DamagePopupStyle,
    FormattedDamagePopup, HudVitalsAlertState, MilestoneBannerEntry, MilestoneBannerKind,
    MilestoneBannerQueue,
};
use crate::interact::{
    InteractArbiterConfig, InteractCandidate, InteractFocusSelection, InteractPromptMode,
    select_best_interact_target,
};
use crate::inventory::{
    BackpackFilterCategory, EquipLevelLockBadge, GearItem, InventoryActionOutcome,
    filter_backpack_indices, total_backpack_value, total_trash_sell_value,
};
use crate::inventory_movie::MayaSkillTreeState;
use crate::load_character_movie::{DeleteConfirmOutcome, DeleteConfirmState, LoadCharacterEntry};
use crate::loading_screen::{ChapterScopedHintDeck, FirstHourHintStage};
use crate::loadout::{BadassStat, LoadoutSlot, PlayLoadout, WeaponFamily};
use crate::loot::{
    AutoPickupVacuumSweep, BossLootFountainPlan, LootChimePriority, LootPickupKind,
    LootRarityTier, StaticPickupFlavor, VacuumSweepResult, plan_boss_loot_fountain_arcs,
};
use crate::map_movie::{
    DEFAULT_WAYPOINT_CLEAR_RADIUS_UU, MapCustomWaypoint, MapViewportState, MapZonePortalMarker,
    first_hour_map_bounds, first_hour_zone_portals,
};
use crate::missions_movie::{
    FormattedObjectiveLine, MissionChapterGroup, MissionObjectiveRecord, MissionRecord,
    MissionStatus, format_objective_entry, group_missions_by_chapter_or_map,
};
use crate::nav::{
    CompanionUnstuckAction, CompanionUnstuckConfig, CompanionUnstuckWatchdog,
};
use crate::pause_movie::{
    AudioMixerChannel, AudioMixerSliders, GameplayAccessibilityOptions,
};
use crate::skill_effects::MayaSkillId;
use crate::skills_movie::{
    PhaselockSummaryCard, apply_maya_ranks_to_tree, build_phaselock_summary_card,
};
use crate::startup_intro::{IntroSkipHoldOutcome, IntroSkipHoldRing};
use crate::stats::{
    Badass14StatBonuses, BadassRankBonuses, BadassStatKind, BaseEquipmentStats,
    CombatModifierSource, PlayerCombatStatsBreakdown,
};
use crate::vehicles::{
    VehicleBoostFeel, VehicleBoostFeelConfig, VehicleBoostFeelState, VehicleChassisTelemetry,
    VehicleControlInput, VehicleDriftState, VehicleDriftTelemetry, VehicleSurfaceGrip,
    VehicleSuspensionFeelInput, VehicleSuspensionState, VehicleSuspensionTelemetry,
};
use crate::vendor_movie::{
    VendorBuybackError, VendorBuybackStack, VendorStatCompareSummary,
};
use crate::vendors::{BuyBackEntry, BuyBackItemKind};

/// Maximum buffered formatted Wave 24 damage popups retained on `Wave21To25WorldState` (`UNVERIFIED`).
const MAX_WAVE24_FORMATTED_POPUPS: usize = 32;
/// Maximum buffered boulder shatter events retained per world (`UNVERIFIED`).
const MAX_BOULDER_SHATTER_HISTORY: usize = 16;
/// Maximum buffered door 3-phase audio events per tick (`UNVERIFIED`).
const MAX_DOOR_AUDIO_EVENTS: usize = 32;
/// Default downward vertical impact speed (uu/s) threshold for vehicle landing shock (`UNVERIFIED`).
const MIN_VEHICLE_LANDING_SHOCK_VZ_UU_S: f64 = 120.0;

/// Applied Quick-Change character customization persisted across OWSV save/load (`UNVERIFIED`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppliedQuickChangeCustomization {
    pub custom_name: Option<String>,
    pub head_id: String,
    pub skin_id: String,
}

/// Cohesive per-[`PlayWorld`] container owning all Wave 21–25B live world/gameplay/HUD/UI
/// state machines (`UNVERIFIED` host stand-ins).
pub(super) struct Wave21To25WorldState {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    map_label_hash: u64,
    prev_sim_time_sec: f32,

    // #1430 Vehicles feel
    vehicle_suspensions: BTreeMap<usize, VehicleSuspensionState>,
    vehicle_drifts: BTreeMap<usize, VehicleDriftState>,
    vehicle_boosts: BTreeMap<usize, VehicleBoostFeelState>,
    vehicle_prev_grounded: BTreeMap<usize, bool>,
    vehicle_prev_vel: BTreeMap<usize, [f64; 3]>,
    vehicle_surface_override: Option<VehicleSurfaceGrip>,
    last_vehicle_suspension: Option<VehicleSuspensionTelemetry>,
    last_vehicle_drift: Option<VehicleDriftTelemetry>,
    last_vehicle_boost_feel: Option<VehicleBoostFeel>,
    last_vehicle_chassis_telemetry: Option<VehicleChassisTelemetry>,

    // #1428 AI & Nav
    boulder_counterplay: BullymongProjectileCounterplay,
    last_boulder_shatters: VecDeque<BoulderShatterEvent>,
    skag_pack: SkagPackCoordinator,
    squad_cover_planner: SquadCoverFlankPlanner,
    companion_watchdog: CompanionUnstuckWatchdog,
    companion_watchdog_cfg: CompanionUnstuckConfig,
    last_companion_unstuck_action: CompanionUnstuckAction,

    // #1442 Feel & FFYL
    eye_height_spring: EyeHeightSpring,
    crit_confirm_pulse: CritConfirmCameraPulse,
    last_crit_confirm_sample: CritConfirmSample,
    ffyl_camera_pose: FfylCameraPose,
    ffyl_diminishing: FfylDiminishingReturns,
    prev_down_phase: DownPhase,
    prev_recent_downs: u32,
    last_down_granted_bleedout_sec: f32,
    second_wind_pulse: SecondWindRecoveryPulse,
    revive_progress: ReviveProgressState,
    last_revive_outcome: ReviveTickOutcome,

    // #1438 Doors / Interact / FT
    door_audio_trackers: BTreeMap<ExportKey, DoorAudioPhaseTracker>,
    door_prev_progress: BTreeMap<ExportKey, f32>,
    door_hold_guards: BTreeMap<ExportKey, DoorPassageHoldGuard>,
    last_door_audio_phases: Vec<(ExportKey, DoorAudioPhase)>,
    last_interact_prompt_mode: Option<InteractPromptMode>,
    last_interact_selection: Option<InteractFocusSelection>,
    ft_proximity_animator: StationProximityAnimator,
    last_ft_visual_frame: StationVisualFrame,
    new_u_checkpoint_pulse: NewUCheckpointPulse,
    last_new_u_activation: Option<NewUCheckpointActivationEvent>,
    prev_new_u_station_idx: Option<usize>,

    // #1439 Boss Loot / Vacuum / Vendors & #1402 Quick-Change
    last_boss_loot_fountain_plan: Option<BossLootFountainPlan>,
    auto_pickup_vacuum: AutoPickupVacuumSweep,
    last_vacuum_sweep_result: Option<VacuumSweepResult>,
    last_loot_chime_priority: Option<LootChimePriority>,
    vendor_buyback_stack: VendorBuybackStack,
    last_vendor_stat_compare: Option<VendorStatCompareSummary>,
    quick_change_customization: AppliedQuickChangeCustomization,

    // #1448 Wave 24 HUD
    w24_damage_arcs: Wave24DamageArcState,
    w24_damage_popups: VecDeque<(FormattedDamagePopup, f32)>,
    w24_vitals_alerts: HudVitalsAlertState,
    w24_banner_queue: MilestoneBannerQueue,

    // #1436 ECHO Tabs
    map_viewport: MapViewportState,
    map_custom_waypoint: MapCustomWaypoint,
    map_zone_portals: Vec<MapZonePortalMarker>,

    // #1440 Shell UX
    char_select_turntable: CharSelectTurntable,
    delete_confirm: DeleteConfirmState,
    chapter_hint_deck: ChapterScopedHintDeck,
    reached_hint_stage: FirstHourHintStage,
    audio_mixer_sliders: AudioMixerSliders,
    accessibility_options: GameplayAccessibilityOptions,
    intro_skip_ring: IntroSkipHoldRing,
    last_intro_skip_outcome: IntroSkipHoldOutcome,

    // #1451 Wave 25B Inv / Stats / VoG
    backpack_filter: BackpackFilterCategory,
    angel_pacing_guard: AngelTransmissionPacingGuard,

    // #1426 Atomic Save & Profile Sync
    last_profile_sync_report: Option<ow_save::ProfileSyncReport>,
    last_save_load_recovery: Option<ow_save::LoadRecovery>,
    last_profile_load_recovery: Option<ow_save::LoadRecovery>,
}

fn fnv1a_wave21(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hint_stage_for_map(map_label: &str) -> FirstHourHintStage {
    let lower = map_label.trim().to_ascii_lowercase();
    if lower.contains("sanctuary") {
        FirstHourHintStage::Sanctuary
    } else if lower.contains("ice") || lower.contains("threehorns") || lower.contains("three_horns") {
        FirstHourHintStage::ThreeHorns
    } else if lower.contains("southernshelf") || lower.contains("southern_shelf") {
        FirstHourHintStage::SouthernShelf
    } else {
        FirstHourHintStage::GlacialIntro
    }
}

fn hint_stage_rank(stage: FirstHourHintStage) -> u8 {
    match stage {
        FirstHourHintStage::GlacialIntro => 0,
        FirstHourHintStage::SouthernShelf => 1,
        FirstHourHintStage::ThreeHorns => 2,
        FirstHourHintStage::Sanctuary => 3,
    }
}

fn vehicle_surface_grip_from_world(
    map_label: &str,
    footstep_surface: FootstepSurface,
) -> VehicleSurfaceGrip {
    match footstep_surface {
        FootstepSurface::Snow => {
            let lower = map_label.trim().to_ascii_lowercase();
            if lower.contains("ice") {
                VehicleSurfaceGrip::Ice
            } else {
                VehicleSurfaceGrip::Snow
            }
        }
        FootstepSurface::Water => VehicleSurfaceGrip::Ice,
        _ => {
            let lower = map_label.trim().to_ascii_lowercase();
            if lower.contains("ice") || lower.contains("glacial") || lower.contains("southernshelf") {
                VehicleSurfaceGrip::Snow
            } else {
                VehicleSurfaceGrip::DryRoad
            }
        }
    }
}

fn damage_number_element_to_popup_style(
    elem: DamageNumberElement,
    is_crit: bool,
) -> DamagePopupStyle {
    if is_crit {
        return DamagePopupStyle::Critical;
    }
    match elem {
        DamageNumberElement::Normal => DamagePopupStyle::Normal,
        DamageNumberElement::Incendiary => DamagePopupStyle::Fire,
        DamageNumberElement::Shock => DamagePopupStyle::Shock,
        DamageNumberElement::Corrosive => DamagePopupStyle::Corrosive,
        DamageNumberElement::Slag => DamagePopupStyle::Slag,
        DamageNumberElement::Explosive => DamagePopupStyle::Explosive,
    }
}

impl Wave21To25WorldState {
    fn new(handle: &MissionTurnInHandle, map_label: &str, sim_time_sec: f32) -> Self {
        let map_hash = fnv1a_wave21(map_label);
        let stage = hint_stage_for_map(map_label);
        let ft_anim = StationProximityAnimator::default();
        let initial_ft_frame = ft_anim.sample();
        Self {
            owner: Rc::downgrade(handle),
            map_label_hash: map_hash,
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            vehicle_suspensions: BTreeMap::new(),
            vehicle_drifts: BTreeMap::new(),
            vehicle_boosts: BTreeMap::new(),
            vehicle_prev_grounded: BTreeMap::new(),
            vehicle_prev_vel: BTreeMap::new(),
            vehicle_surface_override: None,
            last_vehicle_suspension: None,
            last_vehicle_drift: None,
            last_vehicle_boost_feel: None,
            last_vehicle_chassis_telemetry: None,
            boulder_counterplay: BullymongProjectileCounterplay::new(),
            last_boulder_shatters: VecDeque::new(),
            skag_pack: SkagPackCoordinator::new(),
            squad_cover_planner: SquadCoverFlankPlanner::new(),
            companion_watchdog: CompanionUnstuckWatchdog::new(),
            companion_watchdog_cfg: CompanionUnstuckConfig::default(),
            last_companion_unstuck_action: CompanionUnstuckAction::Clear,
            eye_height_spring: EyeHeightSpring::standing_and_crouch(),
            crit_confirm_pulse: CritConfirmCameraPulse::new(),
            last_crit_confirm_sample: CritConfirmSample::default(),
            ffyl_camera_pose: FfylCameraPose::new(),
            ffyl_diminishing: FfylDiminishingReturns::new(),
            prev_down_phase: DownPhase::Alive,
            prev_recent_downs: 0,
            last_down_granted_bleedout_sec: 0.0,
            second_wind_pulse: SecondWindRecoveryPulse::new(),
            revive_progress: ReviveProgressState::new(),
            last_revive_outcome: ReviveTickOutcome::Idle,
            door_audio_trackers: BTreeMap::new(),
            door_prev_progress: BTreeMap::new(),
            door_hold_guards: BTreeMap::new(),
            last_door_audio_phases: Vec::new(),
            last_interact_prompt_mode: None,
            last_interact_selection: None,
            ft_proximity_animator: ft_anim,
            last_ft_visual_frame: initial_ft_frame,
            new_u_checkpoint_pulse: NewUCheckpointPulse::new(),
            last_new_u_activation: None,
            prev_new_u_station_idx: None,
            last_boss_loot_fountain_plan: None,
            auto_pickup_vacuum: AutoPickupVacuumSweep::default(),
            last_vacuum_sweep_result: None,
            last_loot_chime_priority: None,
            vendor_buyback_stack: VendorBuybackStack::new(),
            last_vendor_stat_compare: None,
            quick_change_customization: AppliedQuickChangeCustomization::default(),
            w24_damage_arcs: Wave24DamageArcState::new(),
            w24_damage_popups: VecDeque::new(),
            w24_vitals_alerts: HudVitalsAlertState::new(),
            w24_banner_queue: MilestoneBannerQueue::new(),
            map_viewport: MapViewportState::for_first_hour_map(map_label),
            map_custom_waypoint: MapCustomWaypoint::default(),
            map_zone_portals: first_hour_zone_portals(map_label),
            char_select_turntable: CharSelectTurntable::new(),
            delete_confirm: DeleteConfirmState::new(),
            chapter_hint_deck: ChapterScopedHintDeck::for_map_and_progress(
                map_label,
                stage,
                map_hash ^ 0x2125,
            ),
            reached_hint_stage: stage,
            audio_mixer_sliders: AudioMixerSliders::default(),
            accessibility_options: GameplayAccessibilityOptions::default(),
            intro_skip_ring: IntroSkipHoldRing::new(),
            last_intro_skip_outcome: IntroSkipHoldOutcome::Idle,
            backpack_filter: BackpackFilterCategory::All,
            angel_pacing_guard: AngelTransmissionPacingGuard::with_defaults(),
            last_profile_sync_report: None,
            last_save_load_recovery: None,
            last_profile_load_recovery: None,
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset_transient_for_map_or_rewind(&mut self, map_label: &str, sim_time_sec: f32) {
        let map_hash = fnv1a_wave21(map_label);
        let map_changed = self.map_label_hash != map_hash;
        self.map_label_hash = map_hash;
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.vehicle_suspensions.clear();
        self.vehicle_drifts.clear();
        self.vehicle_boosts.clear();
        self.vehicle_prev_grounded.clear();
        self.vehicle_prev_vel.clear();
        self.last_vehicle_suspension = None;
        self.last_vehicle_drift = None;
        self.last_vehicle_boost_feel = None;
        self.last_vehicle_chassis_telemetry = None;
        self.boulder_counterplay.clear();
        self.last_boulder_shatters.clear();
        self.skag_pack = SkagPackCoordinator::new();
        self.squad_cover_planner.clear_assignments();
        self.companion_watchdog.reset();
        self.last_companion_unstuck_action = CompanionUnstuckAction::Clear;
        self.eye_height_spring.snap_to_uu(EYE_HEIGHT_SPRING_STANDING_UU);
        self.crit_confirm_pulse.reset();
        self.last_crit_confirm_sample = CritConfirmSample::default();
        self.ffyl_camera_pose.reset();
        self.revive_progress.reset();
        self.last_revive_outcome = ReviveTickOutcome::Idle;
        self.door_audio_trackers.clear();
        self.door_prev_progress.clear();
        self.door_hold_guards.clear();
        self.last_door_audio_phases.clear();
        self.last_interact_prompt_mode = None;
        self.last_interact_selection = None;
        let _ = self.auto_pickup_vacuum.update_hold(false, 0.0);
        self.w24_damage_arcs.clear();
        self.w24_damage_popups.clear();
        if map_changed {
            let _ = self.vendor_buyback_stack.on_map_travel();
            self.map_viewport = MapViewportState::for_first_hour_map(map_label);
            let _ = self.map_custom_waypoint.clear();
            self.map_zone_portals = first_hour_zone_portals(map_label);
            let next_stage = hint_stage_for_map(map_label);
            if hint_stage_rank(next_stage) > hint_stage_rank(self.reached_hint_stage) {
                self.reached_hint_stage = next_stage;
            }
            self.chapter_hint_deck = ChapterScopedHintDeck::for_map_and_progress(
                map_label,
                self.reached_hint_stage,
                map_hash ^ 0x2125,
            );
        }
    }
}

thread_local! {
    static WAVE21_25_WORLD_STATE_MAP: RefCell<BTreeMap<usize, Wave21To25WorldState>> =
        const { RefCell::new(BTreeMap::new()) };
}

impl PlayWorld {
    #[inline]
    fn wave21_state_key(&self) -> usize {
        self as *const PlayWorld as usize
    }

    pub(super) fn with_wave21_state_mut<R>(
        &mut self,
        f: impl FnOnce(&mut Wave21To25WorldState) -> R,
    ) -> R {
        let key = self.wave21_state_key();
        let map_label = self.map_label.clone();
        let map_hash = fnv1a_wave21(&map_label);
        let sim_time = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let handle = self.mission_turn_in.clone();
        WAVE21_25_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let entry = guard
                .entry(key)
                .or_insert_with(|| Wave21To25WorldState::new(&handle, &map_label, sim_time));
            if !entry.is_live_for(&handle) {
                *entry = Wave21To25WorldState::new(&handle, &map_label, sim_time);
            } else if entry.map_label_hash != map_hash || sim_time + 1e-4 < entry.prev_sim_time_sec
            {
                entry.reset_transient_for_map_or_rewind(&map_label, sim_time);
            }
            entry.prev_sim_time_sec = sim_time;
            f(entry)
        })
    }

    pub(super) fn with_wave21_state_ref<R>(
        &self,
        f: impl FnOnce(Option<&Wave21To25WorldState>) -> R,
    ) -> R {
        let key = self.wave21_state_key();
        WAVE21_25_WORLD_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.mission_turn_in));
            f(live)
        })
    }

    /// Number of live per-world Wave 21C–25C side-table entries after pruning dead `Weak` owners
    /// (`UNVERIFIED` diagnostic helper).
    pub fn live_wave21_25_world_state_entries() -> usize {
        WAVE21_25_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    // =========================================================================================
    // 1. #1430 Vehicles Feel: Suspension / Landing Shock / Drift / Surface Grip / Boost Feel
    // =========================================================================================

    /// Steps Wave 21B Outrunner & Bandit Technical suspension weight-transfer, landing shock,
    /// handbrake drift / surface grip, and turbo-boost feel live for all deployed vehicles
    /// (`#1430`; `UNVERIFIED` host stand-in).
    pub(super) fn step_wave21_vehicle_feel(
        &mut self,
        active_input: VehicleControlInput,
        ground_normal: Option<[f64; 3]>,
        dt_sec: f32,
    ) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 || self.vehicles.vehicles.is_empty() {
            return;
        }
        let active_idx = self.vehicles.active_vehicle_idx;
        let auto_surface =
            vehicle_surface_grip_from_world(&self.map_label, self.last_footstep_surface);

        // Snapshot per-vehicle state to avoid aliasing `&mut self`.
        let snapshots: Vec<_> = self
            .vehicles
            .vehicles
            .iter()
            .enumerate()
            .map(|(idx, v)| {
                let is_active = active_idx == Some(idx) && v.driver_seated && !v.destroyed;
                let inp = if is_active {
                    active_input
                } else {
                    VehicleControlInput::default()
                };
                let wheel_offsets = [
                    v.wheel_ground_z[0].map_or(0.0, |gz| gz - v.position[2]),
                    v.wheel_ground_z[1].map_or(0.0, |gz| gz - v.position[2]),
                    v.wheel_ground_z[2].map_or(0.0, |gz| gz - v.position[2]),
                    v.wheel_ground_z[3].map_or(0.0, |gz| gz - v.position[2]),
                ];
                (
                    idx,
                    is_active,
                    v.chassis,
                    v.position,
                    v.velocity,
                    v.yaw_rad,
                    v.speed_uu,
                    v.grounded,
                    v.boost_active,
                    wheel_offsets,
                    inp,
                    v.clone(),
                )
            })
            .collect();

        let dt_f64 = f64::from(dt_sec.clamp(1e-4, 0.25));
        self.with_wave21_state_mut(|st| {
            let eff_surface = st.vehicle_surface_override.unwrap_or(auto_surface);
            for (
                idx,
                is_active,
                chassis,
                _pos,
                vel,
                yaw_rad,
                speed_uu,
                grounded,
                boost_active,
                wheel_offsets,
                inp,
                veh_snap,
            ) in snapshots
            {
                let prev_grounded = st.vehicle_prev_grounded.insert(idx, grounded).unwrap_or(grounded);
                let prev_vel = st.vehicle_prev_vel.insert(idx, vel).unwrap_or(vel);

                let cy = cos_f64(yaw_rad);
                let sy = sin_f64(yaw_rad);
                let fwd_v = vel[0] * cy + vel[1] * sy;
                let lat_v = -vel[0] * sy + vel[1] * cy;
                let prev_fwd = prev_vel[0] * cy + prev_vel[1] * sy;
                let prev_lat = -prev_vel[0] * sy + prev_vel[1] * cy;
                let long_accel = (fwd_v - prev_fwd) / dt_f64;
                let lat_accel = (lat_v - prev_lat) / dt_f64;

                let landing_impact_speed = if !prev_grounded && grounded && prev_vel[2].is_finite() {
                    let down_speed = (-prev_vel[2]).max(0.0);
                    if down_speed >= MIN_VEHICLE_LANDING_SHOCK_VZ_UU_S {
                        down_speed
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };

                let susp = st
                    .vehicle_suspensions
                    .entry(idx)
                    .or_insert_with(|| VehicleSuspensionState::for_chassis(chassis));
                let susp_tel = susp.step_with_feel(
                    VehicleSuspensionFeelInput {
                        longitudinal_accel_uu_s2: long_accel,
                        lateral_accel_uu_s2: lat_accel,
                        ground_normal,
                        yaw_rad,
                        landing_impact_speed_uu_s: landing_impact_speed,
                        wheel_ground_offsets_uu: wheel_offsets,
                    },
                    chassis,
                    dt_sec,
                );

                let drift = st
                    .vehicle_drifts
                    .entry(idx)
                    .or_insert_with(|| VehicleDriftState::with_surface(eff_surface));
                drift.set_surface(eff_surface);
                let drift_tel = drift.step(fwd_v, lat_v, inp.steer, inp.handbrake, chassis, dt_sec);

                let boost_cfg = VehicleBoostFeelConfig::for_chassis(chassis);
                let boost_st = st
                    .vehicle_boosts
                    .entry(idx)
                    .or_insert_with(|| VehicleBoostFeelState::from_vehicle(&veh_snap));
                let wants_boost = inp.boost || boost_active;
                let boost_tel = boost_st.step(
                    wants_boost,
                    speed_uu,
                    chassis.boost_speed_uu(),
                    dt_sec,
                    &boost_cfg,
                );

                if is_active || st.last_vehicle_chassis_telemetry.is_none() {
                    st.last_vehicle_suspension = Some(susp_tel);
                    st.last_vehicle_drift = Some(drift_tel);
                    st.last_vehicle_boost_feel = Some(boost_tel);
                    st.last_vehicle_chassis_telemetry =
                        Some(veh_snap.build_chassis_telemetry(susp_tel, drift_tel, boost_tel));
                }
            }
        });
    }

    /// Overrides the active vehicle drive surface (`DryRoad` / `Snow` / `Ice`; `None` restores
    /// automatic biome/surface detection; `#1430`, `UNVERIFIED`).
    pub fn set_vehicle_surface_grip_override(&mut self, surface: Option<VehicleSurfaceGrip>) {
        self.with_wave21_state_mut(|st| {
            st.vehicle_surface_override = surface;
            if let Some(s) = surface {
                for drift in st.vehicle_drifts.values_mut() {
                    drift.set_surface(s);
                }
            }
        });
    }

    /// Injects a jump-landing shock compression into the active vehicle's suspension spring-damper,
    /// returning normalized shock intensity in `0.0..=1.0` (`#1430`; `UNVERIFIED`).
    pub fn apply_active_vehicle_landing_shock(&mut self, impact_speed_uu_s: f64) -> f32 {
        let Some((idx, chassis)) = self
            .vehicles
            .active_vehicle_idx
            .and_then(|i| self.vehicles.vehicles.get(i).map(|v| (i, v.chassis)))
        else {
            return 0.0;
        };
        self.with_wave21_state_mut(|st| {
            let susp = st
                .vehicle_suspensions
                .entry(idx)
                .or_insert_with(|| VehicleSuspensionState::for_chassis(chassis));
            susp.apply_landing_shock(impact_speed_uu_s)
        })
    }

    /// Returns the most recent Wave 21B vehicle suspension feel telemetry (`#1430`; `UNVERIFIED`).
    pub fn active_vehicle_suspension_telemetry(&self) -> Option<VehicleSuspensionTelemetry> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_vehicle_suspension))
    }

    /// Returns the most recent Wave 21B vehicle drift & traction telemetry (`#1430`; `UNVERIFIED`).
    pub fn active_vehicle_drift_telemetry(&self) -> Option<VehicleDriftTelemetry> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_vehicle_drift))
    }

    /// Returns the most recent Wave 21B vehicle turbo-boost feel descriptor (`#1430`; `UNVERIFIED`).
    pub fn active_vehicle_boost_feel(&self) -> Option<VehicleBoostFeel> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_vehicle_boost_feel))
    }

    /// Returns the unified Wave 21B vehicle chassis feel telemetry (`#1430`; `UNVERIFIED`).
    pub fn active_vehicle_chassis_telemetry(&self) -> Option<VehicleChassisTelemetry> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_vehicle_chassis_telemetry))
    }

    // =========================================================================================
    // 2. #1428 AI & Nav: Boulder Counterplay, Skag Pack, Squad Cover/Flank, Companion Watchdog
    // =========================================================================================

    /// Registers a ballistic Bullymong boulder into live [`BullymongProjectileCounterplay`] from
    /// an [`EnemyProjectileShot`] (`#1428`; `UNVERIFIED`).
    pub(super) fn register_wave21_boulder_from_shot(
        &mut self,
        shot: &EnemyProjectileShot,
    ) -> Option<u64> {
        if !shot.is_ballistic {
            return None;
        }
        let material = if self.map_label.to_ascii_lowercase().contains("glacial")
            || self.map_label.to_ascii_lowercase().contains("ice")
            || self.map_label.to_ascii_lowercase().contains("southernshelf")
        {
            BoulderMaterial::Ice
        } else {
            BoulderMaterial::Rubble
        };
        self.with_wave21_state_mut(|st| st.boulder_counterplay.spawn_from_projectile_shot(shot, material))
    }

    /// Directly spawns a tracked Bullymong boulder for live counterplay testing or scripted
    /// encounters (`#1428`; `UNVERIFIED`).
    pub fn spawn_counterplay_boulder(&mut self, spec: BoulderSpawnSpec) -> Option<u64> {
        self.with_wave21_state_mut(|st| st.boulder_counterplay.spawn_boulder(spec))
    }

    /// Performs a ray-sphere mid-air shoot-down test against all active thrown Bullymong boulders
    /// along the player's shot ray (`eye`, `view`). Shattering a boulder cancels its future impact
    /// damage, awards bonus XP, and emits a confirmation audio cue + status toast (`#1428`; `UNVERIFIED`).
    pub(super) fn try_shoot_wave21_boulder_along_view(
        &mut self,
        eye: [f64; 3],
        view: Rotator,
        max_range_uu: f64,
        damage: f32,
    ) -> Option<BoulderShatterEvent> {
        let [fwd, _, _] = rotator_axes(view);
        self.try_shoot_wave21_boulder_ray(eye, fwd, max_range_uu, damage)
    }

    /// Performs a ray-sphere mid-air shoot-down test along explicit `(ray_origin, ray_dir)` (`#1428`).
    pub fn try_shoot_wave21_boulder_ray(
        &mut self,
        ray_origin: [f64; 3],
        ray_dir: [f64; 3],
        max_range_uu: f64,
        damage: f32,
    ) -> Option<BoulderShatterEvent> {
        let shattered = self.with_wave21_state_mut(|st| {
            let ev = st
                .boulder_counterplay
                .try_shoot_boulder(ray_origin, ray_dir, max_range_uu, damage)?;
            if st.last_boulder_shatters.len() >= MAX_BOULDER_SHATTER_HISTORY {
                st.last_boulder_shatters.pop_front();
            }
            st.last_boulder_shatters.push_back(ev.clone());
            Some(ev)
        })?;

        if shattered.bonus_xp > 0 {
            self.award_player_xp(shattered.bonus_xp);
        }
        self.trigger_hitmarker(true, true, Some([0.65, 0.90, 1.0]));
        self.set_status_toast(format!("BOULDER SHATTERED! +{} XP", shattered.bonus_xp));
        Some(shattered)
    }

    /// Number of currently active in-flight tracked Bullymong boulders (`#1428`).
    pub fn active_counterplay_boulder_count(&self) -> usize {
        self.with_wave21_state_ref(|st| st.map_or(0, |s| s.boulder_counterplay.active_count()))
    }

    /// Total mid-air boulders shattered by player counterplay this session (`#1428`).
    pub fn total_counterplay_boulders_shattered(&self) -> u64 {
        self.with_wave21_state_ref(|st| st.map_or(0, |s| s.boulder_counterplay.total_shattered()))
    }

    /// Registers a Skag into the live [`SkagPackCoordinator`] and returns its assigned surround
    /// slot index (`#1428`; `UNVERIFIED`).
    pub fn register_skag_pack_member(
        &mut self,
        skag_id: u64,
        tier: SkagTier,
        emerge_duration_sec: f64,
    ) -> Option<usize> {
        self.with_wave21_state_mut(|st| st.skag_pack.register_skag(skag_id, tier, emerge_duration_sec))
    }

    /// Requests a staggered leap-pounce grant for a registered Skag (`#1428`; `UNVERIFIED`).
    pub fn request_skag_pack_lunge(&mut self, skag_id: u64) -> Option<SkagLungeGrant> {
        self.with_wave21_state_mut(|st| st.skag_pack.request_lunge(skag_id))
    }

    /// Returns the live Skag mouth-open critical multiplier (`1.0` when closed, up to `2.5` when
    /// wide open during roar/lunge; `#1428`, `UNVERIFIED`).
    pub fn skag_mouth_crit_multiplier(&self, skag_id: u64) -> f32 {
        self.with_wave21_state_ref(|st| {
            st.map_or(1.0, |s| s.skag_pack.mouth_crit_multiplier(skag_id))
        })
    }

    /// Returns `true` when `skag_id` is currently emerging from its den hole and shielded (`#1428`).
    pub fn is_skag_den_invulnerable(&self, skag_id: u64) -> bool {
        self.with_wave21_state_ref(|st| st.is_some_and(|s| s.skag_pack.is_invulnerable(skag_id)))
    }

    /// Registers a vertical-aware cover point on the live [`SquadCoverFlankPlanner`] (`#1428`).
    pub fn register_squad_cover_point(
        &mut self,
        id: u32,
        position: [f64; 3],
        surface: CoverSurfaceKind,
        blocks_target_los: bool,
        cover_height_uu: f64,
    ) -> bool {
        self.with_wave21_state_mut(|st| {
            st.squad_cover_planner.add_cover_point(CoverPoint {
                id,
                position,
                surface,
                blocks_target_los,
                cover_height_uu,
            })
        })
    }

    /// Assigns the best unoccupied elevation-aware cover/flank slot for `agent_id` engaging the
    /// player (`#1428`; `UNVERIFIED`).
    pub fn assign_squad_cover_for_enemy(
        &mut self,
        agent_id: u64,
        agent_pos: [f64; 3],
        role: SquadRole,
    ) -> Option<FlankAssignment> {
        let player_pos = self.mover.location;
        let [fwd, _, _] = rotator_axes(self.mover.view);
        self.with_wave21_state_mut(|st| {
            st.squad_cover_planner.assign_best_cover(
                agent_id,
                agent_pos,
                player_pos,
                [fwd[0], fwd[1]],
                role,
            )
        })
    }

    /// Number of active flank assignments currently held by [`SquadCoverFlankPlanner`] (`#1428`).
    pub fn active_squad_flank_count(&self) -> usize {
        self.with_wave21_state_ref(|st| {
            st.map_or(0, |s| s.squad_cover_planner.active_flank_count())
        })
    }

    /// Advances [`CompanionUnstuckWatchdog`] (Claptrap anti-stuck recovery) with explicit
    /// position, desired heading, movement attempt flag, ahead waypoints, and dt (`#1428`; `UNVERIFIED`).
    pub fn step_companion_unstuck_watchdog(
        &mut self,
        current_pos: [f64; 3],
        desired_dir_xy: [f64; 2],
        is_attempting_move: bool,
        ahead_waypoints: &[[f64; 3]],
        dt_sec: f64,
    ) -> CompanionUnstuckAction {
        let action = self.with_wave21_state_mut(|st| {
            let cfg = st.companion_watchdog_cfg;
            let act = st.companion_watchdog.update_with_validator(
                current_pos,
                desired_dir_xy,
                is_attempting_move,
                ahead_waypoints,
                &cfg,
                dt_sec,
                |cand| {
                    if cand.iter().all(|c| c.is_finite()) {
                        Some(cand)
                    } else {
                        None
                    }
                },
            );
            st.last_companion_unstuck_action = act;
            act
        });
        action
    }

    /// Returns the most recent [`CompanionUnstuckAction`] emitted for Claptrap (`#1428`).
    pub fn last_companion_unstuck_action(&self) -> CompanionUnstuckAction {
        self.with_wave21_state_ref(|st| {
            st.map_or(CompanionUnstuckAction::Clear, |s| {
                s.last_companion_unstuck_action
            })
        })
    }

    // =========================================================================================
    // 3. #1442 Feel & FFYL: EyeHeightSpring, CritConfirmCameraPulse, FfylCameraPose,
    //    FfylDiminishingReturns (ANTI-DOUBLE-DECAY!), SecondWindRecoveryPulse, ReviveProgressState
    // =========================================================================================

    /// Steps the critically-damped [`EyeHeightSpring`] for crouch/stand transitions (`#1442`;
    /// **TRAP #2**: replaces `crouch_eye_blend` smoothly in camera eye height instead of
    /// double-dropping; `UNVERIFIED`).
    pub(super) fn step_wave23_eye_height_spring(&mut self, crouched: bool, dt_sec: f32) -> f32 {
        self.with_wave21_state_mut(|st| {
            st.eye_height_spring.set_crouched(crouched);
            st.eye_height_spring.tick(dt_sec)
        })
    }

    /// Resets the [`EyeHeightSpring`] back to standing (`70.0 uu`) cleanly (e.g. entering FFYL /
    /// respawn; `#1442`).
    pub(super) fn reset_wave23_eye_height_spring(&mut self) {
        self.with_wave21_state_mut(|st| {
            st.eye_height_spring.snap_to_uu(EYE_HEIGHT_SPRING_STANDING_UU);
        });
    }

    /// Returns the live [`EyeHeightSpring`] snapshot (`#1442`; `UNVERIFIED`).
    pub fn eye_height_spring(&self) -> EyeHeightSpring {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(EyeHeightSpring::standing_and_crouch, |s| s.eye_height_spring)
        })
    }

    /// Computes the single crouch eye-height delta `(eye_height_spring.current_uu() - standing_uu)`
    /// combined with `MoveCameraFeelState::landing_dip_uu`, replacing `crouch_eye_blend` so
    /// crouching NEVER double-drops (`TRAP #2`; `#1442`, `UNVERIFIED`).
    pub(super) fn single_spring_move_eye_offset_uu(&self) -> f64 {
        let spring_delta = f64::from(
            self.eye_height_spring().current_uu() - EYE_HEIGHT_SPRING_STANDING_UU,
        );
        let landing_dip = self.move_camera_feel().landing_dip_uu;
        let safe_spring = if spring_delta.is_finite() {
            spring_delta.clamp(-40.0, 40.0)
        } else {
            0.0
        };
        let safe_dip = if landing_dip.is_finite() {
            landing_dip.clamp(-18.0, 0.0)
        } else {
            0.0
        };
        (safe_spring + safe_dip).clamp(-50.0, 40.0)
    }

    /// Triggers [`CritConfirmCameraPulse`] on critical/headshot hits (`#1442`; `UNVERIFIED`).
    pub(super) fn trigger_wave23_crit_confirm_pulse(&mut self, scale: f32) {
        self.with_wave21_state_mut(|st| {
            let shake_scale = st.accessibility_options.camera_shake_scale;
            let eff = if scale.is_finite() && scale > 0.0 {
                scale * shake_scale
            } else {
                0.0
            };
            if eff > 0.0 {
                st.crit_confirm_pulse.trigger(eff);
                st.last_crit_confirm_sample = st.crit_confirm_pulse.sample();
            }
        });
    }

    /// Returns the most recent [`CritConfirmSample`] (`#1442`; `UNVERIFIED`).
    pub fn active_crit_confirm_sample(&self) -> CritConfirmSample {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(CritConfirmSample::default, |s| s.last_crit_confirm_sample)
        })
    }

    /// Returns the live [`FfylCameraPose`] (`#1442`; `UNVERIFIED`).
    pub fn active_ffyl_camera_pose(&self) -> FfylCameraPose {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(FfylCameraPose::new, |s| s.ffyl_camera_pose)
        })
    }

    /// Returns the mirrored [`FfylDiminishingReturns`] tracker (**TRAP #1**: strictly mirrors
    /// `HostPlayDownRuntime.recent_downs` without ever double-subtracting bleedout time; `#1442`).
    pub fn ffyl_diminishing_returns(&self) -> FfylDiminishingReturns {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(FfylDiminishingReturns::new, |s| s.ffyl_diminishing)
        })
    }

    /// Bleedout duration recorded by `FfylDiminishingReturns` on the most recent down (`#1442`).
    pub fn last_down_granted_bleedout_sec(&self) -> f32 {
        self.with_wave21_state_ref(|st| st.map_or(0.0, |s| s.last_down_granted_bleedout_sec))
    }

    /// Triggers [`SecondWindRecoveryPulse`] when Second Wind recovers the player (`#1442`).
    pub(super) fn trigger_wave23_second_wind_pulse(&mut self) {
        self.with_wave21_state_mut(|st| {
            st.second_wind_pulse.trigger();
            st.revive_progress.reset();
            st.last_revive_outcome = ReviveTickOutcome::Idle;
        });
    }

    /// Returns the live [`SecondWindRecoveryPulse`] descriptor (`#1442`; `UNVERIFIED`).
    pub fn active_second_wind_recovery_pulse(&self) -> SecondWindRecoveryPulse {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(SecondWindRecoveryPulse::new, |s| s.second_wind_pulse)
        })
    }

    /// Advances ally/co-op [`ReviveProgressState`] while downed. When progress reaches `1.0`
    /// (`ReviveTickOutcome::Completed`), revives the player cleanly through Second Wind recovery
    /// (`#1442`; `UNVERIFIED`).
    pub fn step_ally_revive_progress(
        &mut self,
        ally_holding_revive: bool,
        ally_distance_uu: f32,
        dt_sec: f32,
    ) -> ReviveTickOutcome {
        let is_downed = self.host_down.phase() == DownPhase::Downed;
        let outcome = self.with_wave21_state_mut(|st| {
            let out = st
                .revive_progress
                .tick(ally_holding_revive, ally_distance_uu, is_downed, dt_sec);
            st.last_revive_outcome = out;
            out
        });
        if matches!(outcome, ReviveTickOutcome::Completed) && is_downed {
            self.maybe_trigger_host_second_wind();
            self.set_status_toast("REVIVED!");
        }
        outcome
    }

    /// Returns the current [`ReviveProgressState`] (`#1442`).
    pub fn ally_revive_progress_state(&self) -> ReviveProgressState {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(ReviveProgressState::new, |s| s.revive_progress)
        })
    }

    // =========================================================================================
    // 4. #1445 Ch2–4 Beats: Southern Shelf, Three Horns, Sanctuary Hub Tour
    // =========================================================================================

    /// Advances Chapter 2 (`SouthernShelf_P`) ship-ascent checkpoint (`GateBreach`, `LowerDeck`,
    /// `UpperDeck`, `FlyntArena`, `ClaptrapBoatExit`) idempotently and updates the active New-U
    /// respawn anchor (`#1445`; `UNVERIFIED`).
    pub fn advance_southern_shelf_ship_checkpoint(&mut self, token: &str) -> bool {
        let (advanced, anchor) = match self.early_campaign.as_mut() {
            Some(ec) => {
                let ok = ec.advance_chapter2_ship_ascent(token);
                let anc = ec.chapter2_ship_ascent_respawn_anchor();
                (ok, anc)
            }
            None => (false, None),
        };
        if advanced {
            if let Some(pos) = anchor
                && pos.iter().all(|c| c.is_finite())
            {
                self.host_down.set_respawn_station(
                    [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])],
                    self.spawn_rotation,
                );
            }
            self.sync_saved_campaign_from_controller();
            self.set_status_toast(format!("CHECKPOINT REACHED: {}", token.trim()));
        }
        advanced
    }

    /// Current Chapter 2 ship-ascent checkpoint slug, if any (`#1445`).
    pub fn southern_shelf_ship_checkpoint(&self) -> Option<&'static str> {
        self.early_campaign
            .as_ref()
            .and_then(crate::early_campaign::EarlyCampaignController::chapter2_ship_ascent_checkpoint)
    }

    /// Accepts Southern Shelf's optional fur-collection quest idempotently (`#1445`; `UNVERIFIED`).
    pub fn accept_southern_shelf_fur_quest(&mut self) -> bool {
        let ok = self
            .early_campaign
            .as_mut()
            .is_some_and(crate::early_campaign::EarlyCampaignController::chapter2_accept_fur_collection);
        if ok {
            self.sync_saved_campaign_from_controller();
        }
        ok
    }

    /// Records one collected fur sample in Southern Shelf (`0..=4`; `#1445`; `UNVERIFIED`).
    pub fn collect_southern_shelf_fur_sample(&mut self) -> u8 {
        let count = self
            .early_campaign
            .as_mut()
            .map_or(0, crate::early_campaign::EarlyCampaignController::chapter2_collect_fur_sample);
        if count > 0 {
            self.sync_saved_campaign_from_controller();
        }
        count
    }

    /// Turns in Southern Shelf's optional fur-collection quest to `"hammerlock"` or `"claptrap"`,
    /// locking the mutually exclusive reward choice (`#1445`; `UNVERIFIED`).
    pub fn turn_in_southern_shelf_fur_quest(
        &mut self,
        recipient: &str,
    ) -> Result<&'static str, &'static str> {
        let Some(ec) = self.early_campaign.as_mut() else {
            return Err("early_campaign_inactive");
        };
        let res = ec.chapter2_turn_in_fur_collection(recipient);
        if res.is_ok() {
            self.sync_saved_campaign_from_controller();
            self.push_audio_cue(PlayAudioCue::MissionComplete);
        }
        res
    }

    /// Records Midgemong optional cove miniboss defeat in Southern Shelf idempotently (`#1445`).
    pub fn record_southern_shelf_midgemong_defeat(&mut self) -> bool {
        let ok = self
            .early_campaign
            .as_mut()
            .is_some_and(crate::early_campaign::EarlyCampaignController::chapter2_record_midgemong_defeat);
        if ok {
            self.sync_saved_campaign_from_controller();
        }
        ok
    }

    /// Advances Chapter 3 (`Ice_P`) Three Horns power-core sequence (`CatchARideUnlock` ->
    /// `FuelCellRetrieved` -> `ReissAmbush` -> `PowerCoreLooted` -> `SanctuaryGatePowered` ->
    /// `CityEntered`) idempotently (`#1445`; `UNVERIFIED`).
    pub fn advance_three_horns_power_core_stage(&mut self, token: &str) -> bool {
        let ok = self
            .early_campaign
            .as_mut()
            .is_some_and(|ec| ec.advance_chapter3_power_core_stage(token));
        if ok {
            self.sync_saved_campaign_from_controller();
        }
        ok
    }

    /// Current Chapter 3 Three Horns power-core stage slug, if any (`#1445`).
    pub fn three_horns_power_core_stage(&self) -> Option<&'static str> {
        self.early_campaign
            .as_ref()
            .and_then(crate::early_campaign::EarlyCampaignController::chapter3_power_core_stage)
    }

    /// Records a Chapter 3 Three Horns optional miniboss defeat (`"savage_lee"` or `"boll"`).
    /// Grants one-time XP (`award_player_xp`) and returns `Some((xp, loot_tag))` strictly once
    /// (`#1445`; `UNVERIFIED`).
    pub fn record_three_horns_miniboss_defeat(
        &mut self,
        boss_token: &str,
    ) -> Option<(u32, &'static str)> {
        let reward = self
            .early_campaign
            .as_mut()
            .and_then(|ec| ec.chapter3_record_miniboss_defeat(boss_token))?;
        self.sync_saved_campaign_from_controller();
        if reward.0 > 0 {
            self.award_player_xp(reward.0);
        }
        self.set_status_toast(format!("MINIBOSS DEFEATED: +{} XP", reward.0));
        Some(reward)
    }

    /// Completes one of the 6 Sanctuary hub onboarding tour beats (`CrimsonHqBriefing`,
    /// `MarcusTargetPractice`, `ZedMedIntro`, `ScooterGarageVisit`, `EarlEridiumShop`,
    /// `MoxxiLoungeVisit`) idempotently (`#1445`; `UNVERIFIED`).
    pub fn complete_sanctuary_hub_tour_beat(&mut self, beat: &str) -> bool {
        let ok = self
            .early_campaign
            .as_mut()
            .is_some_and(|ec| ec.complete_sanctuary_hub_tour_beat(beat));
        if ok {
            self.sync_saved_campaign_from_controller();
            let count = self.sanctuary_hub_tour_completed_count();
            self.set_status_toast(format!("SANCTUARY TOUR ({count}/6)"));
            self.push_audio_cue(PlayAudioCue::MissionObjective);
        }
        ok
    }

    /// Number of Sanctuary hub onboarding tour beats completed (`0..=6`; `#1445`).
    pub fn sanctuary_hub_tour_completed_count(&self) -> usize {
        self.early_campaign
            .as_ref()
            .map_or(0, crate::early_campaign::EarlyCampaignController::sanctuary_hub_tour_completed_count)
    }

    /// Returns `true` when all 6 Sanctuary hub tour beats are complete (`#1445`).
    pub fn is_sanctuary_hub_tour_complete(&self) -> bool {
        self.early_campaign
            .as_ref()
            .is_some_and(crate::early_campaign::EarlyCampaignController::is_sanctuary_hub_tour_complete)
    }

    fn sync_saved_campaign_from_controller(&mut self) {
        if let Some(ec) = self.early_campaign.as_ref() {
            self.saved_campaign_state = Some(ec.save_state().clone());
        }
    }

    // =========================================================================================
    // 5. #1438 Doors Anti-Crush Hold Guard, 3-Phase Door Audio, InteractPromptMode,
    //    StationProximityAnimator, NewUCheckpointPulse
    // =========================================================================================

    /// Evaluates [`DoorPassageHoldGuard`] anti-crush protection and [`DoorAudioPhaseTracker`]
    /// 3-phase cues across all doors in `self.doors` (`#1438`; `UNVERIFIED`).
    pub(super) fn step_wave23_doors_and_ft(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        // Build live doorway occupants: player + Claptrap (when present in early_campaign).
        let mut occupants: Vec<DoorPassageOccupant> = Vec::with_capacity(2);
        if self.mover.location.iter().all(|c| c.is_finite()) {
            occupants.push(DoorPassageOccupant::player(
                1,
                self.mover.location,
                self.mover.params.shape.extent()[0],
                self.mover.params.shape.half_height(),
            ));
        }
        if let Some(claptrap) = self
            .last_early_campaign_actors
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case("claptrap") && a.feet_pos_uu.iter().all(|c| c.is_finite()))
        {
            occupants.push(DoorPassageOccupant::claptrap(
                2,
                [
                    f64::from(claptrap.feet_pos_uu[0]),
                    f64::from(claptrap.feet_pos_uu[1]),
                    f64::from(claptrap.feet_pos_uu[2]) + 40.0,
                ],
            ));
        }

        // Snapshot door metadata to evaluate guards + audio phases without aliasing `&mut self`.
        let door_snaps: Vec<(usize, ExportKey, DoorPhase, f32, crate::doors::Door)> = self
            .doors
            .doors()
            .iter()
            .enumerate()
            .map(|(idx, d)| (idx, d.key, d.phase, d.progress, d.clone()))
            .collect();

        let mut doors_to_reopen: Vec<usize> = Vec::new();
        let mut emitted_audio: Vec<(ExportKey, DoorAudioPhase)> = Vec::new();

        // Compute nearest Fast Travel station distance and active New-U checkpoint info.
        let nearest_ft_dist = self
            .fast_travel_stations
            .stations()
            .iter()
            .filter_map(|st| {
                if !st.location.iter().all(|c| c.is_finite()) {
                    return None;
                }
                let dx = f64::from(st.location[0]) - self.mover.location[0];
                let dy = f64::from(st.location[1]) - self.mover.location[1];
                let dz = f64::from(st.location[2]) - self.mover.location[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                (d2.is_finite() && d2 >= 0.0).then_some(sqrt_f64(d2) as f32)
            })
            .fold(f32::INFINITY, f32::min);
        let warp_charging = matches!(
            self.fast_travel_warp,
            FastTravelWarpState::WarpTunnelIn { .. } | FastTravelWarpState::ReadyToLoad { .. }
        );
        let active_new_u_idx = self.active_new_u_station_idx;
        let active_new_u_info = active_new_u_idx
            .and_then(|i| self.fast_travel_stations.stations().get(i))
            .map(|st| (st.path.clone(), st.level.clone()));

        let mut new_u_discovery_toast: Option<String> = None;

        self.with_wave21_state_mut(|st| {
            st.last_door_audio_phases.clear();
            for (idx, key, phase, cur_prog, door_clone) in &door_snaps {
                let guard = st
                    .door_hold_guards
                    .entry(*key)
                    .or_insert_with(|| DoorPassageHoldGuard::for_door(door_clone));
                let _decision: DoorPassageHoldDecision = guard.evaluate(dt_sec, &occupants);
                if guard.should_reverse_closing(*phase) {
                    doors_to_reopen.push(*idx);
                }

                let prev_prog = st.door_prev_progress.insert(*key, *cur_prog).unwrap_or(*cur_prog);
                let tracker = st
                    .door_audio_trackers
                    .entry(*key)
                    .or_insert_with(DoorAudioPhaseTracker::new);
                for cue in tracker.update(prev_prog, *cur_prog) {
                    if emitted_audio.len() < MAX_DOOR_AUDIO_EVENTS {
                        emitted_audio.push((*key, cue));
                    }
                }
            }
            st.last_door_audio_phases = emitted_audio.clone();

            // Step Fast Travel StationProximityAnimator.
            if warp_charging {
                let _ = st.ft_proximity_animator.begin_teleport_charge();
            }
            let dist_for_anim = if nearest_ft_dist.is_finite() {
                nearest_ft_dist
            } else {
                9999.0
            };
            st.last_ft_visual_frame = st.ft_proximity_animator.step(dt_sec, dist_for_anim);

            // Trigger & step NewUCheckpointPulse on active checkpoint changes.
            if active_new_u_idx != st.prev_new_u_station_idx {
                st.prev_new_u_station_idx = active_new_u_idx;
                if let Some((path, level_name)) = active_new_u_info {
                    let ev = st.new_u_checkpoint_pulse.trigger(&path, &level_name);
                    if let Some(toast) = ev.discovery_toast.clone() {
                        new_u_discovery_toast = Some(toast);
                    }
                    st.last_new_u_activation = Some(ev);
                }
            }
            let _ = st.new_u_checkpoint_pulse.step(dt_sec);
        });

        for idx in doors_to_reopen {
            let _ = self.doors.set_open_index(idx, true);
        }
        for (_, phase_cue) in emitted_audio {
            match phase_cue {
                DoorAudioPhase::UnlockClick | DoorAudioPhase::HydraulicSlide => {
                    self.push_audio_cue(PlayAudioCue::DoorOpen);
                }
                DoorAudioPhase::LatchThud => {
                    self.push_audio_cue(PlayAudioCue::DoorClose);
                }
            }
        }
        if let Some(toast) = new_u_discovery_toast {
            self.enqueue_wave24_milestone_banner(MilestoneBannerEntry::new(
                MilestoneBannerKind::AreaDiscovered,
                toast.clone(),
                "NEW-U CHECKPOINT",
            ));
            self.set_status_toast(toast);
        }
    }

    /// Evaluates unified reticle focus disambiguation (`select_best_interact_target`) and updates
    /// the live [`InteractPromptMode`] (`Tap` / `TapOrHold` / `HoldOnly`; `#1438`, `UNVERIFIED`).
    pub fn evaluate_wave23_interact_focus(
        &mut self,
        candidates: &[InteractCandidate],
    ) -> Option<InteractFocusSelection> {
        let eye_d = self.mover.eye();
        let [fwd_d, _, _] = rotator_axes(self.mover.view);
        let eye = [eye_d[0] as f32, eye_d[1] as f32, eye_d[2] as f32];
        let fwd = [fwd_d[0] as f32, fwd_d[1] as f32, fwd_d[2] as f32];
        let cfg = InteractArbiterConfig::default();
        let hold_elapsed = self.hold_interact.tracker.held_sec();
        let mut selection = select_best_interact_target(eye, fwd, candidates, &cfg)?;
        selection.prompt_mode = selection.prompt_mode.with_hold_elapsed(hold_elapsed);
        selection.prompt_text = selection.prompt_mode.format_prompt();
        self.with_wave21_state_mut(|st| {
            st.last_interact_prompt_mode = Some(selection.prompt_mode.clone());
            st.last_interact_selection = Some(selection.clone());
        });
        Some(selection)
    }

    /// Triggers a live [`NewUCheckpointPulse`] explicitly for `station_path` / `display_name`
    /// (`#1438`; `UNVERIFIED`).
    pub fn trigger_new_u_checkpoint_pulse(
        &mut self,
        station_path: &str,
        display_name: &str,
    ) -> NewUCheckpointActivationEvent {
        let ev = self.with_wave21_state_mut(|st| {
            let ev = st.new_u_checkpoint_pulse.trigger(station_path, display_name);
            st.last_new_u_activation = Some(ev.clone());
            ev
        });
        if let Some(toast) = ev.discovery_toast.as_deref() {
            self.enqueue_wave24_milestone_banner(MilestoneBannerEntry::new(
                MilestoneBannerKind::AreaDiscovered,
                toast,
                "NEW-U CHECKPOINT",
            ));
        }
        ev
    }

    /// Returns the most recent [`DoorAudioPhase`] events emitted this tick (`#1438`).
    pub fn last_door_audio_phases(&self) -> Vec<(ExportKey, DoorAudioPhase)> {
        self.with_wave21_state_ref(|st| st.map_or_else(Vec::new, |s| s.last_door_audio_phases.clone()))
    }

    /// Returns the most recent [`InteractPromptMode`] (`#1438`).
    pub fn active_interact_prompt_mode(&self) -> Option<InteractPromptMode> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_interact_prompt_mode.clone()))
    }

    /// Returns the live Fast Travel [`StationVisualFrame`] (`#1438`).
    pub fn active_station_visual_frame(&self) -> StationVisualFrame {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(
                || StationProximityAnimator::default().sample(),
                |s| s.last_ft_visual_frame,
            )
        })
    }

    /// Returns the live [`NewUCheckpointPulse`] state (`#1438`).
    pub fn new_u_checkpoint_pulse_active(&self) -> bool {
        self.with_wave21_state_ref(|st| st.is_some_and(|s| s.new_u_checkpoint_pulse.is_active()))
    }

    // =========================================================================================
    // 6. #1439 Boss Loot Fountain, Hold-[E] Vacuum Sweep, Vendor Buyback Stack & Stat Compare,
    //    & #1402 Quick-Change Customization Persistence
    // =========================================================================================

    /// Plans a deterministic golden-angle [`BossLootFountainPlan`] and spawns the drops into
    /// `self.loot` (`#1439`; `UNVERIFIED`).
    pub fn spawn_planned_boss_loot_fountain(
        &mut self,
        origin: [f32; 3],
        base_yaw_rad: f64,
        rarities: &[LootRarityTier],
        seed: u64,
        drops: Vec<(LootPickupKind, Option<StaticPickupFlavor>)>,
    ) -> (BossLootFountainPlan, Vec<u64>) {
        let plan = plan_boss_loot_fountain_arcs(origin, base_yaw_rad, rarities, seed);
        let ids = self.loot.spawn_planned_boss_fountain(&plan, drops);
        self.with_wave21_state_mut(|st| {
            st.last_boss_loot_fountain_plan = Some(plan.clone());
        });
        (plan, ids)
    }

    /// Records a deterministic golden-angle [`BossLootFountainPlan`] for a boss drop site
    /// (`#1439`; `UNVERIFIED`).
    pub(super) fn record_wave23_boss_loot_fountain_plan(
        &mut self,
        origin: [f32; 3],
        base_yaw_rad: f64,
        seed: u64,
    ) {
        let rarities = [
            LootRarityTier::Common,
            LootRarityTier::Uncommon,
            LootRarityTier::Rare,
            LootRarityTier::Epic,
            LootRarityTier::Legendary,
            LootRarityTier::Uncommon,
        ];
        let plan = plan_boss_loot_fountain_arcs(origin, base_yaw_rad, &rarities, seed);
        self.with_wave21_state_mut(|st| {
            st.last_boss_loot_fountain_plan = Some(plan);
        });
    }

    /// Returns the most recent [`BossLootFountainPlan`] (`#1439`).
    pub fn last_boss_loot_fountain_plan(&self) -> Option<BossLootFountainPlan> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_boss_loot_fountain_plan.clone()))
    }

    /// Advances Hold-`[E]` [`AutoPickupVacuumSweep`] against `self.loot`, applying collected cash,
    /// Eridium, ammo, health, and grenades directly to live player pools and tracking the highest
    /// [`LootChimePriority`] (`#1439`; `UNVERIFIED`).
    pub fn step_wave23_vacuum_sweep(
        &mut self,
        holding_interact: bool,
        dt_sec: f32,
    ) -> VacuumSweepResult {
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        // Pull the sweep object out briefly to avoid borrowing `&mut self` twice while stepping `self.loot`.
        let mut sweep = self.with_wave21_state_mut(|st| std::mem::take(&mut st.auto_pickup_vacuum));
        let was_sweeping = sweep.is_active();
        let now_sweeping = sweep.update_hold(holding_interact, dt_sec);
        let result = sweep.step_sweep(&mut self.loot, player_pos, dt_sec);
        self.with_wave21_state_mut(|st| {
            st.auto_pickup_vacuum = sweep;
            if !was_sweeping && now_sweeping {
                st.last_loot_chime_priority = None;
            }
            if let Some(chime) = result.highest_chime {
                st.last_loot_chime_priority = Some(
                    st.last_loot_chime_priority
                        .map_or(chime, |prev| prev.max(chime)),
                );
            }
            st.last_vacuum_sweep_result = Some(result.clone());
        });

        for pickup in &result.collected {
            match &pickup.kind {
                LootPickupKind::Cash { amount } => {
                    self.player_money = self.player_money.saturating_add(*amount);
                    self.push_audio_cue(PlayAudioCue::PickupCash);
                }
                LootPickupKind::Eridium { amount } => {
                    self.player_eridium = self.player_eridium.saturating_add(*amount);
                    self.push_audio_cue(PlayAudioCue::PickupCash);
                }
                LootPickupKind::Ammo { family, amount } => {
                    let idx = match family {
                        WeaponFamily::Pistol => 0,
                        WeaponFamily::Smg => 1,
                        WeaponFamily::AssaultRifle => 2,
                        WeaponFamily::Shotgun => 3,
                        WeaponFamily::SniperRifle => 4,
                        WeaponFamily::Launcher => 5,
                    };
                    let add = i32::try_from(*amount).unwrap_or(i32::MAX);
                    self.ammo_reserves[idx] =
                        self.ammo_reserves[idx].saturating_add(add).min(self.ammo_caps[idx]);
                    self.apply_ammo_reserve_to_loadout(*family);
                    self.push_audio_cue(PlayAudioCue::PickupAmmo);
                }
                LootPickupKind::Health { amount } => {
                    if amount.is_finite() && *amount > 0.0 {
                        self.host_health = (self.host_health + *amount).min(self.host_max_health);
                    }
                    self.push_audio_cue(PlayAudioCue::PickupHealth);
                }
                LootPickupKind::Grenade { amount } => {
                    self.grenade_count = self
                        .grenade_count
                        .saturating_add(*amount)
                        .min(self.grenade_max);
                    self.push_audio_cue(PlayAudioCue::PickupAmmo);
                }
                LootPickupKind::Weapon { .. } | LootPickupKind::Gear { .. } => {}
            }
        }
        result
    }

    /// Highest [`LootChimePriority`] recorded by live vacuum sweeps (`#1439`).
    pub fn last_loot_chime_priority(&self) -> Option<LootChimePriority> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_loot_chime_priority))
    }

    /// Pushes a sold item onto the bounded 12-item LIFO [`VendorBuybackStack`] (`#1439`).
    pub fn push_vendor_buyback_entry(&mut self, entry: BuyBackEntry) -> Option<BuyBackEntry> {
        self.with_wave21_state_mut(|st| st.vendor_buyback_stack.push_sold(entry))
    }

    /// Synchronizes any newly appended entries from `self.vendors.buy_back_entries()` into
    /// [`VendorBuybackStack`] after a live vendor sell action (`#1439`; `UNVERIFIED`).
    pub(super) fn sync_vendor_buyback_stack_delta(&mut self, prev_vendor_buyback_len: usize) {
        let entries = self.vendors.buy_back_entries();
        if entries.len() <= prev_vendor_buyback_len {
            return;
        }
        let added: Vec<BuyBackEntry> = entries[prev_vendor_buyback_len..].to_vec();
        self.with_wave21_state_mut(|st| {
            for e in added {
                let _ = st.vendor_buyback_stack.push_sold(e);
            }
        });
    }

    /// Repurchases the most recently sold item (LIFO) from [`VendorBuybackStack`] at its exact
    /// sell price, returning the repurchased item into backpack/loadout (`#1439`; `UNVERIFIED`).
    pub fn vendor_buyback_repurchase_latest(&mut self) -> Result<BuyBackEntry, VendorBuybackError> {
        let mut money = self.player_money;
        let res = self.with_wave21_state_mut(|st| {
            st.vendor_buyback_stack.try_repurchase_latest(&mut money)
        });
        match res {
            Ok(entry) => {
                self.player_money = money;
                match &entry.kind {
                    BuyBackItemKind::Weapon(slot) => {
                        let _ = self.inventory.add_weapon_to_backpack((**slot).clone());
                    }
                    BuyBackItemKind::Gear(gear) => {
                        let _ = self.inventory.add_gear_to_backpack((**gear).clone());
                    }
                }
                self.push_audio_cue(PlayAudioCue::VendorBuy);
                self.set_status_toast(format!("Bought Back {}", entry.title));
                Ok(entry)
            }
            Err(err) => {
                self.push_audio_cue(PlayAudioCue::VendorDenied);
                Err(err)
            }
        }
    }

    /// Clears both [`VendorBuybackStack`] and `self.vendors` buyback buffer on map travel (`#1439`).
    pub fn clear_vendor_buyback_on_map_travel(&mut self) -> usize {
        let _ = self.vendors.clear_buy_back_for_map_travel();
        self.with_wave21_state_mut(|st| st.vendor_buyback_stack.on_map_travel())
    }

    /// Number of items currently held in the bounded 12-item [`VendorBuybackStack`] (`#1439`).
    pub fn vendor_buyback_stack_len(&self) -> usize {
        self.with_wave21_state_ref(|st| st.map_or(0, |s| s.vendor_buyback_stack.len()))
    }

    /// Computes a live [`VendorStatCompareSummary`] comparing a candidate weapon against the
    /// currently equipped weapon (`#1439`; `UNVERIFIED`).
    pub fn compare_vendor_weapon_against_equipped(
        &mut self,
        candidate: &LoadoutSlot,
    ) -> Option<VendorStatCompareSummary> {
        let equipped = self.loadout.as_ref().and_then(PlayLoadout::active_slot)?;
        let summary = VendorStatCompareSummary::from_weapons(candidate, equipped);
        self.with_wave21_state_mut(|st| {
            st.last_vendor_stat_compare = Some(summary.clone());
        });
        Some(summary)
    }

    /// Computes a live [`VendorStatCompareSummary`] comparing a candidate gear item (including
    /// inverted lower-is-better `ShieldRechargeDelay`) against the equipped slot (`#1439`).
    pub fn compare_vendor_gear_against_equipped(
        &mut self,
        candidate: &GearItem,
    ) -> Option<VendorStatCompareSummary> {
        let equipped = self.inventory.equipped_gear[candidate.slot.index()].as_ref()?;
        let summary = VendorStatCompareSummary::from_gear(candidate, equipped);
        self.with_wave21_state_mut(|st| {
            st.last_vendor_stat_compare = Some(summary.clone());
        });
        Some(summary)
    }

    /// Returns the most recent [`VendorStatCompareSummary`] (`#1439`).
    pub fn last_vendor_stat_compare_summary(&self) -> Option<VendorStatCompareSummary> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_vendor_stat_compare.clone()))
    }

    /// Records applied Quick-Change head/skin/name customization for OWSV save persistence (`#1402`).
    pub(super) fn set_applied_quick_change_customization(
        &mut self,
        custom_name: Option<String>,
        head_id: String,
        skin_id: String,
    ) {
        self.with_wave21_state_mut(|st| {
            st.quick_change_customization = AppliedQuickChangeCustomization {
                custom_name: custom_name.filter(|s| !s.trim().is_empty()),
                head_id,
                skin_id,
            };
        });
    }

    /// Returns the active applied Quick-Change customization (`#1402`).
    pub fn applied_quick_change_customization(&self) -> AppliedQuickChangeCustomization {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(AppliedQuickChangeCustomization::default, |s| {
                s.quick_change_customization.clone()
            })
        })
    }

    // =========================================================================================
    // 7. #1448 Wave 24 HUD, #1436 ECHO, #1440 Shell, #1451 Wave 25B Inv/Stats/VoG
    // =========================================================================================

    /// Pushes a live directional incoming-damage arc into Wave 24's [`Wave24DamageArcState`]
    /// (`#1448`; `UNVERIFIED`).
    pub(super) fn push_wave24_damage_arc(
        &mut self,
        bearing_rad: f32,
        is_shield_hit: bool,
        intensity: f32,
    ) {
        self.with_wave21_state_mut(|st| {
            let _ = st
                .w24_damage_arcs
                .push_hit(bearing_rad, is_shield_hit, intensity);
        });
    }

    /// Formats and buffers a live [`FormattedDamagePopup`] on enemy damage hits (`#1448`).
    pub(super) fn push_wave24_formatted_damage_popup(
        &mut self,
        damage: f32,
        is_crit: bool,
        element: DamageNumberElement,
    ) {
        let style = damage_number_element_to_popup_style(element, is_crit);
        let popup = style.format_popup(damage, 0.0, DAMAGE_POPUP_DEFAULT_LIFETIME_SEC);
        self.with_wave21_state_mut(|st| {
            if st.w24_damage_popups.len() >= MAX_WAVE24_FORMATTED_POPUPS {
                st.w24_damage_popups.pop_front();
            }
            st.w24_damage_popups
                .push_back((popup, DAMAGE_POPUP_DEFAULT_LIFETIME_SEC));
        });
    }

    /// Triggers the Wave 24 shield-break alert pulse (`#1448`).
    pub(super) fn trigger_wave24_shield_break_alert(&mut self) {
        self.with_wave21_state_mut(|st| {
            st.w24_vitals_alerts.trigger_shield_break();
        });
    }

    /// Enqueues a non-overlapping FIFO milestone banner into [`MilestoneBannerQueue`] (`#1448`).
    pub fn enqueue_wave24_milestone_banner(&mut self, entry: MilestoneBannerEntry) -> bool {
        self.with_wave21_state_mut(|st| st.w24_banner_queue.enqueue(entry))
    }

    /// Returns a snapshot of active Wave 24 [`DamageArcEntry`]s (`#1448`).
    pub fn active_wave24_damage_arcs(&self) -> Vec<DamageArcEntry> {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(Vec::new, |s| s.w24_damage_arcs.iter().copied().collect())
        })
    }

    /// Returns a clone of the Wave 24 [`Wave24DamageArcState`] (`#1448`).
    pub fn wave24_damage_arc_state(&self) -> Wave24DamageArcState {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(Wave24DamageArcState::new, |s| s.w24_damage_arcs.clone())
        })
    }

    /// Returns active [`FormattedDamagePopup`] entries (`#1448`).
    pub fn active_wave24_damage_popups(&self) -> Vec<FormattedDamagePopup> {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(Vec::new, |s| {
                s.w24_damage_popups.iter().map(|(p, _)| p.clone()).collect()
            })
        })
    }

    /// Returns the live Wave 24 [`HudVitalsAlertState`] (`#1448`).
    pub fn active_wave24_vitals_alerts(&self) -> HudVitalsAlertState {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(HudVitalsAlertState::new, |s| s.w24_vitals_alerts)
        })
    }

    /// Returns a snapshot of the Wave 24 [`MilestoneBannerQueue`] (`#1448`).
    pub fn active_wave24_milestone_banners(&self) -> MilestoneBannerQueue {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(MilestoneBannerQueue::new, |s| s.w24_banner_queue.clone())
        })
    }

    // --- #1436 ECHO Map / Missions / Skills / Challenges ---

    /// Pans and zooms the live ECHO [`MapViewportState`] (`#1436`; `UNVERIFIED`).
    pub fn update_echo_map_viewport(&mut self, pan_dx: f64, pan_dy: f64, zoom_factor: f64) -> MapViewportState {
        self.with_wave21_state_mut(|st| {
            if zoom_factor.is_finite() && zoom_factor > 0.0 && (zoom_factor - 1.0).abs() > 1e-6 {
                let _ = st.map_viewport.zoom_by(zoom_factor);
            }
            if pan_dx.is_finite() && pan_dy.is_finite() && (pan_dx != 0.0 || pan_dy != 0.0) {
                let _ = st.map_viewport.pan_by(pan_dx, pan_dy);
            }
            st.map_viewport
        })
    }

    /// Toggles the ECHO custom map waypoint at `world_xy` (`#1436`; `UNVERIFIED`).
    pub fn toggle_echo_map_custom_waypoint(
        &mut self,
        world_xy: [f64; 2],
        world_z: f64,
        label: &str,
    ) -> bool {
        let bounds = first_hour_map_bounds(&self.map_label);
        self.with_wave21_state_mut(|st| {
            st.map_custom_waypoint.toggle_at(
                world_xy,
                world_z,
                [0.0, 0.0],
                bounds,
                DEFAULT_WAYPOINT_CLEAR_RADIUS_UU,
                label,
            )
        })
    }

    /// Returns the live ECHO [`MapCustomWaypoint`] (`#1436`).
    pub fn echo_map_custom_waypoint(&self) -> MapCustomWaypoint {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(MapCustomWaypoint::default, |s| {
                s.map_custom_waypoint.clone()
            })
        })
    }

    /// Returns First-Hour zone-transition portal markers for the current map (`#1436`).
    pub fn echo_map_zone_portals(&self) -> Vec<MapZonePortalMarker> {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(
                || first_hour_zone_portals(&self.map_label),
                |s| s.map_zone_portals.clone(),
            )
        })
    }

    /// Groups live campaign/Sanctuary missions into [`MissionChapterGroup`]s (`#1436`).
    pub fn echo_grouped_missions(&self) -> Vec<MissionChapterGroup> {
        let mut records: Vec<MissionRecord> = Vec::new();
        for (idx, def) in self.campaign_missions.missions().iter().enumerate() {
            let status = if self
                .campaign_missions
                .export_completed_ids()
                .iter()
                .any(|id| id.eq_ignore_ascii_case(&def.id))
            {
                MissionStatus::Complete
            } else {
                MissionStatus::Active
            };
            records.push(MissionRecord {
                id: def.id.clone(),
                source_index: idx,
                name: def.title.clone(),
                status,
                plot: def.is_plot,
                summary: def.summary.clone(),
                description: def.summary.clone(),
                turn_in_description: None,
                teaser: None,
                turn_in: def.turn_in_npc.clone(),
                level: def.level,
                xp: def.reward_xp,
                credits: def.reward_money,
                tracked: idx == 0 && status != MissionStatus::Complete,
                has_sets: false,
                objectives: def
                    .objectives
                    .iter()
                    .map(|obj| MissionObjectiveRecord {
                        text: obj.label.clone(),
                        progress: obj.progress,
                        count: obj.required(),
                        done: obj.is_complete(),
                        optional: false,
                    })
                    .collect(),
            });
        }
        group_missions_by_chapter_or_map(&records, None, true)
    }

    /// Formats mission objectives into [`FormattedObjectiveLine`] entries (`#1436`).
    pub fn format_echo_objective_lines(
        objectives: &[MissionObjectiveRecord],
    ) -> Vec<FormattedObjectiveLine> {
        objectives.iter().map(format_objective_entry).collect()
    }

    /// Builds Maya's live [`PhaselockSummaryCard`] from current skill ranks (`#1436`).
    pub fn active_phaselock_summary_card(&self) -> PhaselockSummaryCard {
        let mut tree = MayaSkillTreeState::new_maya_fallback(self.player_level.max(1));
        let mut ranks: Vec<(MayaSkillId, u8)> = Vec::new();
        for skill in MayaSkillId::ALL {
            let r = self.live_skill_mods.effective_rank(skill);
            if r > 0 {
                ranks.push((skill, r));
            }
        }
        if !ranks.is_empty() {
            let total_points: u32 = ranks.iter().map(|(_, r)| u32::from(*r)).sum::<u32>() + 1;
            tree.set_available_points(total_points);
            let _ = apply_maya_ranks_to_tree(&mut tree, true, &ranks);
        }
        build_phaselock_summary_card(&tree)
    }

    /// Builds [`ChallengeTierProgress`] bars for all tracked challenges (`#1436`).
    pub fn active_challenge_tier_progress(&self) -> Vec<ChallengeTierProgress> {
        self.challenge_tracker
            .challenges()
            .iter()
            .map(crate::challenges_movie::TrackedChallenge::tier_progress)
            .collect()
    }

    // --- #1440 Shell UX: Turntable, DeleteConfirm, ChapterHints, Mixer, Accessibility, IntroSkip ---

    /// Rotates or steps the Front-End [`CharSelectTurntable`] (`#1440`; `UNVERIFIED`).
    pub fn step_char_select_turntable(&mut self, key_delta: i32, dt_sec: f32) -> f32 {
        self.with_wave21_state_mut(|st| {
            if key_delta < 0 {
                st.char_select_turntable.on_key_rotate_left();
            } else if key_delta > 0 {
                st.char_select_turntable.on_key_rotate_right();
            }
            st.char_select_turntable.step(dt_sec)
        })
    }

    /// Requests the 2-step delete confirmation dialog for a character save slot (`#1440`).
    pub fn request_character_delete_confirm(
        &mut self,
        entry_index: usize,
        entry: &LoadCharacterEntry,
    ) -> bool {
        self.with_wave21_state_mut(|st| st.delete_confirm.request_delete_entry(entry_index, entry))
    }

    /// Advances the 2-step delete confirmation dialog (`#1440`).
    pub fn confirm_character_delete_step(&mut self) -> DeleteConfirmOutcome {
        self.with_wave21_state_mut(|st| st.delete_confirm.confirm_step())
    }

    /// Cancels the 2-step delete confirmation dialog (`#1440`).
    pub fn cancel_character_delete_confirm(&mut self) -> DeleteConfirmOutcome {
        self.with_wave21_state_mut(|st| st.delete_confirm.cancel())
    }

    /// Pulls the next chapter-scoped loading hint (`#1440`; never leaks Sanctuary hints early).
    pub fn next_chapter_scoped_loading_hint(&mut self) -> &'static str {
        self.with_wave21_state_mut(|st| st.chapter_hint_deck.next_hint())
    }

    /// Current reached [`FirstHourHintStage`] gating loading-screen hints (`#1440`).
    pub fn active_loading_hint_stage(&self) -> FirstHourHintStage {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(
                || hint_stage_for_map(&self.map_label),
                |s| s.chapter_hint_deck.stage(),
            )
        })
    }

    /// Updates a channel on [`AudioMixerSliders`] and applies linear gains directly to live
    /// `self.user_options` (`#1440`; `UNVERIFIED`).
    pub fn set_audio_mixer_slider(
        &mut self,
        channel: AudioMixerChannel,
        value_0_to_100: u8,
    ) -> AudioMixerSliders {
        let mut opts = self.user_options;
        let sliders = self.with_wave21_state_mut(|st| {
            st.audio_mixer_sliders.set(channel, value_0_to_100);
            st.audio_mixer_sliders.apply_to_host_options(&mut opts);
            st.audio_mixer_sliders
        });
        self.apply_user_options(opts);
        sliders
    }

    /// Returns the live [`AudioMixerSliders`] snapshot (`#1440`).
    pub fn active_audio_mixer_sliders(&self) -> AudioMixerSliders {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(
                || AudioMixerSliders::from_host_options(&self.user_options),
                |s| s.audio_mixer_sliders,
            )
        })
    }

    /// Applies [`GameplayAccessibilityOptions`] (FOV `70..=110`, camera shake `0..=1`, subtitles)
    /// live into `self.user_options` (`#1440`; `UNVERIFIED`).
    pub fn set_gameplay_accessibility_options(
        &mut self,
        options: GameplayAccessibilityOptions,
    ) -> GameplayAccessibilityOptions {
        let mut opts = self.user_options;
        let sanitized = GameplayAccessibilityOptions::new(
            options.fov_deg,
            options.camera_shake_scale,
            options.subtitles_enabled,
        );
        self.with_wave21_state_mut(|st| {
            st.accessibility_options = sanitized;
            st.accessibility_options.apply_to_host_options(&mut opts);
        });
        self.apply_user_options(opts);
        sanitized
    }

    /// Returns the live [`GameplayAccessibilityOptions`] (`#1440`).
    pub fn active_gameplay_accessibility_options(&self) -> GameplayAccessibilityOptions {
        self.with_wave21_state_ref(|st| {
            st.map_or_else(
                || GameplayAccessibilityOptions::from_host_options(&self.user_options),
                |s| s.accessibility_options,
            )
        })
    }

    /// Steps the Startup Intro skip-hold progress ring (`#1440`; `UNVERIFIED`).
    pub fn step_intro_skip_hold_ring(&mut self, holding: bool, dt_sec: f32) -> IntroSkipHoldOutcome {
        self.with_wave21_state_mut(|st| {
            st.intro_skip_ring.set_holding(holding);
            let out = st.intro_skip_ring.step(dt_sec);
            st.last_intro_skip_outcome = out;
            out
        })
    }

    // --- #1451 Wave 25B: Backpack Quick-Filter, Trash Sell Value, Level Lock, Combat Stats, Angel VoG ---

    /// Sets the active [`BackpackFilterCategory`] (`#1451`).
    pub fn set_backpack_filter_category(&mut self, category: BackpackFilterCategory) {
        self.with_wave21_state_mut(|st| {
            st.backpack_filter = category;
        });
    }

    /// Cycles [`BackpackFilterCategory`] forward (`delta >= 0`) or backward (`delta < 0`; `#1451`).
    pub fn cycle_backpack_filter_category(&mut self, delta: i32) -> BackpackFilterCategory {
        self.with_wave21_state_mut(|st| {
            st.backpack_filter = if delta < 0 {
                st.backpack_filter.prev()
            } else {
                st.backpack_filter.next()
            };
            st.backpack_filter
        })
    }

    /// Active [`BackpackFilterCategory`] (`#1451`).
    pub fn active_backpack_filter_category(&self) -> BackpackFilterCategory {
        self.with_wave21_state_ref(|st| st.map_or(BackpackFilterCategory::All, |s| s.backpack_filter))
    }

    /// Returns backpack indices matching the active [`BackpackFilterCategory`] (`#1451`).
    pub fn filtered_backpack_indices(&self) -> Vec<usize> {
        let cat = self.active_backpack_filter_category();
        filter_backpack_indices(&self.inventory.backpack, cat)
    }

    /// Saturating total sell value of all `ItemMark::Junk` items in the backpack (`#1451`).
    pub fn live_total_trash_sell_value(&self) -> u64 {
        total_trash_sell_value(&self.inventory.backpack)
    }

    /// Saturating total sell value of all items in the backpack (`#1451`).
    pub fn live_total_backpack_value(&self) -> u64 {
        total_backpack_value(&self.inventory.backpack)
    }

    /// Evaluates the non-bypassable level-requirement lock badge for a backpack item against the
    /// player's current level (`#1451`).
    pub fn backpack_item_level_lock_badge(&self, item_id: u64) -> Option<EquipLevelLockBadge> {
        self.inventory
            .equip_level_lock_for_backpack_item(item_id, self.player_level)
    }

    /// Confirms the currently selected inventory action using the non-bypassable level gate
    /// [`crate::inventory::InventoryState::confirm_action_for_level`] (`#1451`).
    pub fn confirm_inventory_action_with_level_lock(&mut self) -> InventoryActionOutcome {
        let outcome = self
            .inventory
            .confirm_action_for_level(&mut self.loadout, self.player_level);
        if let Some(toast) = outcome.toast.as_deref() {
            self.set_status_toast(toast);
        }
        if outcome.is_error {
            self.push_audio_cue(PlayAudioCue::VendorDenied);
        } else if outcome.loadout_changed {
            let mut arms = None;
            self.sync_loadout_mutation(&mut arms);
        }
        outcome
    }

    /// Computes live [`PlayerCombatStatsBreakdown`] aggregating equipped weapon/shield/gear,
    /// Maya skill modifiers, Class Mod/Relic stats, and all 14 Badass Rank bonuses (`#1451`; `UNVERIFIED`).
    pub fn compute_live_combat_stats_breakdown(&self) -> PlayerCombatStatsBreakdown {
        let active_slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot);
        let gun_damage = active_slot.map_or(10.0, |s| s.stats.damage as f32);
        let fire_rate_rps = active_slot
            .map(|s| {
                if s.stats.fire_interval.is_finite() && s.stats.fire_interval > 1e-4 {
                    (1.0 / s.stats.fire_interval) as f32
                } else {
                    4.0
                }
            })
            .unwrap_or(4.0);
        let reload_duration_sec = active_slot
            .and_then(|s| s.stats.reload_time)
            .map_or(2.0, |r| r as f32);
        let elem_chance = active_slot
            .and_then(|s| s.card_status_chance)
            .map(|c| if c > 1.0 { c / 100.0 } else { c })
            .unwrap_or(0.0);
        let elem_dps = active_slot
            .and_then(|s| s.card_status_dps)
            .unwrap_or(0.0);

        let base = BaseEquipmentStats {
            max_health: self.host_max_health,
            gun_damage,
            fire_rate_rps,
            reload_duration_sec,
            crit_multiplier: 2.0,
            shield_capacity: self.host_base_max_shield.max(self.host_max_shield),
            shield_recharge_rate: self.host_base_shield_rate.max(self.host_shield_recharge_rate),
            shield_recharge_delay_sec: self.host_base_shield_delay.max(0.5),
            elemental_effect_chance: elem_chance,
            elemental_effect_damage_dps: elem_dps,
            grenade_damage: 100.0,
            melee_damage: 40.0,
        };

        let m = self.live_skill_mods;
        let pl_active = self.phaselock_play.is_active();
        let kill_active = self.skill_runtime.kill_skill_remaining_sec() > 0.0;
        let skills = CombatModifierSource {
            max_health_pct: (m.max_health_bonus * 100.0).max(0.0),
            shield_capacity_pct: (m.shield_capacity_bonus * 100.0).max(0.0),
            gun_damage_pct: ((m.gun_damage_bonus
                + if pl_active { m.wreck_gun_damage_bonus } else { 0.0 })
                * 100.0)
                .max(0.0),
            fire_rate_pct: ((m.fire_rate_bonus
                + if pl_active { m.wreck_fire_rate_bonus } else { 0.0 })
                * 100.0)
                .max(0.0),
            reload_speed_pct: ((m.reload_speed_bonus
                + if kill_active {
                    m.kill_skill_reload_speed_bonus
                } else {
                    0.0
                })
                * 100.0)
                .max(0.0),
            crit_damage_pct: (m.crit_damage_bonus * 100.0).max(0.0),
            elemental_effect_chance_pct: (m.elemental_chance_bonus * 100.0).max(0.0),
            melee_damage_pct: (m.melee_damage_bonus * 100.0).max(0.0),
            ..CombatModifierSource::default()
        };

        let eq = &self.equipped_gear_stats;
        let class_mod = CombatModifierSource {
            gun_damage_pct: (eq.gun_damage_bonus * 100.0).max(0.0),
            fire_rate_pct: (eq.fire_rate_bonus * 100.0).max(0.0),
            reload_speed_pct: (eq.reload_speed_bonus * 100.0).max(0.0),
            crit_damage_pct: (eq.critical_damage_bonus * 100.0).max(0.0),
            ..CombatModifierSource::default()
        };
        let relic = CombatModifierSource {
            max_health_pct: (eq.max_health_bonus * 100.0).max(0.0),
            elemental_effect_chance_pct: (eq.elemental_effect_chance_bonus * 100.0).max(0.0),
            elemental_effect_damage_pct: (eq.elemental_damage_bonus * 100.0).max(0.0),
            melee_damage_pct: (eq.melee_damage_bonus * 100.0).max(0.0),
            ..CombatModifierSource::default()
        };

        let mut bar = BadassRankBonuses::default();
        let t = &self.badass_rank.tokens_spent;
        bar.add_pct(BadassStatKind::MaxHealth, t.get_pct(BadassStat::MaxHealth));
        bar.add_pct(BadassStatKind::ShieldCapacity, t.get_pct(BadassStat::ShieldCapacity));
        bar.add_pct(BadassStatKind::ShieldRechargeRate, t.get_pct(BadassStat::ShieldRechargeRate));
        bar.add_pct(BadassStatKind::ShieldRechargeDelay, t.get_pct(BadassStat::ShieldRechargeDelay));
        bar.add_pct(BadassStatKind::MeleeDamage, t.get_pct(BadassStat::MeleeDamage));
        bar.add_pct(BadassStatKind::GrenadeDamage, t.get_pct(BadassStat::GrenadeDamage));
        bar.add_pct(BadassStatKind::GunAccuracy, t.get_pct(BadassStat::GunAccuracy));
        bar.add_pct(BadassStatKind::GunDamage, t.get_pct(BadassStat::GunDamage));
        bar.add_pct(BadassStatKind::FireRate, t.get_pct(BadassStat::FireRate));
        bar.add_pct(BadassStatKind::ReloadSpeed, t.get_pct(BadassStat::ReloadSpeed));
        bar.add_pct(
            BadassStatKind::ElementalEffectChance,
            t.get_pct(BadassStat::ElementalEffectChance),
        );
        bar.add_pct(
            BadassStatKind::ElementalEffectDamage,
            t.get_pct(BadassStat::ElementalEffectDamage),
        );
        bar.add_pct(
            BadassStatKind::CriticalHitDamage,
            t.get_pct(BadassStat::CriticalDamage),
        );
        let mut bar14 = Badass14StatBonuses::from_bar_and_recoil(
            &bar,
            t.get_pct(BadassStat::RecoilReduction),
        );
        bar14.enabled = self.badass_rank.enabled;

        PlayerCombatStatsBreakdown::compute(&base, &skills, &class_mod, &relic, &bar14)
    }

    /// Triggers an Angel VoG transmission through [`AngelTransmissionPacingGuard`] (bounded stem
    /// dedup + fade envelope + audio-only fallback when Bink media is unavailable; `#1451`).
    pub fn trigger_angel_vog_transmission_guarded(
        &mut self,
        stem: &str,
        bink_media_available: bool,
    ) -> TransmissionTriggerResult {
        let res = self.with_wave21_state_mut(|st| {
            st.angel_pacing_guard.trigger(stem, bink_media_available)
        });
        if matches!(
            res,
            TransmissionTriggerResult::Accepted {
                media_mode: AngelMediaMode::BinkVideo | AngelMediaMode::AudioOnlyFallback
            }
        ) {
            self.angel_vog.begin_call(
                crate::angel_vog::VogCaller::Angel,
                bink_media_available.then_some(stem),
            );
        }
        res
    }

    /// Returns the live [`AngelTransmissionPhase`] & portrait opacity `(phase, opacity)` (`#1451`).
    pub fn active_angel_vog_pacing_state(&self) -> (AngelTransmissionPhase, f32) {
        self.with_wave21_state_ref(|st| {
            st.map_or((AngelTransmissionPhase::Idle, 0.0), |s| {
                (s.angel_pacing_guard.phase(), s.angel_pacing_guard.opacity())
            })
        })
    }

    // =========================================================================================
    // 8. #1426 Atomic Save `.bak` Rotation & Fallback + `OWPF` Profile Sync (TRAP #5!)
    // =========================================================================================

    /// **TRAP #5 compliant atomic save + profile sync**:
    /// 1. Exports `PlayerSaveGame` and snapshots live `PlayerProfile`.
    /// 2. Reconciles via `ow_save::reconcile_profile_and_save` (`ProfileSyncReport`).
    /// 3. Writes `.owsv` FIRST via `ow_save::write_host_session_file` (which uses
    ///    `write_file_with_backup_rotation` to rotate clean `.owsv.bak`!).
    /// 4. Writes `OWPF` profile via `ow_save::write_profile_file` and re-attaches live profile.
    pub fn save_session_and_sync_profile_atomic(
        &mut self,
        slot_id: u32,
        save_path: &Path,
        profile_path: &Path,
    ) -> Result<ow_save::ProfileSyncReport, ow_save::SaveError> {
        let mut save = self.export_host_save(slot_id, &self.map_label);
        let mut profile = self.player_profile_snapshot();
        let report = ow_save::reconcile_profile_and_save(&mut profile, &mut save)?;
        // TRAP #5: write `.owsv` FIRST via atomic `.bak` rotation, THEN sync `OWPF` profile!
        ow_save::write_host_session_file(save_path, &save)?;
        ow_save::write_profile_file(profile_path, &profile)?;
        self.attach_player_profile(profile);
        self.with_wave21_state_mut(|st| {
            st.last_profile_sync_report = Some(report.clone());
        });
        Ok(report)
    }

    /// **TRAP #5 compliant atomic load with `.bak` fallback + profile reconciliation**:
    /// Loads `.owsv` via `read_host_session_file_with_backup_fallback`, loads `OWPF` via
    /// `read_profile_file_with_backup_fallback` (when present), reconciles via
    /// `reconcile_profile_and_save`, and imports both live into `PlayWorld` (`#1426`; `UNVERIFIED`).
    pub fn load_session_and_sync_profile_with_fallback(
        &mut self,
        save_path: &Path,
        profile_path: &Path,
    ) -> Result<
        (
            ow_save::LoadRecovery,
            Option<ow_save::LoadRecovery>,
            ow_save::ProfileSyncReport,
        ),
        ow_save::SaveError,
    > {
        let (mut save, save_recovery) =
            ow_save::read_host_session_file_with_backup_fallback(save_path)?;
        let (mut profile, profile_recovery) =
            match ow_save::read_profile_file_with_backup_fallback(profile_path) {
                Ok((p, rec)) => (p, Some(rec)),
                Err(_) if !profile_path.exists() && !ow_save::backup_path(profile_path).exists() => {
                    (self.player_profile_snapshot(), None)
                }
                Err(err) => return Err(err),
            };
        let report = ow_save::reconcile_profile_and_save(&mut profile, &mut save)?;
        self.import_host_save(&save);
        self.attach_player_profile(profile);
        if save_recovery == ow_save::LoadRecovery::RecoveredFromBackup {
            self.set_status_toast("SAVE RECOVERED FROM BACKUP");
        }
        self.with_wave21_state_mut(|st| {
            st.last_save_load_recovery = Some(save_recovery);
            st.last_profile_load_recovery = profile_recovery;
            st.last_profile_sync_report = Some(report.clone());
        });
        Ok((save_recovery, profile_recovery, report))
    }

    /// Returns the most recent [`ow_save::ProfileSyncReport`] (`#1426`).
    pub fn last_profile_sync_report(&self) -> Option<ow_save::ProfileSyncReport> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_profile_sync_report.clone()))
    }

    /// Returns the most recent save [`ow_save::LoadRecovery`] (`Primary` vs `RecoveredFromBackup`; `#1426`).
    pub fn last_save_load_recovery(&self) -> Option<ow_save::LoadRecovery> {
        self.with_wave21_state_ref(|st| st.and_then(|s| s.last_save_load_recovery))
    }

    // =========================================================================================
    // Per-Tick Orchestration
    // =========================================================================================

    /// Steps all Wave 21C–25C live per-world state machines cleanly once per fixed physics tick
    /// (`UNVERIFIED` host stand-in).
    pub(super) fn step_wave21_25_world_systems(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let dt_f64 = f64::from(dt_sec);

        // 1. Step Doors anti-crush hold guards, 3-phase door audio, FT proximity animator & New-U pulse.
        self.step_wave23_doors_and_ft(dt_sec);

        // 2. Step Bullymong boulder counterplay arcs & Skag pack coordination.
        let player_loc = self.mover.location;
        let floor_z = self.mover.location[2] - self.mover.params.shape.half_height();
        let live_skags: Vec<(u64, SkagTier)> = self
            .world_encounters
            .as_ref()
            .map(|d| {
                d.enemies()
                    .iter()
                    .filter_map(|(&id, e)| {
                        if !e.is_alive() {
                            return None;
                        }
                        match e.archetype {
                            WorldEnemyKind::SkagPup => {
                                let tier = if e.is_boss {
                                    SkagTier::Alpha
                                } else {
                                    SkagTier::Pup
                                };
                                Some((id, tier))
                            }
                            _ => None,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        // Gather live vitals for Wave 24 HudVitalsAlertState.
        let (ammo_in_clip, ammo_clip_size) = self
            .gun
            .ammo()
            .map(|a| (a.in_clip.max(0) as u32, a.clip_size.max(0) as u32))
            .unwrap_or((0, 0));
        let shield_recharging = self.host_max_shield > 0.0
            && self.host_shield < self.host_max_shield
            && self.host_shield_delay_timer <= 0.0
            && self.host_down.phase() == DownPhase::Alive;
        let cur_down_phase = self.host_down.phase();
        let cur_recent_downs = self.host_down.recent_downs();
        let in_ffyl = cur_down_phase == DownPhase::Downed;
        let ffyl_rem_frac = self.host_down.ffyl_remaining_ratio().unwrap_or(1.0);
        let cur_health = self.host_health;
        let cur_max_health = self.host_max_health;
        let cur_shield = self.host_shield;
        let cur_max_shield = self.host_max_shield;
        let cur_opts = self.user_options;

        let _boulder_report: BoulderStepReport = self.with_wave21_state_mut(|st| {
            // Sync live Skags into SkagPackCoordinator & tick.
            for &(id, tier) in &live_skags {
                let _ = st.skag_pack.register_skag(id, tier, 0.0);
            }
            st.skag_pack.step(dt_f64);

            // Step Bullymong boulder counterplay.
            let b_rep = st
                .boulder_counterplay
                .step(dt_f64, Some(player_loc), Some(floor_z));

            // Step CritConfirmCameraPulse.
            st.last_crit_confirm_sample = st.crit_confirm_pulse.tick(dt_sec);

            // Step FfylCameraPose.
            let _ = st.ffyl_camera_pose.update(in_ffyl, ffyl_rem_frac, dt_sec);

            // TRAP #1: Mirror HostPlayDownRuntime diminishing returns cleanly WITHOUT mutating
            // host_down's timer or double-subtracting bleedout duration!
            if st.prev_down_phase != DownPhase::Downed && cur_down_phase == DownPhase::Downed {
                st.last_down_granted_bleedout_sec = st.ffyl_diminishing.register_down();
            } else if cur_down_phase == DownPhase::Alive {
                if st.prev_down_phase == DownPhase::Respawning
                    || (cur_recent_downs == 0 && st.prev_recent_downs > 0)
                {
                    st.ffyl_diminishing.reset();
                } else {
                    st.ffyl_diminishing.tick_upright(dt_sec);
                }
            }
            st.prev_down_phase = cur_down_phase;
            st.prev_recent_downs = cur_recent_downs;

            // Step SecondWindRecoveryPulse.
            st.second_wind_pulse.tick(dt_sec);

            // Step Wave 24 HUD damage arcs, formatted popups, vitals alerts, and milestone banners.
            st.w24_damage_arcs.step(dt_sec);
            for (_, rem) in &mut st.w24_damage_popups {
                *rem = (*rem - dt_sec).max(0.0);
            }
            while st
                .w24_damage_popups
                .front()
                .is_some_and(|(_, rem)| *rem <= 0.0)
            {
                st.w24_damage_popups.pop_front();
            }
            st.w24_vitals_alerts.update_vitals(
                ammo_in_clip,
                ammo_clip_size,
                cur_shield,
                cur_max_shield,
                shield_recharging,
                cur_health,
                cur_max_health,
            );
            st.w24_vitals_alerts.step(dt_sec);
            st.w24_banner_queue.step(dt_sec);

            // Keep Shell audio sliders & accessibility synced with live HostUserOptions.
            st.audio_mixer_sliders = AudioMixerSliders::from_host_options(&cur_opts);

            // Step Angel VoG pacing guard fade envelope.
            let _ = st.angel_pacing_guard.tick(dt_sec);

            b_rep
        });
    }
}
